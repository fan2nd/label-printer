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
        let mut device = match self.port {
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
        if let Err(e) = db::register(&mut c, &self.key, usb, self.model, name, serial) {
            let _ = device.disconnect().await;
            return Err(e);
        }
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
    let paused = paused_keys(&c)?;
    let missing: Vec<_> = candidates
        .into_iter()
        .filter(|c| !paused.contains(&c.key) && !devices.lock().unwrap().contains_key(&c.key))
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
            "update discovered set state='connecting',reason='' where key=? and state<>'paused'",
            [key],
        )
        .map_err(err)?;
    }
    for key in known
        .iter()
        .filter(|key| devices.lock().unwrap().contains_key(*key))
    {
        let tx = c.unchecked_transaction().map_err(err)?;
        if tx.execute("update discovered set state='online',reason='' where key=? and state not in ('online','paused')",[key]).map_err(err)?>0{
            tx.execute("update endpoints set online=1 where key=? and machine in (select id from machines where paused=0)",[key]).map_err(err)?;
        }
        tx.commit().map_err(err)?;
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
            Err(e) => {
                eprintln!("连接 {key}: {e}");
                let why = if e.contains("超时") || e.contains("elapsed") {
                    "连接超时，请检查电源后重试"
                } else if e.contains("特征") || e.contains("服务") {
                    "未找到打印服务，请重新连接"
                } else if usb {
                    "USB 连接失败，请检查数据线和设备占用"
                } else {
                    "蓝牙连接失败，请检查电源和设备占用"
                };
                ("failed", why)
            }
        };
        c.execute(
            "update discovered set state=?,reason=? where key=? and state='connecting'",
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
fn paused_keys(c: &rusqlite::Connection) -> Result<BTreeSet<String>> {
    let mut q = c
        .prepare("select key from discovered where state='paused'")
        .map_err(err)?;
    let keys = q
        .query_map([], |r| r.get(0))
        .map_err(err)?
        .collect::<rusqlite::Result<_>>()
        .map_err(err)?;
    Ok(keys)
}
pub(super) async fn release_paused(devices: Devices) {
    loop {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let Ok(keys) = db::open().and_then(|c| paused_keys(&c)) else {
            continue;
        };
        for key in keys {
            let Some(handle) = devices.lock().unwrap().get(&key).cloned() else {
                continue;
            };
            let Ok(mut device) = handle.try_lock() else {
                continue;
            };
            devices.lock().unwrap().remove(&key);
            if let Err(e) = device.disconnect().await {
                eprintln!("断开 {key}: {e}");
                if let Ok(c) = db::open() {
                    let _=c.execute("update discovered set reason='未确认断开，请检查设备' where key=? and state='paused'",[key]);
                }
            }
        }
    }
}
async fn manual_request(usb: bool) {
    loop {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let requested = db::open().and_then(|c| {
            c.query_row(
                "select exists(select 1 from discovered where usb=?1 and state='requested'
             union all select 1 from scan_requests where usb=?1 and state='requested')",
                [usb],
                |r| r.get::<_, bool>(0),
            )
            .map_err(err)
        });
        if matches!(requested, Ok(true)) {
            return;
        }
    }
}
async fn adapters() -> Result<Vec<Adapter>> {
    let manager = Manager::new().await.map_err(|_| "蓝牙初始化失败")?;
    let mut live = Vec::new();
    for a in manager.adapters().await.map_err(|_| "读取蓝牙适配器失败")? {
        if a.start_scan(ScanFilter::default()).await.is_ok() {
            live.push(a)
        }
    }
    if live.is_empty() {
        return Err("无法启动蓝牙扫描，请检查系统蓝牙和权限".into());
    }
    Ok(live)
}
#[derive(Default)]
struct BluetoothScan {
    active: Vec<Adapter>,
    // macOS can keep initialization pending while the user answers the permission dialog.
    initializing: Option<futures::future::LocalBoxFuture<'static, Result<Vec<Adapter>>>>,
}
async fn ble_candidates(scanning: &mut BluetoothScan) -> Result<Vec<Candidate>> {
    if scanning.active.is_empty() {
        let result = scanning
            .initializing
            .get_or_insert_with(|| Box::pin(adapters()))
            .await;
        scanning.initializing = None;
        scanning.active = result?;
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    let mut items = BTreeMap::new();
    for a in &scanning.active {
        for p in a.peripherals().await.map_err(|_| "蓝牙扫描中断")? {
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
            let key = format!("ble:{}", p.id());
            items.insert(
                key.clone(),
                Candidate {
                    key,
                    model,
                    name,
                    serial: None,
                    port: Port::Ble(a.clone(), p),
                },
            );
        }
    }
    Ok(items.into_values().collect())
}
async fn enumerate(usb: bool, scanning: &mut BluetoothScan) -> Result<Vec<Candidate>> {
    if usb {
        tokio::task::spawn_blocking(usb_candidates)
            .await
            .map_err(|_| "USB 枚举失败")?
            .map_err(|_| "USB 枚举失败，请检查连接".into())
    } else {
        ble_candidates(scanning).await
    }
}
fn end_scan(c: &rusqlite::Connection, usb: bool, error: Option<&str>) -> Result<()> {
    let tx = c.unchecked_transaction().map_err(err)?;
    if let Some(reason) = error {
        tx.execute("update discovered set state='failed',reason=? where usb=? and state in ('requested','connecting')",rusqlite::params![reason,usb]).map_err(err)?;
    }
    tx.execute(
        "insert into scan_requests(usb,state,reason) values(?1,'done',?2)
         on conflict(usb) do update set state='done',reason=excluded.reason
         where state='scanning' or (state='done' and reason<>excluded.reason)",
        rusqlite::params![usb, error.unwrap_or_default()],
    )
    .map_err(err)?;
    tx.commit().map_err(err)
}
pub(super) async fn discover(devices: Devices, link: std::rc::Rc<ScanLink>, usb: bool) {
    use tokio::time::timeout;
    let mut retries = Retries::new();
    let mut scanning = BluetoothScan::default();
    loop {
        if let Ok(c) = db::open() {
            if c.execute(
                "update scan_requests set state='scanning' where usb=? and state='requested'",
                [usb],
            )
            .unwrap_or(0)
                > 0
            {
                retries.clear()
            }
        }
        let result = match timeout(Duration::from_secs(8), enumerate(usb, &mut scanning)).await {
            Ok(Ok(items)) => timeout(
                Duration::from_secs(25),
                scan(&devices, items, usb, &mut retries),
            )
            .await
            .unwrap_or_else(|_| Err("连接超时，请重试".into())),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(if usb {
                "USB 扫描超时"
            } else {
                "蓝牙扫描超时，请检查蓝牙开关和应用权限"
            }
            .into()),
        };
        if result.is_err() {
            scanning.active.clear()
        }
        if let Ok(c) = db::open() {
            if let Err(e) = end_scan(&c, usb, result.as_ref().err().map(String::as_str)) {
                eprintln!("扫描状态：{e}")
            }
        }
        *link.outcome.borrow_mut() = Some(result);
        tokio::select! {
        _=link.wake.notified()=>retries.clear(),
        _=manual_request(usb)=>{},
        _=tokio::time::sleep(Duration::from_secs(if usb{3}else{4}))=>{}
        }
    }
}

#[cfg(test)]
mod manual_tests {
    use super::*;
    #[test]
    fn failed_scan_finishes_requests_without_overriding_cancellation() {
        let c = rusqlite::Connection::open_in_memory().unwrap();
        db::init(&c).unwrap();
        c.execute_batch("insert into discovered(key,usb,name,state) values ('ble:a',0,'A','requested'),('ble:b',0,'B','connecting'),('hid:c',1,'C','requested');insert into scan_requests values(0,'scanning','')").unwrap();
        db::connection(&c, "ble:b", false).unwrap();
        end_scan(&c, false, Some("蓝牙扫描超时")).unwrap();
        let state = |k: &str| {
            c.query_row("select state from discovered where key=?", [k], |r| {
                r.get::<_, String>(0)
            })
            .unwrap()
        };
        assert_eq!(state("ble:a"), "failed");
        assert_eq!(state("ble:b"), "paused");
        assert_eq!(state("hid:c"), "requested");
        assert_eq!(
            c.query_row("select state from scan_requests", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "done"
        );
    }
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
