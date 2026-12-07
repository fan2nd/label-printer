use super::*;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
pub type Result<T> = std::result::Result<T, String>;
pub fn open() -> Result<Connection> {
    let path = crate::storage::path("print-center.sqlite3")?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        // Closing an independently opened descriptor can release SQLite's POSIX locks.
        match std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(err(e)),
        }
        if std::fs::metadata(&path).map_err(err)?.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).map_err(err)?;
        }
    }
    let c = Connection::open(path).map_err(err)?;
    c.busy_timeout(std::time::Duration::from_secs(8))
        .map_err(err)?;
    Ok(c)
}
pub fn init(c: &Connection) -> Result<()> {
    c.execute_batch("pragma journal_mode=WAL;
    create table if not exists machines(id text primary key, model text not null, alias text not null, media text, material text not null default '', identified integer not null default 0);
    create table if not exists scan_requests(usb integer primary key,state text not null,reason text not null default '');
    create table if not exists discovered(key text primary key,usb integer not null,name text not null,state text not null,reason text not null default '');
    create table if not exists separate(a text,b text,primary key(a,b));
    create table if not exists endpoints(key text primary key, machine text not null, usb integer not null, online integer not null, identity text);
    create table if not exists jobs(id text primary key, request text not null, original text not null, source text not null default 'CLI', phase text not null default 'queued', reason text not null default '', machine text, done integer not null default 0,total integer not null default 0,planned_media text,planned_material text,version integer not null default 0);
    create table if not exists pages(job text,n integer,pixels blob, preview text,primary key(job,n));
    create table if not exists attempts(id integer primary key,job text not null,page integer not null,endpoint text not null,link text not null,token integer not null,status text not null,received integer);
    create index if not exists page_attempts on attempts(job,page,id);
    create table if not exists config(key text primary key,value text not null);
    create table if not exists web_submissions(id text primary key,digest text not null);
    -- Retire the previous event publisher without deleting its history or outbox.
    drop trigger if exists created;
    drop trigger if exists updated;
    drop trigger if exists event_receipt;
    drop trigger if exists attempt_started;
    drop trigger if exists attempt_changed;
").map_err(err)?;
    for (table, key, ty) in [
        ("machines", "paused", "integer not null default 0"),
        ("machines", "preference", "text not null default 'auto'"),
        ("jobs", "planned_media", "text"),
        ("jobs", "planned_material", "text"),
        ("jobs", "source", "text not null default 'CLI'"),
    ] {
        if !c
            .query_row(
                "select exists(select 1 from pragma_table_info(?) where name=?)",
                [table, key],
                |r| r.get::<_, bool>(0),
            )
            .map_err(err)?
        {
            c.execute_batch(&format!("alter table {table} add column {key} {ty}"))
                .map_err(err)?;
        }
    }
    remove_retired_printer(c)
}

fn remove_retired_printer(c: &Connection) -> Result<()> {
    if c.query_row(
        "select exists(select 1 from config where key='migration:remove-n1')",
        [],
        |r| r.get::<_, bool>(0),
    )
    .map_err(err)?
    {
        return Ok(());
    }
    let tx = c.unchecked_transaction().map_err(err)?;
    tx.execute_batch("create temp table retired_jobs(id text primary key);
      insert into retired_jobs select id from jobs where machine in (select id from machines where model='N1')
          or id in (select job from attempts where endpoint in (select key from endpoints join machines on machines.id=endpoints.machine where model='N1'));
    ").map_err(err)?;
    for document in ["request", "original"] {
        tx.execute(&format!("insert or ignore into retired_jobs select id from jobs
            where json_extract({document},'$.model')='N1' or json_extract({document},'$.device') in (select id from machines where model='N1')
            or planned_media=?1 or json_extract({document},'$.media')=?1 or json_extract({document},'$.template.media.id')=?1
            or json_extract({document},'$.template.media.name') glob 'N1 · *'"),
            [crate::retired::STOCK]).map_err(err)?;
    }
    for table in ["pages", "attempts"] {
        tx.execute(
            &format!("delete from {table} where job in retired_jobs"),
            [],
        )
        .map_err(err)?;
    }
    tx.execute_batch("delete from jobs where id in retired_jobs;
        drop table retired_jobs;
        delete from discovered where key in (select key from endpoints join machines on machines.id=endpoints.machine where model='N1') or name='N1' or name glob 'N1[-_ ]*';
        delete from separate where a in (select id from machines where model='N1') or b in (select id from machines where model='N1');
        delete from endpoints where machine in (select id from machines where model='N1');
        delete from config where key in (select 'rfid:'||id from machines where model='N1');
        delete from machines where model='N1';
        insert or ignore into config values('migration:remove-n1','1');").map_err(err)?;
    tx.commit().map_err(err)
}

#[cfg(test)]
#[test]
fn upgrade_deletes_only_retired_jobs_and_receipts() {
    let c = Connection::open_in_memory().unwrap();
    init(&c).unwrap();
    c.execute_batch(r#"delete from config where key='migration:remove-n1';
        insert into machines(id,model,alias) values ('old','N1','A'),('keep','P0','B');
        insert into endpoints values('ble:a','old',0,0,null),('hid:b','keep',1,1,null);
        insert into jobs(id,machine,phase,request,original) values('old-job','old','finished','{}','{}'),('queued',null,'queued','{"model":"N1"}','{}'),('keep-job','keep','finished','{}','{}');
        insert into pages(job,n) values('old-job',0),('keep-job',0);
        insert into attempts(job,page,endpoint,link,token,status) values('old-job',0,'ble:a','BLE',1,'ok'),('keep-job',0,'hid:b','USB',2,'ok');"#).unwrap();
    for _ in 0..2 {
        init(&c).unwrap();
    }
    for (table, key, kept) in [
        ("machines", "id", "keep"),
        ("jobs", "id", "keep-job"),
        ("endpoints", "key", "hid:b"),
        ("pages", "job", "keep-job"),
        ("attempts", "job", "keep-job"),
    ] {
        let sql = format!("select count(*),sum({key}=?1) from {table}");
        let (all, matching): (i64, i64) = c
            .query_row(&sql, [kept], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert!(all > 0 && all == matching, "{table}");
    }
}
// Existing queue snapshots can contain fields from the retired automatic layout.
fn stored_request(json: &str) -> Result<Request> {
    let mut value: serde_json::Value = serde_json::from_str(json).map_err(err)?;
    if let Some(fields) = value.as_object_mut() {
        for key in ["qr", "barcode", "image", "allow_split", "port", "density"] {
            fields.remove(key);
        }
    }
    serde_json::from_value(value).map_err(err)
}
pub fn submit(c: &mut Connection, r: &Request) -> Result<String> {
    submit_from(c, r, "CLI")
}
pub(super) fn validate_request(r: &Request) -> Result<()> {
    if r.media
        .is_some_and(|id| id.to_string() == crate::retired::STOCK)
        || r.template
            .as_ref()
            .is_some_and(|t| crate::retired::removed_stock(&t.media.id.to_string(), &t.media.name))
    {
        return Err("任务所用机型已移除。".into());
    }
    r.print_area().validate()?;
    for (value, points) in &r.breaks {
        crate::breaks::validate(value, points)?;
    }
    if r.device.is_none()
        && r.model.is_none()
        && (r.media.is_none() || r.material.trim().is_empty())
    {
        return Err("请选择目标设备或纸型及纸材。".into());
    }
    if r.copies == 0 {
        return Err("请检查份数。".into());
    }
    Ok(())
}

pub fn submit_from(c: &mut Connection, r: &Request, source: &str) -> Result<String> {
    validate_request(r)?;
    let value = serde_json::to_string(r).map_err(err)?;
    let tx = c
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let phase = insert_request(&tx, r, source, &value)?;
    tx.commit().map_err(err)?;
    Ok(phase)
}
pub(super) fn insert_request(
    tx: &Connection,
    r: &Request,
    source: &str,
    value: &str,
) -> Result<String> {
    let id = r.job_id.to_string();
    if let Some((old, state)) = tx
        .query_row("select original,phase from jobs where id=?", [&id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .optional()
        .map_err(err)?
    {
        if value != old && stored_request(&old).ok().as_ref() != Some(r) {
            return Err("任务 UUID 已用于其他内容。".into());
        }
        return Ok(state);
    }
    if source != "手动打印" && r.template.is_none() && r.raster.is_none() {
        return Err(MISSING_ARTWORK.into());
    }
    tx.execute(
        "insert into jobs(id,request,original,source) values(?1,?2,?2,?3)",
        params![id, value, source],
    )
    .map_err(err)?;
    Ok("queued".into())
}
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Machine {
    pub id: String,
    pub model: Model,
    pub alias: String,
    pub media: Option<String>,
    pub material: String,
    pub online: bool,
    pub usb: bool,
    pub ble: bool,
    pub ambiguous: bool,
    pub paused: bool,
    pub preference: String,
}
impl Machine {
    pub fn matches_stock(&self, request: &Request) -> bool {
        request
            .media
            .is_none_or(|id| self.media.as_deref() == Some(&id.to_string()))
            && (request.material.is_empty() || self.material == request.material)
            && (self.media.is_some() || request.raster.is_some())
    }
}

pub fn online_targets<'a>(
    machines: &'a [Machine],
    request: &Request,
    bound: Option<&str>,
) -> Vec<&'a Machine> {
    machines
        .iter()
        .filter(|m| {
            m.online
                && !m.ambiguous
                && bound.is_none_or(|id| id == m.id)
                && request.model.is_none_or(|model| model == m.model)
                && request.device.is_none_or(|id| id.to_string() == m.id)
                && match request.transport {
                    Some(Transport::Usb) => m.usb,
                    Some(Transport::Ble) => m.ble,
                    None => true,
                }
        })
        .collect()
}

pub fn machines(c: &Connection) -> Result<Vec<Machine>> {
    let mut s=c.prepare("select m.id,model,alias,media,material,max(e.online),max(e.online*e.usb),
    exists(select 1 from endpoints a join endpoints b on a.usb<>b.usb join machines mb on mb.id=b.machine where a.machine=m.id and mb.model=m.model and mb.id<>m.id and a.online and b.online and not exists(select 1 from separate where separate.a=min(m.id,mb.id) and separate.b=max(m.id,mb.id)) and (a.identity is null or b.identity is null or a.identity=b.identity)) ,max(e.online*(1-e.usb)),m.paused,m.preference from machines m join endpoints e on e.machine=m.id where m.model in ('P0','P2') group by m.id order by alias,m.id").map_err(err)?;
    let rows = s
        .query_map([], |r| {
            Ok(Machine {
                id: r.get(0)?,
                ble: r.get(8)?,
                model: if r.get::<_, String>(1)? == "P0" {
                    Model::P0
                } else {
                    Model::P2
                },
                alias: r.get(2)?,
                media: r.get(3)?,
                material: r.get(4)?,
                online: r.get(5)?,
                usb: r.get(6)?,
                ambiguous: r.get(7)?,
                paused: r.get(9)?,
                preference: r.get(10)?,
            })
        })
        .map_err(err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(err)
}
pub fn register(
    c: &mut Connection,
    key: &str,
    usb: bool,
    model: Model,
    name: &str,
    identity: Option<&str>,
) -> Result<String> {
    let tx = c
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let existing = tx
        .query_row("select machine from endpoints where key=?1 and (identity is null or ?2 is null or identity=?2)", params![key,identity], |r| {
            r.get::<_, String>(0)
        })
        .optional()
        .map_err(err)?;
    let matched=tx.query_row("select distinct machine from endpoints join machines on id=machine where identity=?1 and model=?2 and not exists(select 1 from endpoints same where same.machine=machines.id and same.usb=?3 and same.online) group by identity,model having count(distinct machine)=1",params![identity,model.name(),usb],|r|r.get::<_,String>(0)).optional().map_err(err)?;
    let id = existing
        .or(matched)
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    tx.execute(
        "insert or ignore into machines(id,model,alias) values(?,?,?)",
        params![id, model.name(), name],
    )
    .map_err(err)?;
    if tx.query_row("select paused or exists(select 1 from discovered where key=?2 and state='paused') from machines where id=?1",params![id,key],|r|r.get::<_,bool>(0)).map_err(err)?{
        return Err("已手动断开".into());
    }
    tx.execute("insert into endpoints values(?,?,?,1,?) on conflict(key) do update set machine=excluded.machine, online=1, identity=excluded.identity",params![key,id,usb,identity]).map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(id)
}
pub fn resolve(c: &mut Connection, id: &str, other: Option<&str>) -> Result<()> {
    let tx = c
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    if let Some(other) = other {
        if id == other {
            return Err("请选择另一台设备。".into());
        }
        let same: bool = tx
            .query_row(
                "select a.model=b.model from machines a,machines b where a.id=? and b.id=?",
                params![id, other],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !same {
            return Err("请选择同型号的另一接口。".into());
        }
        let active: bool = tx
            .query_row(
                "select exists(select 1 from jobs where machine in (?,?) and phase='sending')",
                params![id, other],
                |r| r.get(0),
            )
            .map_err(err)?;
        if active {
            return Err("请在当前张发送完后合并。".into());
        }
        tx.execute(
            "update endpoints set machine=? where machine=?",
            params![id, other],
        )
        .map_err(err)?;
        tx.execute(
            "update jobs set machine=? where machine=?",
            params![id, other],
        )
        .map_err(err)?;
        tx.execute("update jobs set request=json_set(request,'$.device',?1) where json_extract(request,'$.device')=?2",params![id,other]).map_err(err)?;
        tx.execute("delete from machines where id=?", [other])
            .map_err(err)?;
    }
    if other.is_none() {
        return Err("请选择要区分的两个接口。".into());
    }
    tx.commit().map_err(err)
}
pub fn separate(c: &Connection, a: &str, b: &str) -> Result<()> {
    if a == b || b.is_empty() {
        return Err("请选择另一台设备。".into());
    }
    c.execute("insert or ignore into separate select min(?1,?2),max(?1,?2) where exists(select 1 from machines where id=?1) and exists(select 1 from machines where id=?2)",[a,b]).map_err(err)?;
    Ok(())
}
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Attempt {
    pub page: usize,
    pub link: String,
    pub status: String,
    pub token: u16,
    pub received: Option<u16>,
}
fn attempts(c: &Connection, id: &str) -> Result<Vec<Attempt>> {
    let mut q = c
        .prepare("select page,link,status,token,received from attempts where job=? order by id")
        .map_err(err)?;
    let rows = q
        .query_map([id], |r| {
            Ok(Attempt {
                page: r.get(0)?,
                link: r.get(1)?,
                status: r.get(2)?,
                token: r.get(3)?,
                received: r.get(4)?,
            })
        })
        .map_err(err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(err)
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub attempts: Vec<Attempt>,
    pub source: String,
    pub id: String,
    pub phase: String,
    pub reason: String,
    pub done: usize,
    pub total: usize,
    pub request: Request,
    pub machine: Option<String>,
}
pub fn jobs(c: &Connection) -> Result<Vec<Job>> {
    list_jobs(c, false)
}
pub fn list_jobs(c: &Connection, runnable: bool) -> Result<Vec<Job>> {
    let mut s = c
        .prepare("select id,phase,reason,done,total,request,machine,source from jobs where ?1=0 or phase in ('queued','ready') order by rowid")
        .map_err(err)?;
    let mut result = Vec::new();
    let mut rows = s.query([runnable]).map_err(err)?;
    while let Some(r) = rows.next().map_err(err)? {
        let id: String = r.get(0).map_err(err)?;
        result.push(Job {
            attempts: if runnable { vec![] } else { attempts(c, &id)? },
            id: r.get(0).map_err(err)?,
            phase: r.get(1).map_err(err)?,
            reason: r.get(2).map_err(err)?,
            done: r.get(3).map_err(err)?,
            total: r.get(4).map_err(err)?,
            request: stored_request(&r.get::<_, String>(5).map_err(err)?)?,
            machine: r.get(6).map_err(err)?,
            source: r.get(7).map_err(err)?,
        })
    }
    Ok(result)
}
pub fn resume(c: &mut Connection, id: &str, action: &str) -> Result<()> {
    resume_page(c, id, action, None)
}
pub fn resume_page(
    c: &mut Connection,
    id: &str,
    action: &str,
    expected_page: Option<usize>,
) -> Result<()> {
    let tx = c
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let (phase, raw, done, machine): (String, String, usize, Option<String>) = tx
        .query_row(
            "select phase,request,done,machine from jobs where id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .map_err(err)?;
    if let Some(expected) = expected_page {
        let page = done + 1;
        if page != expected {
            return Err("当前张已改变，请刷新。".into());
        }
    }
    if phase == "uncertain" && matches!(action, "printed" | "reprint") {
        tx.execute("update attempts set status=? where id=(select max(id) from attempts where job=? and page=(select done+1 from jobs where id=?2))",params![if action=="printed"{"人工已核对"}else{"已安排补打"},id]).map_err(err)?;
        tx.execute("update jobs set done=done+?1,phase=case when done+?1=total then 'finished' else 'ready' end,reason='' where id=?2",params![usize::from(action=="printed"),id]).map_err(err)?;
    } else if phase == "held" {
        let mut r = stored_request(&raw)?;
        let frozen = tx
            .query_row(
                "select exists(select 1 from pages where job=?)",
                [id],
                |r| r.get::<_, bool>(0),
            )
            .map_err(err)?;
        if !frozen && r.template.is_none() && r.raster.is_none() {
            return Err(MISSING_ARTWORK.into());
        }
        if let Some(value) = action.strip_prefix("device=") {
            let selected = Uuid::parse_str(value).map_err(|_| "设备 UUID 无效")?;
            let machines = machines(&tx)?;
            if !online_targets(&machines, &r, machine.as_deref())
                .into_iter()
                .any(|m| m.id == selected.to_string() && m.matches_stock(&r))
            {
                return Err("设备或装纸已变化，请重新选择".into());
            }
            r.device = Some(selected);
        } else if action != "retry" {
            return Err("恢复操作无效".into());
        }
        tx.execute(
            "update jobs set request=?,phase=?,reason='' where id=?",
            params![
                serde_json::to_string(&r).map_err(err)?,
                if frozen { "ready" } else { "queued" },
                id
            ],
        )
        .map_err(err)?;
    } else {
        return Err("任务状态已改变，请刷新。".into());
    }
    tx.commit().map_err(err)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        init(&c).unwrap();
        c
    }
    #[test]
    fn manual_pause_covers_both_links_and_late_connect_until_resume_or_restart() {
        let mut c = db();
        let id = register(&mut c, "ble:a", false, Model::P2, "P2", Some("a")).unwrap();
        assert_eq!(
            register(&mut c, "hid:a", true, Model::P2, "P2", Some("a")).unwrap(),
            id
        );
        c.execute("update machines set preference='ble' where id=?", [&id])
            .unwrap();
        assert_eq!(
            preferred_endpoint(&c, &id, None).unwrap().as_deref(),
            Some("ble:a")
        );
        assert_eq!(
            preferred_endpoint(&c, &id, Some(Transport::Usb))
                .unwrap()
                .as_deref(),
            Some("hid:a")
        );
        connection(&c, &id, false).unwrap();
        assert!(preferred_endpoint(&c, &id, None).unwrap().is_none());
        assert!(register(&mut c, "ble:a", false, Model::P2, "P2", Some("a")).is_err());
        connection(&c, &id, true).unwrap();
        assert_eq!(
            register(&mut c, "ble:a", false, Model::P2, "P2", Some("a")).unwrap(),
            id
        );
        connection(&c, &id, false).unwrap();
        recover(&c).unwrap();
        let m = &machines(&c).unwrap()[0];
        assert!(!m.paused && !m.online);
        assert_eq!(m.preference, "ble");
    }
    #[test]
    fn upgrade_stops_publishing_but_retains_old_events() {
        let c = db();
        c.execute_batch("create table events(payload text);
            insert into events values('previous');
            create trigger created after insert on jobs begin insert into events values(new.id); end;").unwrap();
        init(&c).unwrap();
        c.execute(
            "insert into jobs(id,request,original) values('new','{}','{}')",
            [],
        )
        .unwrap();
        assert_eq!(
            c.query_row("select group_concat(payload) from events", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "previous"
        );
    }
    #[test]
    fn retired_content_jobs_are_held_offline_and_frozen_pages_survive_restart() {
        let mut c = db();
        for (id, frozen) in [(Uuid::new_v4(), false), (Uuid::new_v4(), true)] {
            let id = id.to_string();
            let old = serde_json::json!({"job_id":id,"model":"P2","qr":"OLD","allow_split":true});
            c.execute(
                "insert into jobs(id,request,original,phase,total) values(?1,?2,?2,'queued',?3)",
                params![id, old.to_string(), usize::from(frozen)],
            )
            .unwrap();
            if frozen {
                c.execute(
                    "insert into pages(job,n,pixels,preview) values(?,0,X'1234','preview')",
                    [&id],
                )
                .unwrap();
            }
            recover(&c).unwrap();
            let job = jobs(&c).unwrap().into_iter().find(|j| j.id == id).unwrap();
            if frozen {
                assert_eq!(job.phase, "ready");
                assert_eq!(
                    c.query_row("select pixels from pages where job=?", [id], |r| r
                        .get::<_, Vec<u8>>(0))
                        .unwrap(),
                    [0x12, 0x34]
                );
            } else {
                assert_eq!(
                    (job.phase.as_str(), job.reason.as_str()),
                    ("held", MISSING_ARTWORK)
                );
                assert_eq!(resume(&mut c, &id, "retry").unwrap_err(), MISSING_ARTWORK);
            }
        }
    }
    #[test]
    fn p0_uses_one_machine_and_waits_for_the_requested_endpoint() {
        let mut c = db();
        let id = register(&mut c, "hid:p0", true, Model::P0, "P0-A", Some("A")).unwrap();
        assert_eq!(
            id,
            register(&mut c, "ble:p0", false, Model::P0, "P0-A", Some("A")).unwrap()
        );
        let m = machines(&c).unwrap().pop().unwrap();
        assert!(m.model == Model::P0 && m.usb && m.ble && !m.ambiguous);
        assert_eq!(
            preferred_endpoint(&c, &id, None).unwrap().as_deref(),
            Some("hid:p0")
        );
        assert_eq!(
            preferred_endpoint(&c, &id, Some(Transport::Ble))
                .unwrap()
                .as_deref(),
            Some("ble:p0")
        );
        c.execute("update endpoints set online=0 where key='ble:p0'", [])
            .unwrap();
        assert!(preferred_endpoint(&c, &id, Some(Transport::Ble))
            .unwrap()
            .is_none());
    }

    #[test]
    fn stale_receipt_survives_manual_resolution_and_final_status() {
        let mut c = db();
        let request:Request=serde_json::from_value(serde_json::json!({"job_id":Uuid::new_v4(),"device":Uuid::new_v4(),"transport":"ble","title":"ble","raster":[0]})).unwrap();
        submit(&mut c, &request).unwrap();
        let id = request.job_id.to_string();
        c.execute(
            "update jobs set total=1,phase='uncertain' where id=?",
            [&id],
        )
        .unwrap();
        c.execute("insert into attempts(job,page,endpoint,link,token,status,received) values(?,1,'ble:a','BLE',2,'已发送 · 待核对',1)",[&id]).unwrap();
        assert!(resume_page(&mut c, &id, "printed", Some(2)).is_err());
        resume_page(&mut c, &id, "printed", Some(1)).unwrap();
        let j = jobs(&c).unwrap().remove(0);
        assert_eq!(j.phase, "finished");
        let a = &j.attempts[0];
        assert_eq!(a.status, "人工已核对");
        assert_eq!((a.token, a.received, a.link.as_str()), (2, Some(1), "BLE"));
    }
    #[test]
    fn same_printer_uses_one_queue_and_prefers_usb() {
        let mut c = db();
        let a = register(&mut c, "ble:p2a", false, Model::P2, "P2-A", Some("A")).unwrap();
        let b = register(&mut c, "ble:p2b", false, Model::P2, "P2-B", Some("B")).unwrap();
        assert_ne!(a, b);
        assert_eq!(
            register(&mut c, "hid:01", true, Model::P2, "P2-A", Some("A")).unwrap(),
            a
        );
        assert_eq!(machines(&c).unwrap().len(), 2);
        assert_eq!(
            preferred_endpoint(&c, &a, None).unwrap().as_deref(),
            Some("hid:01")
        );
        c.execute("update endpoints set online=0 where key='hid:01'", [])
            .unwrap();
        assert_eq!(
            preferred_endpoint(&c, &a, None).unwrap().as_deref(),
            Some("ble:p2a")
        );
    }
    #[test]
    fn ambiguous_pair_can_be_separated_without_hiding_a_third_printer() {
        let mut c = db();
        let a = register(&mut c, "ble:a", false, Model::P2, "P2", None).unwrap();
        let b = register(&mut c, "hid:b", true, Model::P2, "P2", None).unwrap();
        assert!(machines(&c).unwrap().iter().all(|m| m.ambiguous));
        separate(&c, &a, &b).unwrap();
        assert!(machines(&c).unwrap().iter().all(|m| !m.ambiguous));
        let d = register(&mut c, "hid:d", true, Model::P2, "P2", None).unwrap();
        assert!(
            machines(&c)
                .unwrap()
                .iter()
                .find(|m| m.id == d)
                .unwrap()
                .ambiguous
        );
        resolve(&mut c, &a, Some(&d)).unwrap();
        assert_eq!(
            preferred_endpoint(&c, &a, None).unwrap().as_deref(),
            Some("hid:d")
        );
        assert_eq!(machines(&c).unwrap().len(), 2);
    }
    #[test]
    fn duplicate_submit_and_recovery_do_not_repeat_confirmed_pages() {
        let mut c = db();
        let mut r: Request = serde_json::from_value(
            serde_json::json!({"job_id":Uuid::new_v4(),"device":Uuid::new_v4(),"title":"A","raster":[0]}),
        )
        .unwrap();
        let id = r.job_id.to_string();
        submit(&mut c, &r).unwrap();
        c.execute("update jobs set phase='sending',total=3,done=1", [])
            .unwrap();
        recover(&c).unwrap();
        assert_eq!(submit(&mut c, &r).unwrap(), "uncertain");
        r.title = "B".into();
        assert!(submit(&mut c, &r).is_err());
        resume(&mut c, &id, "reprint").unwrap();
        assert_eq!(jobs(&c).unwrap()[0].done, 1);
        c.execute("update jobs set phase='uncertain'", []).unwrap();
        resume(&mut c, &id, "printed").unwrap();
        assert_eq!(jobs(&c).unwrap()[0].done, 2);
        assert!(resume(&mut c, &id, "printed").is_err());
    }
}
pub fn recover(c: &Connection) -> Result<()> {
    c.execute_batch("delete from scan_requests;
        update machines set paused=0;
        delete from discovered;
        insert into discovered(key,usb,name,state,reason) select e.key,e.usb,m.alias,'offline','' from endpoints e join machines m on m.id=e.machine;
        update endpoints set online=0; update attempts set status=case when status='发送中' then '发送中断' else '已发送 · 待核对' end where status in ('发送中','已发送 · 等回执','已发送 · 收到前张回执'); update jobs set phase='uncertain',reason='服务重新启动，请核对当前张。' where phase='sending';").map_err(err)?;
    c.execute("update jobs set phase='ready' where phase='queued' and exists(select 1 from pages where job=jobs.id)",[]).map_err(err)?;
    c.execute("update jobs set phase='held',reason=?1 where phase in ('queued','ready','held') and reason<>?1 and json_extract(request,'$.template') is null and json_extract(request,'$.raster') is null and not exists(select 1 from pages where job=jobs.id)",[MISSING_ARTWORK]).map_err(err)?;
    Ok(())
}
/// Stop new writes immediately. Release the handle after the current page.
pub fn connection(c: &Connection, id: &str, connect: bool) -> Result<()> {
    let tx = c.unchecked_transaction().map_err(err)?;
    let known = tx
        .execute(
            "update machines set paused=? where id=?",
            params![!connect, id],
        )
        .map_err(err)?
        != 0;
    let state = if connect { "requested" } else { "paused" };
    if known {
        if !connect {
            tx.execute("update endpoints set online=0 where machine=?", [id])
                .map_err(err)?;
        }
        tx.execute(
            "update discovered set state=?1,reason=''
             where key in (select key from endpoints where machine=?2 and online=0)
             and (state<>'connecting' or ?1='paused')",
            params![state, id],
        )
        .map_err(err)?;
    } else {
        let changed = tx
            .execute(
                "update discovered set state=?,reason='' where key=?
             and not exists(select 1 from endpoints where key=discovered.key)",
                params![state, id],
            )
            .map_err(err)?;
        if changed == 0 {
            return Err("设备已变化，请刷新列表".into());
        }
    }
    tx.commit().map_err(err)
}
pub fn preferred_endpoint(
    c: &Connection,
    id: &str,
    transport: Option<Transport>,
) -> Result<Option<String>> {
    c.query_row(
        "select key from endpoints where machine=?1 and online and (?2 is null or usb=?2) order by usb=(select preference<>'ble' from machines where id=?1) desc,key limit 1",
        params![id,transport.map(|t|t==Transport::Usb)],
        |r| r.get(0),
    )
    .optional()
    .map_err(err)
}
