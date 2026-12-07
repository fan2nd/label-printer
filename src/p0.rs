//! DeTong P0 physical-page protocol, verified against the USB trials and BLE capture.
use crate::p2::usb;
use btleplug::{
    api::{Characteristic, Peripheral as _, ValueNotification, WriteType},
    platform::Peripheral,
};
use futures::{Stream, StreamExt};
use hidapi::{HidApi, HidDevice};
use std::{ffi::CString, pin::Pin, sync::Arc, time::Duration};
use tokio::time::{sleep, timeout};

type Result<T> = std::result::Result<T, String>;
const SERVICE: uuid::Uuid = uuid::uuid!("49535343-fe7d-4ae5-8fa9-9fafd205e455");
const OUT: uuid::Uuid = uuid::uuid!("49535343-8841-43f4-a8d4-ecbe34729bb3");
const IN: uuid::Uuid = uuid::uuid!("49535343-1e4d-4bd9-ba61-23c647249616");
pub fn matches(name: &str) -> bool {
    name.trim().split(['-', '_']).next() == Some("P0")
}
fn frame(op: u8, args: &[u8]) -> Vec<u8> {
    let mut data = vec![31, op, args.len() as u8];
    data.extend(args);
    data.push(!data[1..].iter().copied().fold(0u8, u8::wrapping_add));
    data
}
pub(crate) fn commands(pixels: &[u8], token: u16) -> Result<Vec<Vec<u8>>> {
    let rows = pixels.len() / 12;
    if pixels.len() % 12 != 0 || !matches!(rows, 176 | 240) {
        return Err("P0 点阵与纸型不符".into());
    }
    let [a, b] = token.to_be_bytes();
    let mut out = vec![
        frame(0x20, &[a, b, 0, 0, 0, 0, 0, 0]),
        frame(0x42, &[2]),
        frame(0x45, &[0xc1, 0x2c]),
        frame(0x27, &[12, 0, 96]),
        frame(0x26, &[0xc0, rows as u8]),
        frame(0x25, &[0xc0, 0x31, 0xc0, 0x30]),
    ];
    let mut lines = pixels.chunks_exact(12).peekable();
    while let Some(row) = lines.next() {
        if let Some(cmd) = crate::p2::ink_command(row) {
            out.push(cmd)
        } else {
            let mut blank = 1;
            while lines.next_if(|r| r.iter().all(|&v| v == 0)).is_some() {
                blank += 1
            }
            out.push(vec![27, 74, blank]);
        }
    }
    out.push(frame(0x28, &[]));
    Ok(out)
}
enum Link {
    Hid(Arc<std::sync::Mutex<HidDevice>>),
    Ble {
        p: Peripheral,
        out: Characteristic,
        rx: Pin<Box<dyn Stream<Item = ValueNotification> + Send>>,
    },
}
pub struct Receipt {
    pub state: u8,
    pub page: u16,
}
impl Receipt {
    pub fn idle(&self) -> bool {
        matches!(self.state, 0 | 10)
    }
    pub fn completes(&self, token: u16) -> bool {
        self.page == token && self.idle()
    }
    fn parse(data: &[u8]) -> Result<Self> {
        if data.len() != 8 {
            return Err("P0 状态回执长度不符".into());
        }
        Ok(Self {
            state: data[0],
            page: u16::from_be_bytes([data[3], data[4]]),
        })
    }
}
pub struct Printer {
    pub name: String,
    link: Link,
}
impl Printer {
    pub async fn usb(path: CString) -> Result<Self> {
        tokio::task::spawn_blocking(move || {
            let api = HidApi::new().map_err(|e| e.to_string())?;
            let hid = api.open_path(&path).map_err(|e| e.to_string())?;
            let body = usb::query(&hid, 0x79, &[])?;
            let name = String::from_utf8(body)
                .map_err(|e| e.to_string())?
                .trim_end_matches('\0')
                .to_owned();
            if !matches(&name) {
                return Err("USB 设备名与 P0 不符".into());
            }
            Ok(Self {
                name,
                link: Link::Hid(Arc::new(std::sync::Mutex::new(hid))),
            })
        })
        .await
        .map_err(|e| e.to_string())?
    }
    pub async fn ble(p: Peripheral, name: String) -> Result<Self> {
        let setup = async {
            if !p.is_connected().await.unwrap_or(false) {
                p.connect().await.map_err(|e| e.to_string())?;
            }
            p.discover_services().await.map_err(|e| e.to_string())?;
            let chars = p.characteristics();
            let find = |id| {
                chars
                    .iter()
                    .find(|c| c.service_uuid == SERVICE && c.uuid == id)
                    .cloned()
                    .ok_or("缺少 P0 蓝牙打印特征")
            };
            let out = find(OUT)?;
            let rx = p.notifications().await.map_err(|e| e.to_string())?;
            p.subscribe(&find(IN)?).await.map_err(|e| e.to_string())?;
            Ok::<_, String>((out, rx))
        };
        match timeout(Duration::from_secs(15), setup).await {
            Ok(Ok((out, rx))) => Ok(Self {
                name,
                link: Link::Ble { p, out, rx },
            }),
            result => {
                let _ = timeout(Duration::from_secs(3), p.disconnect()).await;
                match result {
                    Ok(Err(e)) => Err(e),
                    Err(e) => Err(e.to_string()),
                    _ => unreachable!(),
                }
            }
        }
    }
    pub async fn disconnect(&self) -> Result<()> {
        if let Link::Ble { p, .. } = &self.link {
            timeout(Duration::from_secs(4), p.disconnect())
                .await
                .map_err(|_| "P0 蓝牙断开超时")?
                .map_err(|_| "P0 蓝牙断开失败")?;
        }
        Ok(())
    }
    pub async fn connected(&self) -> bool {
        match &self.link {
            Link::Hid(_) => true,
            Link::Ble { p, .. } => crate::ble_connection::connection_state(p).await == Some(true),
        }
    }
}
pub(crate) trait PageLink {
    async fn status(&mut self) -> Result<Receipt>;
    async fn send(&mut self, cmds: Vec<Vec<u8>>) -> Result<()>;
}
impl PageLink for Printer {
    async fn status(&mut self) -> Result<Receipt> {
        let data = match &mut self.link {
            Link::Hid(h) => {
                let h = h.clone();
                tokio::task::spawn_blocking(move || usb::query(&h.lock().unwrap(), 0x70, &[]))
                    .await
                    .map_err(|e| e.to_string())??
            }
            Link::Ble { p, out, rx } => timeout(Duration::from_secs(2), async {
                p.write(out, &frame(0x70, &[]), WriteType::WithoutResponse)
                    .await
                    .map_err(|e| e.to_string())?;
                while let Some(v) = rx.next().await {
                    let b = &v.value;
                    if v.uuid == IN
                        && b.len() == 12
                        && b[..3] == [31, 0x70, 8]
                        && b[1..].iter().copied().fold(0, u8::wrapping_add) == 255
                    {
                        return Ok(b[3..11].to_vec());
                    }
                }
                Err("P0 BLE 已断开".to_owned())
            })
            .await
            .map_err(|_| "P0 状态查询超时")??,
        };
        Receipt::parse(&data)
    }
    async fn send(&mut self, cmds: Vec<Vec<u8>>) -> Result<()> {
        match &self.link {
            Link::Hid(h) => {
                let h = h.clone();
                tokio::task::spawn_blocking(move || usb::send_blocks(&h.lock().unwrap(), &cmds))
                    .await
                    .map_err(|e| e.to_string())?
            }
            Link::Ble { p, out, .. } => {
                let cap = usize::from(p.mtu()).saturating_sub(3).min(120);
                if cap == 0 {
                    return Err("P0 BLE 写入容量无效".into());
                }
                for chunk in cmds.concat().chunks(cap) {
                    timeout(
                        Duration::from_secs(5),
                        p.write(out, chunk, WriteType::WithoutResponse),
                    )
                    .await
                    .map_err(|_| "P0 写入超时")?
                    .map_err(|e| e.to_string())?;
                    sleep(Duration::from_millis(15)).await;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn previous_page_and_current_busy_do_not_acknowledge_a_new_sheet() {
        let mut body = [0, 2, 2, 0x5b, 0x1c, 0x33, 1, 0x10];
        assert!(!Receipt::parse(&body).unwrap().completes(0xc557));
        body[3..5].copy_from_slice(&[0xc5, 0x57]);
        body[0] = 1;
        assert!(!Receipt::parse(&body).unwrap().completes(0xc557));
        body[0] = 0;
        assert!(Receipt::parse(&body).unwrap().completes(0xc557));
    }
    #[test]
    fn both_stocks_emit_their_full_feed_and_one_page_end() {
        for rows in [176, 240] {
            let mut pixels = vec![0; rows * 12];
            pixels[15] = 0x80;
            let page = commands(&pixels, 0x5b1c).unwrap();
            assert_eq!(page[0], [31, 32, 8, 91, 28, 0, 0, 0, 0, 0, 0, 96]);
            assert_eq!(page[4], frame(0x26, &[0xc0, rows as u8]));
            assert_eq!(
                page[6..],
                [
                    vec![27, 74, 1],
                    vec![31, 43, 3, 1, 128],
                    vec![27, 74, rows as u8 - 2],
                    vec![31, 40, 0, 215]
                ]
            );
        }
    }
}
