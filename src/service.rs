pub mod db;
mod discovery;
mod layout;
pub mod manual;
mod mqtt;
pub mod panel;
mod worker;
use crate::core::{Media, Row, Template};
use crate::device::{Device, Model};
use db::Result;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn default_sequence() -> String {
    "0001".into()
}
fn one() -> usize {
    1
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    Usb,
    Ble,
}
impl Transport {
    pub fn label(self) -> &'static str {
        match self {
            Self::Usb => "USB",
            Self::Ble => "BLE",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub job_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<Model>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<String>,
    #[serde(default = "default_sequence")]
    pub sequence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<Transport>,
    #[serde(default)]
    pub device: Option<Uuid>,
    #[serde(default)]
    pub media: Option<Uuid>,
    #[serde(default)]
    pub material: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub fields: Row,
    #[serde(default)]
    pub qr: Option<String>,
    #[serde(default)]
    pub barcode: Option<String>,
    #[serde(default)]
    pub image: Option<crate::picture::Picture>,
    #[serde(default)]
    pub template: Option<Template>,
    #[serde(default)]
    pub allow_split: bool,
    #[serde(default = "one")]
    pub copies: usize,
    #[serde(default)]
    pub density: Option<u8>,
    #[serde(default)]
    pub(crate) raster: Option<Vec<u8>>,
}
pub fn media_list() -> Result<Vec<Media>> {
    Ok(crate::core::builtin_media()
        .iter()
        .map(|(_, m, _)| m.clone())
        .chain(crate::storage::media()?)
        .collect())
}
pub fn ensure() -> Result<()> {
    let c = db::open()?;
    db::init(&c)?;
    if running()? {
        return Ok(());
    }
    let mut cmd = std::process::Command::new(std::env::current_exe().map_err(err)?);
    cmd.args(["service", "run"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.spawn().map_err(err)?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
fn lock() -> Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(crate::storage::path("print-center.lock")?)
        .map_err(err)
}
fn running() -> Result<bool> {
    match lock()?.try_lock() {
        Ok(()) => Ok(false),
        Err(std::fs::TryLockError::WouldBlock) => Ok(true),
        Err(e) => Err(err(e)),
    }
}
pub fn run() -> Result<()> {
    let c = db::open()?;
    db::init(&c)?;
    let guard = lock()?;
    match guard.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
        Err(e) => return Err(err(e)),
    }
    db::recover(&c)?;
    let runtime = tokio::runtime::Runtime::new().map_err(err)?;
    tokio::task::LocalSet::new().block_on(&runtime, async {
        let devices = discovery::Devices::default();
        let scans = discovery::Scans::default();
        tokio::task::spawn_local(discovery::ble(devices.clone(), scans.ble.clone()));
        tokio::task::spawn_local(discovery::usb(devices.clone(), scans.usb.clone()));
        std::thread::spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(mqtt::listen())
        });
        worker::schedule(devices, scans).await
    })
}
pub fn ready_id(model: Model, usb: bool, port: Option<&str>) -> Result<Option<db::Machine>> {
    let c = db::open()?;
    let mut found = Vec::new();
    for m in db::machines(&c)?
        .into_iter()
        .filter(|m| m.online && !m.ambiguous && m.model == model)
    {
        if c.query_row("select exists(select 1 from endpoints where machine=? and online and usb=? and (?3 is null or key='serial:'||?3))",rusqlite::params![m.id,usb,port],|r|r.get::<_,bool>(0)).map_err(err)?{found.push(m)}
    }
    if found.len() > 1 {
        return Err("有多台匹配设备，请在打印中心指定设备 UUID。".into());
    }
    Ok(found.pop())
}
#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    action: Action,
}
#[derive(clap::Subcommand)]
enum Action {
    Run,
    Devices,
    Jobs,
    Submit {
        file: std::path::PathBuf,
    },
    Resume {
        id: Uuid,
        action: String,
    },
    Broker {
        file: std::path::PathBuf,
    },
    Preview {
        file: std::path::PathBuf,
        output: std::path::PathBuf,
        #[arg(long, default_value_t = 1)]
        page: usize,
    },
    Stock {
        id: Uuid,
        media: Uuid,
        material: String,
    },
    Bind {
        id: Uuid,
        other: Uuid,
        #[arg(long)]
        distinct: bool,
    },
}
impl Args {
    pub fn execute(self) -> Result<()> {
        if matches!(self.action, Action::Run) {
            return run();
        }
        if matches!(self.action, Action::Preview { .. }) {
            db::init(&db::open()?)?
        } else {
            ensure()?
        }
        let mut c = db::open()?;
        match self.action {
            Action::Run => unreachable!(),
            Action::Devices => {
                for m in db::machines(&c)? {
                    println!(
                        "{}  {}  {}  {}  {}",
                        m.id,
                        m.alias,
                        match (m.usb, m.ble) {
                            (true, true) => "USB、BLE 在线",
                            (true, false) => "USB 在线",
                            (false, true) => "BLE 在线",
                            _ => "离线",
                        },
                        m.media.unwrap_or_default(),
                        m.material
                    )
                }
            }
            Action::Jobs => {
                for j in db::jobs(&c)? {
                    println!(
                        "{}  {}  {}/{}  {}",
                        j.id, j.phase, j.done, j.total, j.reason
                    );
                    for a in j.attempts {
                        println!(
                            "  第 {} 张  {}  {}  本张 {:04X}  回执 {}",
                            a.page,
                            a.link,
                            a.status,
                            a.token,
                            a.received
                                .map(|r| format!("{r:04X}"))
                                .unwrap_or_else(|| "—".into())
                        );
                    }
                }
            }
            Action::Bind {
                id,
                other,
                distinct,
            } => {
                if distinct {
                    db::separate(&c, &id.to_string(), &other.to_string())?
                } else {
                    db::resolve(&mut c, &id.to_string(), Some(&other.to_string()))?
                }
            }
            Action::Stock {
                id,
                media,
                material,
            } => set_stock(&c, &id.to_string(), media, &material)?,
            Action::Resume { id, action } => db::resume(&mut c, &id.to_string(), &action)?,
            Action::Broker { file } => {
                mqtt::configure(&c, &std::fs::read_to_string(file).map_err(err)?)?
            }
            Action::Submit { file } => {
                let r: Request =
                    serde_json::from_slice(&std::fs::read(file).map_err(err)?).map_err(err)?;
                println!("{} {}", r.job_id, db::submit(&mut c, &r)?);
            }
            Action::Preview { file, output, page } => {
                use base64::Engine;
                let r: Request =
                    serde_json::from_slice(&std::fs::read(file).map_err(err)?).map_err(err)?;
                let (_, _, pages) = preview(&c, &r)?;
                let p = pages
                    .get(page.checked_sub(1).ok_or("页码从1开始")?)
                    .ok_or("页码超出范围")?;
                std::fs::write(
                    output,
                    base64::engine::general_purpose::STANDARD
                        .decode(p.preview.split_once(',').ok_or("点阵缺失")?.1)
                        .map_err(err)?,
                )
                .map_err(err)?;
                println!("共 {} 页", pages.len());
            }
        }
        Ok(())
    }
}
fn set_stock(c: &rusqlite::Connection, id: &str, media: Uuid, material: &str) -> Result<()> {
    let m = db::machines(c)?
        .into_iter()
        .find(|m| m.id == id)
        .ok_or("设备不存在")?;
    if !media_list()?
        .iter()
        .any(|s| s.id == media && m.model.supports(s))
    {
        return Err("设备不支持该纸型".into());
    }
    c.execute(
        "update machines set media=?,material=? where id=?",
        rusqlite::params![media.to_string(), material, id],
    )
    .map_err(err)?;
    Ok(())
}
fn preview(c: &rusqlite::Connection, r: &Request) -> Result<(Media, Model, Vec<layout::Page>)> {
    let machines = db::machines(c)?;
    let target = machines
        .iter()
        .find(|m| r.device.is_some_and(|id| id.to_string() == m.id));
    let media = r
        .media
        .map(|i| i.to_string())
        .or_else(|| target.and_then(|m| m.media.clone()))
        .ok_or("请选择纸型")?;
    let stock = media_list()?
        .into_iter()
        .find(|m| m.id.to_string() == media)
        .ok_or("未知纸型")?;
    let model = target
        .map(|m| m.model)
        .or(r.model)
        .or_else(|| {
            crate::core::builtin_media()
                .iter()
                .find(|(_, m, _)| m.id == stock.id)
                .map(|s| s.0)
        })
        .unwrap_or(Model::P2);
    let mut pages = layout::prepare(
        r,
        &stock,
        model,
        target.map(|m| m.id.as_str()).unwrap_or(""),
    )?;
    for page in &mut pages {
        page.preview = crate::raster::reading_preview(std::mem::take(&mut page.preview), model)?.0;
    }
    Ok((stock, model, pages))
}
pub struct Client {
    pub transport: Option<Transport>,
    pub id: String,
    pub name: String,
}
impl Client {
    pub async fn send(&self, pixels: &[u8], level: u8, media: &Media) -> Result<()> {
        let mut c = db::open()?;
        let id = Uuid::new_v4();
        let m = db::machines(&c)?
            .into_iter()
            .find(|m| m.id == self.id)
            .ok_or("设备不存在")?;
        if m.media.as_deref() != Some(&media.id.to_string()) {
            return Err(format!(
                "请在打印中心为 {} 登记当前装入的 {}。",
                m.alias, media.name
            ));
        }
        let r = Request {
            model: None,
            port: None,
            transport: self.transport,
            job_id: id,
            sequence: default_sequence(),
            device: Some(Uuid::parse_str(&self.id).map_err(err)?),
            media: Some(media.id),
            material: String::new(),
            title: String::new(),
            fields: Row::new(),
            template: None,
            qr: None,
            barcode: None,
            image: None,
            copies: 1,
            allow_split: false,
            density: Some(level),
            raster: Some(pixels.to_vec()),
        };
        db::submit_from(&mut c, &r, "本机打印")?;
        loop {
            let (s, reason): (String, String) = c
                .query_row(
                    "select phase,reason from jobs where id=?",
                    [id.to_string()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(err)?;
            match s.as_str() {
                "finished" => return Ok(()),
                "held" | "uncertain" => return Err(format!("{reason} · 请在打印中心处理。")),
                _ => {}
            }
            tokio::time::sleep(std::time::Duration::from_millis(160)).await;
        }
    }
}
