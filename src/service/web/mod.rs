use super::{db, err, manual, media_list, Model, Template, Transport};
use crate::{core, raster, safety, storage};
use axum::{
    extract::{ws::Message, DefaultBodyLimit, Path, WebSocketUpgrade},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use db::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::{
    net::TcpListener,
    time::{sleep, Duration},
};
use uuid::Uuid;
mod artwork;
mod mcp;
mod print;
use std::{num::NonZeroU16, sync::OnceLock};

static LISTEN_PORT: OnceLock<u16> = OnceLock::new();

#[derive(Default, Deserialize, serde::Serialize)]
struct Config {
    port: Option<NonZeroU16>,
    #[serde(flatten)]
    additional: serde_json::Map<String, Value>,
}

fn http_url(host: &str, port: u16) -> String {
    format!("http://{host}:{port}/")
}

fn config() -> Result<Config> {
    storage::load("config.json")
        .map_err(|e| format!("请检查 data/config.json，port 应为 1～65535 的整数。{e}"))
}

pub fn configured_port() -> Result<Option<NonZeroU16>> {
    Ok(config()?.port)
}

pub fn save_port(port: NonZeroU16) -> Result<()> {
    let mut settings = config()?;
    settings.port = Some(port);
    storage::save("config.json", &settings)
}

pub fn active_port() -> u16 {
    *LISTEN_PORT.get().expect("web server has started")
}

fn url(host: &str) -> String {
    http_url(host, active_port())
}

pub fn local_address() -> String {
    url("localhost")
}

pub fn address() -> String {
    let host = hostname::get()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let suffix = if cfg!(target_os = "macos") && !host.contains('.') {
        ".local"
    } else {
        ""
    };
    url(&format!("{host}{suffix}"))
}
pub(super) fn start() -> Result<()> {
    let requested = configured_port()?;
    let (port, servers) = bind_available(requested)
        .map_err(|e| format!("无法监听打印端口，请检查 data/config.json。{e}"))?;
    if requested.is_none() {
        save_port(port)?;
    }
    let port = port.get();
    LISTEN_PORT.set(port).map_err(|_| "打印服务已启动")?;
    let ipv6 = servers
        .iter()
        .any(|server| server.local_addr().is_ok_and(|addr| addr.is_ipv6()));
    for server in servers {
        tokio::spawn(async move {
            if let Err(e) = axum::serve(server, router()).await {
                eprintln!("HTTP {e}")
            }
        });
    }
    tokio::task::spawn_local(super::publication::publish(port, ipv6));
    Ok(())
}
fn router() -> Router {
    Router::new()
        .route(
            "/",
            get(async || Html(include_str!("../../../web/dist/index.html"))),
        )
        .route(
            "/app.js",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("../../../web/dist/app.js"),
                )
            }),
        )
        .route(
            "/style.css",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("../../../web/dist/style.css"),
                )
            }),
        )
        .route(
            "/printer.svg",
            get(async || {
                (
                    [(header::CONTENT_TYPE, "image/svg+xml")],
                    include_str!("../../../assets/label-printer.svg"),
                )
            }),
        )
        .route("/api/{method}", post(api))
        .route("/events", get(events))
        .route("/mcp", post(mcp::handle))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
}
fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get("origin") else {
        return true;
    };
    let Some(host) = headers.get("host").and_then(|v| v.to_str().ok()) else {
        return false;
    };
    origin == format!("http://{host}").as_str() || origin == format!("https://{host}").as_str()
}
async fn api(headers: HeaderMap, Path(method): Path<String>, Json(p): Json<Value>) -> Response {
    if !same_origin(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if matches!(method.as_str(), "preview" | "print") && p.get("format").is_some() {
        use crate::artwork::Error;
        let result = tokio::task::spawn_blocking(move || {
            let mut c = db::open().map_err(|e| Error::new("QUEUE_ERROR", e))?;
            artwork::dispatch(&mut c, &method, p)
        })
        .await;
        return match result
            .unwrap_or_else(|_| Err(Error::new("INTERNAL_ERROR", "操作未完成，请重试")))
        {
            Ok(v) => Json(v).into_response(),
            Err(e) => {
                let status = match e.code {
                    "QUEUE_ERROR" | "CATALOG_ERROR" | "RENDER_ERROR" | "INTERNAL_ERROR" => {
                        StatusCode::INTERNAL_SERVER_ERROR
                    }
                    _ => StatusCode::BAD_REQUEST,
                };
                (status, Json(e)).into_response()
            }
        };
    }
    let is_catalog = method == "catalog";
    match execute(method, p).await {
        Ok(mut v) => {
            if is_catalog {
                v["formats"] = json!(artwork::FORMATS);
            }
            Json(v).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error":e}))).into_response(),
    }
}
async fn execute(method: String, p: Value) -> Result<Value> {
    tokio::task::spawn_blocking(move || dispatch(&mut db::open()?, &method, p))
        .await
        .map_err(|_| "操作未完成，请重试")?
}
async fn events(headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if !same_origin(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    ws.on_upgrade(|mut socket| async move {
        let Ok(c) = db::open() else { return };
        let mut last = -1;
        let mut ticks = 0u64;
        loop {
            let Ok(ver) = c.query_row("pragma data_version", [], |r| r.get::<_, i64>(0)) else {
                return;
            };
            if ver != last {
                last = ver;
                let Ok(v) = execute("state".into(), Value::Null).await else {
                    return;
                };
                if socket
                    .send(Message::Text(v.to_string().into()))
                    .await
                    .is_err()
                {
                    return;
                }
            } else if ticks % 10 == 0 && socket.send(Message::Text("{}".into())).await.is_err() {
                return;
            }
            ticks += 1;
            sleep(Duration::from_millis(500)).await;
        }
    })
}
#[cfg(unix)]
pub async fn socket(client: tokio::net::UnixStream) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let (r, mut w) = client.into_split();
    let mut lines = BufReader::new(r).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            break;
        };
        let result = execute(
            v["method"].as_str().unwrap_or_default().into(),
            v["params"].clone(),
        )
        .await;
        let mut response = json!({"jsonrpc":"2.0","id":v["id"]});
        match result {
            Ok(v) => response["result"] = v,
            Err(e) => response["error"] = json!({"code":-32000,"message":e}),
        }
        if w.write_all(format!("{response}\n").as_bytes())
            .await
            .is_err()
        {
            break;
        }
    }
}
fn required<'a>(p: &'a Value, k: &str) -> Result<&'a str> {
    p[k].as_str().ok_or_else(|| format!("请填写 {k}"))
}
fn decode<T: serde::de::DeserializeOwned>(v: &Value) -> Result<T> {
    serde_json::from_value(v.clone()).map_err(|e| {
        eprintln!("输入格式 {e}");
        "请检查输入内容和格式".into()
    })
}
fn state(c: &Connection) -> Result<Value> {
    let mut jobs = db::jobs(c)?;
    for j in &mut jobs {
        j.request.raster = None;
        j.request.template = None;
        j.request.fields.clear()
    }
    let mut q=c.prepare("select d.key,d.name,d.usb,d.state,d.reason,e.machine from discovered d left join endpoints e on e.key=d.key order by d.name").map_err(err)?;
    let endpoints=q.query_map([],|r|Ok(json!({"key":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"usb":r.get::<_,bool>(2)?,"state":r.get::<_,String>(3)?,"reason":r.get::<_,String>(4)?,"machine":r.get::<_,Option<String>>(5)?}))).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
    let mut q = c
        .prepare("select usb,state,reason from scan_requests")
        .map_err(err)?;
    let scans=q.query_map([],|r|Ok(json!({"usb":r.get::<_,bool>(0)?,"state":r.get::<_,String>(1)?,"reason":r.get::<_,String>(2)?}))).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;
    Ok(json!({"machines":db::machines(c)?,"jobs":jobs,"endpoints":endpoints,"scans":scans}))
}
fn catalog() -> Result<Value> {
    let mut media = vec![];
    for stock in media_list()? {
        for model in [Model::P0, Model::P2] {
            if model.offers(&stock) {
                media.push(json!({"model":model,"media":stock,"turns":storage::saved_view(model,stock.id)?.unwrap_or_else(||model.reading_turns(stock.canvas_size())),"margins":safety::load(model,stock.id)?}))
            }
        }
    }
    Ok(json!({
        "address": address(),
        "media": media,
        "templates": storage::templates()?,
        // Vault validates this array before it accepts a discovered print center.
        "presets": [],
        "defaultFontSize": core::DEFAULT_FONT_SIZE,
        "minFontSize": core::MIN_FONT_SIZE,
        "limit": core::MAX_BATCH,
        "maxFields": core::MAX_FIELDS,
    }))
}
fn dispatch(c: &mut Connection, method: &str, p: Value) -> Result<Value> {
    let id = p["id"].as_str().unwrap_or_default();
    match method {
        "catalog" => catalog(),
        "state" => state(c),
        "jobs" => Ok(state(c)?["jobs"].take()),
        "devices" => Ok(json!(db::machines(c)?)),
        "edit" => {
            let mut f: core::Field = decode(&p["field"])?;
            let size: (u32, u32) = decode(&p["size"])?;
            let turns: u8 = decode(&p["turns"])?;
            if turns > 3
                || size.0 > crate::stock::MAX_MEDIA_LENGTH_DOTS
                || size.1 > core::MAX_MEDIA_WIDTH_DOTS
            {
                return Err("纸张尺寸无效".into());
            }
            match p["action"].as_str() {
                Some("insert") => crate::editor::insert_in_view(
                    &mut f,
                    size,
                    turns,
                    decode(&p["offset"])?,
                    0,
                    decode(&p["insets"])?,
                ),
                Some("align") => {
                    let edge: i64 = decode(&p["edge"])?;
                    if !(0..=2).contains(&edge) {
                        return Err("对齐方式无效".into());
                    }
                    crate::editor::align(&mut f, size, turns, 0, p["horizontal"] == true, edge)
                }
                Some("resize") => {
                    f = crate::editor::transform(
                        &f,
                        crate::editor::Gesture::Resize,
                        decode(&p["dx"])?,
                        decode(&p["dy"])?,
                    )
                }
                _ => return Err("请选择编辑操作".into()),
            }
            Ok(json!(f))
        }
        "preview" => print::preview(&p),
        "print" => print::submit(c, p),
        "job" => state(c)?["jobs"]
            .as_array()
            .and_then(|list| list.iter().find(|j| j["id"] == id))
            .cloned()
            .ok_or("找不到任务".into()),
        "page" => {
            let url:String=c.query_row("select preview from pages where job=?1 and n=?2 % (select count(*) from pages where job=?1)",params![id,p["index"].as_u64()],|r|r.get(0)).map_err(|_|"暂无点阵预览")?;
            Ok(json!(url))
        }
        "stop" => {
            manual::stop(id)?;
            Ok(Value::Null)
        }
        "resume" => {
            db::resume_page(c, id, required(&p, "action")?, Some(decode(&p["page"])?))?;
            Ok(Value::Null)
        }
        "stock" => {
            let tx = c.transaction().map_err(err)?;
            let material: String = tx
                .query_row("select material from machines where id=?", [id], |r| {
                    r.get(0)
                })
                .map_err(|_| "找不到设备")?;
            super::set_stock(&tx, id, decode(&p["media"])?, &material)?;
            tx.commit().map_err(err)?;
            Ok(Value::Null)
        }
        "rename" => {
            let alias = required(&p, "alias")?.trim();
            if alias.is_empty() {
                return Err("请填写设备名称".into());
            }
            if c.execute("update machines set alias=? where id=?", params![alias, id])
                .map_err(err)?
                == 0
            {
                return Err("设备已变化，请刷新列表".into());
            }
            Ok(Value::Null)
        }
        "connect" | "disconnect" => {
            db::connection(c, id, method == "connect")?;
            Ok(Value::Null)
        }
        "scan" => {
            c.execute("insert into scan_requests(usb,state) values(0,'requested'),(1,'requested') on conflict(usb) do update set state='requested',reason='' where state not in ('requested','scanning')",[]).map_err(err)?;
            Ok(Value::Null)
        }
        "identity" => {
            let other = required(&p, "other")?;
            if p["same"] == true {
                db::resolve(c, id, Some(other))?
            } else {
                db::separate(c, id, other)?
            }
            Ok(Value::Null)
        }
        "view" => {
            let model = decode(&p["model"])?;
            let stock = decode(&p["media"])?;
            let turns: u8 = decode(&p["turns"])?;
            if turns > 3 {
                return Err("旋转角度无效".into());
            }
            let margins: safety::Margins = decode(&p["margins"])?;
            if margins.0.iter().any(|v| !v.is_finite() || *v < 0.) {
                return Err("安全边界应为非负毫米数".into());
            }
            storage::save_view(model, stock, turns)?;
            storage::save(&safety::file(model, stock), &margins)?;
            Ok(Value::Null)
        }
        "save" | "delete" => {
            static LIBRARY: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _guard = LIBRARY.lock().map_err(|_| "模板库不可用")?;
            let mut list = storage::templates()?;
            if method == "delete" {
                list.retain(|t| t.id.to_string() != id)
            } else {
                let mut t: Template = decode(&p["template"])?;
                core::validate_template(&t)?;
                if t.name.trim().is_empty() {
                    return Err("请填写模板名称".into());
                }
                if t.id.is_nil() {
                    t.id = Uuid::new_v4()
                }
                list.retain(|v| v.id != t.id);
                t.name = storage::available_name(&t.name, &list);
                list.push(t);
            }
            storage::save_templates(&list)?;
            Ok(json!(list))
        }
        "export" => {
            let f = tempfile::tempdir().map_err(err)?;
            let path = f.path().join("template.json");
            storage::export_template(&path, &decode(&p["template"])?)?;
            serde_json::from_slice(&std::fs::read(path).map_err(err)?).map_err(err)
        }
        "import" => import(&p),
        "map" => {
            let table: crate::table::Table = decode(&p["table"])?;
            let table = crate::table::Table::from_records(table.headers, table.rows)?;
            let fields: Vec<String> = decode(&p["fields"])?;
            let columns: Vec<Option<usize>> = decode(&p["columns"])?;
            Ok(json!(table.mapped_rows(
                &fields,
                &columns,
                &decode(&p["fixed"])?
            )?))
        }
        "remember" => {
            let points: Vec<usize> = decode(&p["points"])?;
            crate::breaks::remember(required(&p, "value")?, &points)?;
            Ok(Value::Null)
        }
        _ => Err("不支持的操作".into()),
    }
}
fn import(p: &Value) -> Result<Value> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let bytes = STANDARD
        .decode(required(p, "data")?)
        .map_err(|_| "文件编码无效")?;
    let ext = required(p, "ext")?;
    if !matches!(
        ext,
        "csv" | "xlsx" | "xls" | "xlsb" | "ods" | "json" | "png" | "jpeg" | "jpg" | "bmp"
    ) {
        return Err("请选择支持的文件类型".into());
    }
    let dir = tempfile::tempdir().map_err(err)?;
    let path = dir.path().join(format!("upload.{ext}"));
    std::fs::write(&path, &bytes).map_err(err)?;
    match ext {
        "json" => Ok(json!(storage::import_template(&path)?)),
        "png" | "jpg" | "jpeg" | "bmp" => {
            Ok(json!(crate::picture::import(&path, decode(&p["size"])?)?))
        }
        _ => {
            let mut sheets = vec![];
            let table = if ext == "csv" {
                crate::table::Table::from_csv(
                    std::str::from_utf8(&bytes).map_err(|_| "CSV 请使用 UTF-8 编码")?,
                )?
            } else {
                let mut book = crate::workbook::open_workbook(&path)?;
                sheets = book.sheet_names().to_vec();
                book.table(p["sheet"].as_str().unwrap_or(&sheets[0]))?
            };
            let fields: Vec<String> = decode(&p["fields"])?;
            Ok(json!({"sheets":sheets,"columns":table.match_columns(&fields),"table":table}))
        }
    }
}
fn bind_available(
    requested: Option<NonZeroU16>,
) -> std::io::Result<(NonZeroU16, Vec<TcpListener>)> {
    use std::io::ErrorKind::AddrInUse;
    const FIRST: u32 = 10_000;
    const COUNT: u32 = u16::MAX as u32 + 1 - FIRST;
    let start = Uuid::new_v4().as_u128() as u32 % COUNT;
    let candidates =
        (0..COUNT).map(|i| NonZeroU16::new((FIRST + (start + i) % COUNT) as u16).unwrap());
    for port in requested.into_iter().chain(candidates) {
        match listeners(port.get()) {
            Err(e) if e.kind() == AddrInUse => continue,
            result => return result.map(|servers| (port, servers)),
        }
    }
    Err(AddrInUse.into())
}

