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
        let device = match self.port {
            Port::Ble(a, p) => match self.model {
                Model::P0 => Device::P0(crate::p0::Printer::ble(p, self.name.clone()).await?),
                Model::P2 => {
                    Device::P2(crate::p2::Printer::connect_endpoint(a, p, self.name.clone()).await?)
                }
            },
            Port::Hid(p) if self.model == Model::P0 => {
                Device::P0(crate::p0::Printer::usb(p).await?)
            }
            Port::Hid(p) => Device::P2Usb(crate::p2::usb::Printer::connect_path(p).await?),
        };
        let name = device.name();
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
        db::register(&mut c, &self.key, usb, self.model, name, serial)?;
        devices
            .lock()
            .unwrap()
            .insert(self.key, Arc::new(AsyncMutex::new(device)));
        Ok(())
    }
}
fn usb_candidates() -> Result<Vec<Candidate>> {
    let mut out = Vec::new();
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
fn sync_candidates(
    c: &rusqlite::Connection,
    candidates: &[Candidate],
    usb: bool,
    retries: &mut Retries,
) -> Result<()> {
    let tx = c.unchecked_transaction().map_err(err)?;
    for item in candidates {
        let name = if item.name.is_empty() {
            item.model.name()
        } else {
            &item.name
        };
        tx.execute("insert into discovered(key,usb,name,state) values(?,?,?, 'available') on conflict(key) do update set name=excluded.name where name<>excluded.name",
            rusqlite::params![item.key,usb,name]).map_err(err)?;
    }
    let requested = tx
        .prepare("select key from discovered where usb=? and state='requested'")
        .map_err(err)?
        .query_map([usb], |row| row.get::<_, String>(0))
        .map_err(err)?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(err)?;
    for key in &requested {
        retries.remove(key);
        if !candidates.iter().any(|item| item.key == *key) {
            tx.execute("update discovered set state='failed',reason='未发现设备，请检查连接后重试' where key=?",[key]).map_err(err)?;
        }
    }
    tx.commit().map_err(err)?;
    Ok(())
}
async fn scan(
    devices: &Devices,
    candidates: Vec<Candidate>,
    usb: bool,
    retries: &mut Retries,
) -> Result<BTreeMap<String, Model>> {
    let c = db::open()?;
    sync_candidates(&c, &candidates, usb, retries)?;
    let models: BTreeMap<_, _> = candidates
        .iter()
        .map(|c| (c.key.clone(), c.model))
        .collect();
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
        c.execute("update discovered set state='failed',reason='设备已断开' where key=? and state='online'",[&key]).map_err(err)?;
        if let Ok(c) = db::open() {
            let _ = c.execute("update endpoints set online=0 where key=?", [key]);
        }
    }
    let missing: Vec<_> = candidates
        .into_iter()
        .filter(|c| !devices.lock().unwrap().contains_key(&c.key))
        .collect();
    retries.retain(|key, _| known.contains(key));
    let attempts: Vec<_> = missing
        .into_iter()
        .filter(|c| {
            retries
                .get(&c.key)
                .is_none_or(|(when, _)| std::time::Instant::now() >= *when)
        })
        .map(|c| {
            let key = c.key.clone();
            let live = devices.clone();
            (key, c, live)
        })
        .collect();
    for (key, _, _) in &attempts {
        c.execute(
            "update discovered set state='connecting',reason='' where key=?",
            [key],
        )
        .map_err(err)?;
    }
    for key in known
        .iter()
        .filter(|key| devices.lock().unwrap().contains_key(*key))
    {
        c.execute(
            "update discovered set state='online',reason='' where key=? and state<>'online'",
            [key],
        )
        .map_err(err)?;
    }
    for (key, result) in futures::future::join_all(
        attempts
            .into_iter()
            .map(|(key, item, live)| async move { (key, item.open(live).await) }),
    )
    .await
    {
        let (state, reason) = match &result {
            Ok(()) => ("online", ""),
            Err(e) => ("failed", e.as_str()),
        };
        c.execute(
            "update discovered set state=?,reason=? where key=?",
            rusqlite::params![state, reason, key],
        )
        .map_err(err)?;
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
    Ok(models
        .into_iter()
        .filter(|(key, _)| retries.contains_key(key))
        .collect())
}
#[derive(Default)]
pub(super) struct ScanLink {
    wake: tokio::sync::Notify,
    requested: std::cell::Cell<Option<std::time::Instant>>,
    outcome: std::cell::RefCell<Option<std::result::Result<BTreeMap<String, Model>, String>>>,
}
impl ScanLink {
    fn request(&self, new_job: bool) {
        let elapsed = self.requested.get().map(|t| t.elapsed());
        if elapsed.is_some_and(|t| t < Duration::from_secs(30))
            && (!new_job || self.outcome.borrow().is_none())
        {
            return;
        }
        self.requested.set(Some(std::time::Instant::now()));
        *self.outcome.borrow_mut() = None;
        self.wake.notify_one();
    }
    pub fn waiting_status(
        &self,
        new_job: bool,
        c: &rusqlite::Connection,
        machine: Option<&str>,
        request: &Request,
    ) -> Result<String> {
        self.request(new_job);
        match self.outcome.borrow().as_ref() {
            None => Ok("正在重新扫描".into()),
            Some(Err(reason)) => Ok(reason.clone()),
            Some(Ok(failed)) => {
                for (key, model) in failed {
                    if request.model.is_some_and(|m| m != *model) {
                        continue;
                    }
                    if let Some(id) = machine {
                        let matches = c
                            .query_row(
                                "select exists(select 1 from endpoints where machine=? and key=?)",
                                rusqlite::params![id, key],
                                |r| r.get::<_, bool>(0),
                            )
                            .map_err(err)?;
                        if !matches {
                            continue;
                        }
                    }
                    return Ok("已发现设备，连接失败".into());
                }
                Ok("未发现匹配设备".into())
            }
        }
    }
}
#[derive(Default, Clone)]
pub(super) struct Scans {
    pub usb: std::rc::Rc<ScanLink>,
    pub ble: std::rc::Rc<ScanLink>,
}
// A GUI can be attached to a separately running headless owner.
async fn manual_request(usb: bool) {
    loop {
        tokio::time::sleep(Duration::from_millis(350)).await;
        if db::open()
            .and_then(|c| {
                c.query_row(
                    "select exists(select 1 from discovered where usb=? and state='requested')",
                    [usb],
                    |r| r.get::<_, bool>(0),
                )
                .map_err(err)
            })
            .unwrap_or(false)
        {
            return;
        }
    }
}
pub(super) async fn usb(devices: Devices, link: std::rc::Rc<ScanLink>) {
    let mut retries = Retries::new();
    loop {
        let result = match tokio::task::spawn_blocking(usb_candidates).await {
            Ok(Ok(items)) => scan(&devices, items, true, &mut retries).await,
            _ => {
                if let Ok(c) = db::open() {
                    let _=c.execute("update discovered set state='failed',reason='USB 枚举失败，请检查连接后重试' where usb=1 and state='requested'",[]);
                }
                Err("USB 枚举失败".into())
            }
        };
        *link.outcome.borrow_mut() = Some(result);
        tokio::select! {_=link.wake.notified()=>retries.clear(),_=manual_request(true)=>{},_=tokio::time::sleep(Duration::from_secs(3))=>{}}
    }
}
pub(super) async fn ble(devices: Devices, link: std::rc::Rc<ScanLink>) {
    let mut retries = Retries::new();
    'restart: loop {
        if let Ok(manager) = Manager::new().await {
            if let Ok(adapters) = manager.adapters().await {
                let mut scanning = Vec::new();
                for adapter in adapters {
                    if adapter.start_scan(ScanFilter::default()).await.is_ok() {
                        scanning.push(adapter);
                    }
                }
                if !scanning.is_empty() {
                    loop {
                        tokio::select! {
                            _=link.wake.notified()=>{
                                retries.clear();
                                for a in &scanning {let _=a.stop_scan().await;}
                                continue 'restart;
                            }
                            _=manual_request(false)=>{},
                            _=tokio::time::sleep(Duration::from_secs(4))=>{}
                        }
                        let mut items = Vec::new();
                        let mut working = false;
                        for a in &scanning {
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
                        let failed = scan(&devices, items, false, &mut retries).await;
                        *link.outcome.borrow_mut() = Some(failed);
                        if !working {
                            break;
                        }
                    }
                }
            }
        }
        if let Ok(c) = db::open() {
            let _=c.execute("update discovered set state='failed',reason='蓝牙扫描未能启动或中断' where usb=0 and state='requested'",[]);
        }
        *link.outcome.borrow_mut() = Some(Err("蓝牙扫描未能启动或中断".into()));
        tokio::select! {_=link.wake.notified()=>retries.clear(),_=tokio::time::sleep(Duration::from_secs(5))=>{}}
    }
}

#[cfg(test)]
mod manual_tests {
    use super::*;
    #[test]
    fn restarting_keeps_known_links_and_a_manual_retry_only_clears_its_own_delay() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        db::init(&c).unwrap();
        c.execute(
            "insert into machines(id,model,alias) values('a','P0','前台')",
            [],
        )
        .unwrap();
        for key in ["hid:a", "hid:b", "hid:gone"] {
            c.execute(
                "insert into endpoints(key,machine,usb,online) values(?,'a',1,1)",
                [key],
            )
            .unwrap();
        }
        db::recover(&c).unwrap();
        c.execute(
            "update discovered set state='requested' where key <> 'hid:b'",
            [],
        )
        .unwrap();
        let candidates = ["a", "b"].map(|id| Candidate {
            key: format!("hid:{id}"),
            name: "P0".into(),
            serial: None,
            model: Model::P0,
            port: Port::Hid(CString::new(id).unwrap()),
        });
        let mut retries = Retries::new();
        for item in &candidates {
            retries.insert(
                item.key.clone(),
                (
                    std::time::Instant::now() + Duration::from_secs(30),
                    Duration::from_secs(30),
                ),
            );
        }
        sync_candidates(&c, &candidates, true, &mut retries).unwrap();
        assert!(!retries.contains_key("hid:a") && retries.contains_key("hid:b"));
        assert_eq!(
            c.query_row(
                "select state from discovered where key='hid:gone'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "failed"
        );
    }
}
