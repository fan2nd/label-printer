//! Device-specific operations used by the desktop print workflow.
use crate::{core::Media, p2, printer, raster};

pub use crate::stock::Model;

impl Model {
    pub fn name(self) -> &'static str {
        match self {
            Self::N1 => "N1",
            Self::P2 => "P2",
            Self::P0 => "P0",
        }
    }

    pub fn supports(self, media: &Media) -> bool {
        match self {
            Self::P0 => {
                media.width_mm == 12
                    && matches!(media.length_mm, 22 | 30)
                    && media.canvas_size() == (crate::stock::dots_at(media.length_mm, 203), 96)
            }
            Self::N1 => media.is_known_n1(),
            Self::P2 => media.supports_p2(),
        }
    }

    /// Built-in stocks have an explicit catalog owner; custom stock follows hardware limits.
    pub fn offers(self, media: &Media) -> bool {
        crate::core::builtin_media()
            .iter()
            .find(|(_, m, _)| m.id == media.id)
            .map_or_else(|| self.supports(media), |(owner, _, _)| *owner == self)
    }

    pub fn rasterize(self, svg: &str, media: &Media) -> Result<Vec<u8>, String> {
        if !self.supports(media) {
            return Err(format!("请为 {} 选择支持的标签规格。", self.name()));
        }
        match self {
            Self::P0 => raster::pack_rotated(svg, media, 96, 0, media.effective_cut()),
            Self::N1 => raster::packed_n1(svg, media),
            Self::P2 => raster::packed_p2(svg, media),
        }
    }

    pub fn rasterize_in_area(
        self,
        svg: &str,
        media: &Media,
        area: crate::area::PrintArea,
    ) -> Result<Vec<u8>, String> {
        let mut packed = self.rasterize(svg, media)?;
        area.mask(&mut packed, media, self)?;
        Ok(packed)
    }
    pub fn preview_in_area(
        self,
        svg: &str,
        media: &Media,
        area: crate::area::PrintArea,
    ) -> Result<String, String> {
        if area.is_full() {
            return self.preview_png(svg, media);
        }
        let (packed, head) = if self.supports(media) {
            (
                self.rasterize_in_area(svg, media, area)?,
                self.head_dots().unwrap(),
            )
        } else {
            let head = media.printable_width_dots;
            let mut packed = raster::pack_rotated(svg, media, head, 0, media.effective_cut())?;
            area.mask_on_head(&mut packed, media, self, head)?;
            (packed, head)
        };
        raster::preview_png(&packed, media, head)
    }

    /// Subtract this offset from layout X to locate the same dot on the display.
    pub fn preview_feed_shift(self, media: &Media) -> u32 {
        if self == Self::N1 && media.is_known_n1() {
            raster::N1_FEED_SHIFT
        } else {
            0
        }
    }

    pub fn preview_png(self, svg: &str, media: &Media) -> Result<String, String> {
        if !self.supports(media) {
            return raster::stock_preview_png(svg, media);
        }
        let packed = self.rasterize(svg, media)?;
        raster::preview_png(&packed, media, self.head_dots().unwrap())
    }

    pub async fn connect(self, use_usb: bool, usb_port: Option<String>) -> Result<Device, String> {
        crate::service::ensure()?;
        for _ in 0..80 {
            if let Some(m) = crate::service::ready_id(self, use_usb, usb_port.as_deref())? {
                let mut d = Self::client(m);
                if let Device::Client(c) = &mut d {
                    c.transport = Some(if use_usb {
                        crate::service::Transport::Usb
                    } else {
                        crate::service::Transport::Ble
                    });
                }
                return Ok(d);
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        Err("未发现匹配的在线设备，请在打印中心核对。".into())
    }
    pub fn client(m: crate::service::db::Machine) -> Device {
        Device::Client(crate::service::Client {
            transport: None,
            id: m.id.clone(),
            name: m.id,
        })
    }
}

pub enum Device {
    #[cfg(test)]
    Recorder(std::sync::Arc<std::sync::Mutex<Vec<u8>>>),
    Client(crate::service::Client),
    N1(printer::Printer),
    P2(p2::Printer),
    P0(crate::p0::Printer),
    P2Usb(p2::usb::Printer),
}

impl Device {
    pub fn name(&self) -> &str {
        match self {
            #[cfg(test)]
            Self::Recorder(_) => "测试设备",
            Self::Client(c) => &c.name,
            Self::N1(device) => device.name(),
            Self::P0(p) => &p.name,
            Self::P2Usb(p) => p.name(),
            Self::P2(device) => device.name(),
        }
    }

    pub fn take_disconnect_monitor(&mut self) -> Option<crate::ble_connection::DisconnectMonitor> {
        match self {
            Self::N1(printer) => printer.take_disconnect_monitor(),
            Self::P2(printer) => printer.take_disconnect_monitor(),
            #[cfg(test)]
            Self::Recorder(_) => None,
            Self::P0(_) | Self::P2Usb(_) => None,
            Self::Client(c) => {
                let id = c.id.clone();
                Some(Box::pin(async move {
                    loop {
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                        if crate::service::db::open()
                            .and_then(|db| crate::service::db::machines(&db))
                            .is_ok_and(|ms| !ms.iter().any(|m| m.id == id && m.online))
                        {
                            break;
                        }
                    }
                }))
            }
        }
    }

    pub async fn is_connected(&self) -> bool {
        match self {
            #[cfg(test)]
            Self::Recorder(_) => true,
            Self::Client(c) => crate::service::db::open()
                .and_then(|db| crate::service::db::machines(&db))
                .is_ok_and(|v| v.iter().any(|m| m.id == c.id && m.online)),
            Self::N1(device) => device.is_connected().await,
            Self::P0(p) => p.connected().await,
            Self::P2Usb(p) => p.connected(),
            Self::P2(device) => device.is_connected().await,
        }
    }

    pub async fn print_stock(
        &mut self,
        page: &[u8],
        level: u8,
        stock: &Media,
    ) -> Result<(), String> {
        match self {
            Self::Client(c) => c.send(page, level, stock).await,
            _ => self.print_page(page, level).await,
        }
    }
    pub async fn print_page(&mut self, page: &[u8], p2_density: u8) -> Result<(), String> {
        match self {
            #[cfg(test)]
            Self::Recorder(log) => {
                log.lock().unwrap().push(p2_density);
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                Ok(())
            }
            Self::P0(_) | Self::Client(_) => Err("队列作业缺少纸张规格".into()),
            Self::N1(device) => device.print_page(page).await,
            Self::P2Usb(p) => p.print_page(page, p2_density).await,
            Self::P2(device) => device.print_page(page, p2_density).await,
        }
    }

    pub async fn disconnect(&mut self) -> Result<(), String> {
        match self {
            #[cfg(test)]
            Self::Recorder(_) => Ok(()),
            Self::P0(_) | Self::Client(_) => Ok(()),
            Self::N1(device) => device.disconnect().await,
            Self::P2Usb(p) => {
                p.disconnect();
                Ok(())
            }
            Self::P2(device) => device.disconnect().await,
        }
    }
}

#[cfg(test)]
mod catalog_tests {
    use super::*;
    #[test]
    fn filter_by_catalog_owner_before_hardware_dimensions() {
        let stock = Media::for_model(Model::P0);
        assert!(Model::P2.supports(&stock));
        assert!(!Model::P2.offers(&stock));
        assert!(Model::P0.offers(&stock));
        let mut custom = stock;
        custom.id = uuid::Uuid::new_v4();
        assert!(Model::P2.offers(&custom));
    }
}
