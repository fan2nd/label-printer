use super::*;
use btleplug::{
    api::{Central, Manager as _, Peripheral as _, ScanFilter},
    platform::{Adapter, Manager, Peripheral},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::CString,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Mutex as AsyncMutex;
pub type Devices = Arc<Mutex<BTreeMap<String, Arc<AsyncMutex<Device>>>>>;
enum Port {
    Ble(Adapter, Peripheral),
    Hid(CString),
    Serial(String),
}
struct Candidate {
    key: String,
    name: String,
    model: Model,
    serial: Option<String>,
    port: Port,
}
impl Candidate {
    async fn open(self, devices: Devices) -> Result<()> {
        let usb = !matches!(self.port, Port::Ble(..));
        let mut device = match self.port {
            Port::Ble(a, p) => match self.model {
                Model::N1 => Device::N1(
                    crate::printer::Printer::connect_endpoint(a, p, self.name.clone()).await?,
                ),
                Model::P0 => Device::P0(crate::p0::Printer::ble(p, self.name.clone()).await?),
                Model::P2 => {
                    Device::P2(crate::p2::Printer::connect_endpoint(a, p, self.name.clone()).await?)
                }
            },
            Port::Hid(p) if self.model == Model::P0 => {
                Device::P0(crate::p0::Printer::usb(p).await?)
            }
            Port::Hid(p) => Device::P2Usb(crate::p2::usb::Printer::connect_path(p).await?),
            Port::Serial(p) => Device::N1(crate::printer::Printer::connect_usb(p).await?),
        };
        let name = if usb && self.model == Model::N1 {
            self.name.as_str()
        } else {
            device.name()
        };
        let advertised = name
            .rsplit_once(" [")
            .and_then(|(_, n)| n.strip_suffix(']'))
            .unwrap_or(name);
        let serial = self
            .serial
            .as_deref()
            .or_else(|| {
                advertised
                    .strip_prefix(self.model.name())
                    .and_then(|s| s.strip_prefix(['-', '_']))
            })
            .filter(|s| !s.trim().is_empty());
        let mut c = db::open()?;
        let serial = serial.map(|s| {
            s.strip_prefix(&format!("{}_", self.model.name()))
                .unwrap_or(s)
        });
        let id = db::register(&mut c, &self.key, usb, self.model, name, serial)?;
        if self.model == Model::P2 && name != "P2" && !name.is_empty() {
            let migrated = c
                .execute(
                    "insert or ignore into config(key,value) values(?,?)",
                    [format!("quality-id:{id}"), name.into()],
                )
                .map_err(err)?;
            if migrated == 1 {
                for (_, m, _) in crate::core::builtin_media()
                    .iter()
                    .filter(|(model, _, _)| *model == Model::P2)
                {
                    if let Some(profile) = crate::quality::preferred(name, m)? {
                        crate::quality::remember(&id, m.id, Some(profile.id))?;
                    }
                }
            }
        }
        if let Device::N1(n) = &mut device {
            if let Some(code) = n.read_stock_barcode().await {
                record_stock(&c, &id, &code)?;
            }
        }
        devices
            .lock()
            .unwrap()
            .insert(self.key, Arc::new(AsyncMutex::new(device)));
        Ok(())
    }
}
pub(super) fn record_stock(c: &rusqlite::Connection, id: &str, code: &str) -> Result<()> {
    let key = format!("rfid:{id}");
    let old = super::mqtt::read(c, &key)?;
    if old.as_deref() == Some(code) {
        return Ok(());
    }
    let stock = crate::core::builtin_media()
        .iter()
        .find(|(m, _, codes)| *m == Model::N1 && codes.contains(&code))
        .map(|(_, m, _)| m.id.to_string());
    let tx = c.unchecked_transaction().map_err(err)?;
    tx.execute("update machines set material=case when media is ?1 then material else '' end,media=?1 where id=?2",rusqlite::params![stock,id]).map_err(err)?;
    super::mqtt::setting(&tx, &key, code)?;
    tx.commit().map_err(err)
}
fn usb_candidates() -> Result<Vec<Candidate>> {
    let mut out = Vec::new();
    for p in serialport::available_ports().map_err(err)? {
        let serialport::SerialPortType::UsbPort(info) = p.port_type else {
            continue;
        };
        if cfg!(target_os = "macos") && p.port_name.starts_with("/dev/tty.") {
            continue;
        }
        let name = info.product.unwrap_or_default();
        if name
            .split([' ', '-', '_'])
            .any(|s| s.eq_ignore_ascii_case("N1"))
        {
            out.push(Candidate {
                key: format!("serial:{}", p.port_name),
                model: Model::N1,
                serial: info.serial_number,
                name,
                port: Port::Serial(p.port_name),
            })
        }
    }
    for i in hidapi::HidApi::new()
        .map_err(err)?
        .device_list()
        .filter(|i| {
            i.vendor_id() == 0x3533
                && (i.product_id() == 0x5a11
                    || (i.product_id() == 0x5c40 && i.usage_page() == 0xff))
        })
    {
        out.push(Candidate {
            key: format!("hid:{}", i.path().to_string_lossy()),
            name: String::new(),
            model: if i.product_id() == 0x5c40 {
                Model::P0
            } else {
                Model::P2
            },
            serial: None,
            port: Port::Hid(i.path().into()),
        });
    }
    Ok(out)
}
type Retries = BTreeMap<String, (std::time::Instant, Duration)>;
async fn scan(devices: &Devices, candidates: Vec<Candidate>, usb: bool, retries: &mut Retries) {
    let known: BTreeSet<_> = candidates.iter().map(|p| p.key.clone()).collect();
    let snapshot = devices.lock().unwrap().clone();
    for (key, dev) in snapshot {
        if usb == key.starts_with("ble:") {
            continue;
        }
        let Ok(d) = dev.try_lock() else { continue };
        if (!usb || known.contains(&key)) && d.is_connected().await {
            continue;
        }
        devices.lock().unwrap().remove(&key);
        if let Ok(c) = db::open() {
            let _ = c.execute("update endpoints set online=0 where key=?", [key]);
        }
    }
    let missing: Vec<_> = candidates
        .into_iter()
        .filter(|c| !devices.lock().unwrap().contains_key(&c.key))
        .collect();
    retries.retain(|key, _| known.contains(key));
    let attempts = missing
        .into_iter()
        .filter(|c| {
            retries
                .get(&c.key)
                .is_none_or(|(when, _)| std::time::Instant::now() >= *when)
        })
        .map(|c| {
            let key = c.key.clone();
            let live = devices.clone();
            async move { (key, c.open(live).await) }
        });
    for (key, result) in futures::future::join_all(attempts).await {
        if result.is_ok() {
            retries.remove(&key);
        } else {
            let delay = retries
                .get(&key)
                .map(|(_, t)| (*t * 2).min(Duration::from_secs(30)))
                .unwrap_or(Duration::from_secs(3));
            retries.insert(key, (std::time::Instant::now() + delay, delay));
        }
    }
}
pub async fn usb(devices: Devices) {
    let mut retries = Retries::new();
    loop {
        if let Ok(Ok(items)) = tokio::task::spawn_blocking(usb_candidates).await {
            scan(&devices, items, true, &mut retries).await
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}
pub async fn ble(devices: Devices) {
    let mut retries = Retries::new();
    loop {
        if let Ok(manager) = Manager::new().await {
            if let Ok(adapters) = manager.adapters().await {
                for adapter in &adapters {
                    let _ = adapter.start_scan(ScanFilter::default()).await;
                }
                if !adapters.is_empty() {
                    loop {
                        tokio::time::sleep(Duration::from_secs(4)).await;
                        let mut items = Vec::new();
                        let mut working = false;
                        for a in &adapters {
                            if let Ok(peripherals) = a.peripherals().await {
                                working = true;
                                for p in peripherals {
                                    let Some(name) = p
                                        .properties()
                                        .await
                                        .ok()
                                        .flatten()
                                        .and_then(|v| v.local_name)
                                    else {
                                        continue;
                                    };
                                    let model = if crate::p2::is_p2(&name) {
                                        Model::P2
                                    } else if crate::p0::matches(&name) {
                                        Model::P0
                                    } else if name.split(['-', '_']).next() == Some("N1") {
                                        Model::N1
                                    } else {
                                        continue;
                                    };
                                    items.push(Candidate {
                                        key: format!("ble:{}", p.id()),
                                        model,
                                        name,
                                        serial: None,
                                        port: Port::Ble(a.clone(), p),
                                    });
                                }
                            }
                        }
                        scan(&devices, items, false, &mut retries).await;
                        if !working {
                            break;
                        }
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}