// On macOS a dual-stack socket can bind successfully even while another
// process owns IPv4. Reserve both families before starting either server.
fn listeners(port: u16) -> std::io::Result<Vec<TcpListener>> {
    use socket2::{Domain, Socket, Type};
    use std::net::SocketAddr;
    // Darwin allows wildcard listeners with SO_REUSEADDR to overlap loopback.
    #[cfg(target_os = "macos")]
    drop(std::net::TcpListener::bind(("127.0.0.1", port))?);
    let v4 = std::net::TcpListener::bind(SocketAddr::from(([0u8; 4], port)))?;
    v4.set_nonblocking(true)?;
    let mut servers = vec![TcpListener::from_std(v4)?];
    if let Ok(v6) = Socket::new(Domain::IPV6, Type::STREAM, None) {
        #[cfg(target_os = "macos")]
        drop(std::net::TcpListener::bind(SocketAddr::from((
            std::net::Ipv6Addr::LOCALHOST,
            port,
        )))?);
        v6.set_only_v6(true)?;
        v6.set_reuse_address(true)?;
        v6.set_nonblocking(true)?;
        let addr = SocketAddr::from(([0u16; 8], port));
        match v6.bind(&addr.into()) {
            Ok(()) => {
                v6.listen(128)?;
                servers.push(TcpListener::from_std(v6.into())?);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AddrNotAvailable => (),
            Err(e) => return Err(e),
        }
    }
    Ok(servers)
}

#[cfg(test)]
#[tokio::test]
async fn first_start_reserves_a_high_port_before_saving_it() {
    let (port, servers) = bind_available(None).unwrap();
    assert!(port.get() >= 10000);
    let config = Config {
        port: Some(port),
        ..Config::default()
    };
    let saved: Config = serde_json::from_slice(&serde_json::to_vec(&config).unwrap()).unwrap();
    assert_ne!(bind_available(saved.port).unwrap().0, port);
    drop(servers);
    assert_eq!(bind_available(saved.port).unwrap().0, port);
}

#[cfg(test)]
#[tokio::test]
async fn occupied_port_falls_back_and_is_retried_after_release() {
    for addr in ["0.0.0.0:0", "[::]:0", "127.0.0.1:0", "[::1]:0"] {
        let busy = std::net::TcpListener::bind(addr).unwrap();
        let wanted = NonZeroU16::new(busy.local_addr().unwrap().port()).unwrap();
        let (port, servers) = bind_available(Some(wanted)).unwrap();
        assert_ne!(wanted, port);
        assert!(port.get() >= 10000);
        assert!(servers
            .iter()
            .all(|s| s.local_addr().unwrap().port() == port.get()));
        drop(busy);
        assert_eq!(bind_available(Some(wanted)).unwrap().0, wanted);
    }
}

#[cfg(test)]
#[test]
fn http_addresses_follow_the_configured_port() {
    let c: Config = serde_json::from_str(r#"{"port":17843}"#).unwrap();
    assert_eq!(
        http_url("localhost", c.port.unwrap().get()),
        "http://localhost:17843/"
    );
    for invalid in ["0", "65536", "-1", "1.5", r#""12345""#] {
        assert!(serde_json::from_str::<Config>(&format!(r#"{{"port":{invalid}}}"#)).is_err());
    }
}

#[cfg(test)]
#[test]
#[ignore = "interactive browser fixture, isolated binary only"]
fn browser_fixture() {
    let path = crate::storage::path("print-center.sqlite3").unwrap();
    assert!(!path.exists(), "use a fresh copy of the test binary");
    let mut c = db::open().unwrap();
    db::init(&c).unwrap();
    for model in [Model::P2, Model::P0] {
        let name = format!("Demo {}", model.name());
        let id = db::register(
            &mut c,
            &format!("ble:{name}"),
            false,
            model,
            &name,
            Some(&name),
        )
        .unwrap();
        super::set_stock(&c, &id, crate::core::Media::for_model(model).id, "测试纸").unwrap();
        c.execute(
            "insert into discovered(key,usb,name,state) values(?,0,?,'online')",
            params![format!("ble:{name}"), name],
        )
        .unwrap();
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let l = TcpListener::bind("127.0.0.1:18943").await.unwrap();
            LISTEN_PORT.set(l.local_addr().unwrap().port()).unwrap();
            axum::serve(l, router()).await.unwrap();
        });
}

#[cfg(test)]
#[test]
fn changing_paper_preserves_name_and_material() {
    let mut c = Connection::open_in_memory().unwrap();
    db::init(&c).unwrap();
    let id = db::register(&mut c, "ble:qa", false, Model::P2, "P2", Some("qa")).unwrap();
    let paper = core::Media::for_model(Model::P2);
    super::set_stock(&c, &id, paper.id, "亚银").unwrap();
    dispatch(&mut c, "rename", json!({"id":id,"alias":"工作台"})).unwrap();
    let other = media_list()
        .unwrap()
        .into_iter()
        .find(|s| Model::P2.offers(s) && s.id != paper.id)
        .unwrap();
    dispatch(&mut c, "stock", json!({"id":id,"media":other.id})).unwrap();
    assert!(dispatch(
        &mut c,
        "stock",
        json!({"id":id,"media":core::Media::for_model(Model::P0).id})
    )
    .is_err());
    let m = &db::machines(&c).unwrap()[0];
    assert_eq!(m.media, Some(other.id.to_string()));
    assert_eq!((&*m.alias, &*m.material), ("工作台", "亚银"));
}
