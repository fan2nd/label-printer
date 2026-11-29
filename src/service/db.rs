use super::*;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
pub type Result<T> = std::result::Result<T, String>;
pub fn open() -> Result<Connection> {
    let path = crate::storage::path("print-center.sqlite3")?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .map_err(err)?;
        if f.metadata().map_err(err)?.permissions().mode() & 0o077 != 0 {
            f.set_permissions(std::fs::Permissions::from_mode(0o600))
                .map_err(err)?;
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
    create table if not exists separate(a text,b text,primary key(a,b));
    create table if not exists endpoints(key text primary key, machine text not null, usb integer not null, online integer not null, identity text);
    create table if not exists jobs(id text primary key, request text not null, original text not null, source text not null default 'CLI', phase text not null default 'queued', reason text not null default '', machine text, done integer not null default 0,total integer not null default 0,planned_media text,planned_material text,version integer not null default 0);
    create table if not exists pages(job text,n integer,pixels blob,level integer, preview text,primary key(job,n));
    create table if not exists config(key text primary key,value text not null);
    create table if not exists events(seq integer primary key,job text not null,payload text not null);
    create trigger if not exists created after insert on jobs begin insert into events(job,payload) values(new.id,json_object('job_id',new.id,'state',new.phase,'version',0)); end;
    create trigger if not exists updated after update of phase,reason,machine,done,total on jobs begin update jobs set version=old.version+1 where id=new.id;insert into events(job,payload) values(new.id,json_object('job_id',new.id,'state',new.phase,'reason',new.reason,'device',new.machine,'completed',new.done,'total',new.total,'version',old.version+1));end;").map_err(err)?;
    for (key, ty) in [
        ("planned_media", "text"),
        ("planned_material", "text"),
        ("source", "text not null default 'CLI'"),
    ] {
        if !c
            .query_row(
                "select exists(select 1 from pragma_table_info('jobs') where name=?)",
                [key],
                |r| r.get::<_, bool>(0),
            )
            .map_err(err)?
        {
            c.execute_batch(&format!("alter table jobs add column {key} {ty}"))
                .map_err(err)?;
        }
    }
    Ok(())
}
pub fn submit(c: &mut Connection, r: &Request) -> Result<String> {
    submit_from(c, r, "CLI")
}
pub fn submit_from(c: &mut Connection, r: &Request, source: &str) -> Result<String> {
    if r.device.is_none() && (r.media.is_none() || r.material.trim().is_empty()) {
        return Err("请选择目标设备或纸型及纸材。".into());
    }
    if r.density.is_some_and(|n| !(1..=15).contains(&n)) || r.copies == 0 {
        return Err("请检查份数和打印浓度。".into());
    }
    let value = serde_json::to_string(r).map_err(err)?;
    let tx = c
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let id = r.job_id.to_string();
    if let Some((old, state)) = tx
        .query_row("select original,phase from jobs where id=?", [&id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .optional()
        .map_err(err)?
    {
        if value != old {
            return Err("任务 UUID 已用于其他内容。".into());
        }
        return Ok(state);
    }
    tx.execute(
        "insert into jobs(id,request,original,source) values(?1,?2,?2,?3)",
        params![id, value, source],
    )
    .map_err(err)?;
    tx.commit().map_err(err)?;
    Ok("queued".into())
}
#[derive(Clone, PartialEq, Debug)]
pub struct Machine {
    pub id: String,
    pub model: Model,
    pub alias: String,
    pub media: Option<String>,
    pub material: String,
    pub online: bool,
    pub usb: bool,
    pub ambiguous: bool,
}
pub fn machines(c: &Connection) -> Result<Vec<Machine>> {
    let mut s=c.prepare("select m.id,model,alias,media,material,max(e.online),max(e.online*e.usb),
    exists(select 1 from endpoints a join endpoints b on a.usb<>b.usb join machines mb on mb.id=b.machine where a.machine=m.id and mb.model=m.model and mb.id<>m.id and a.online and b.online and not exists(select 1 from separate where separate.a=min(m.id,mb.id) and separate.b=max(m.id,mb.id)) and (a.identity is null or b.identity is null or a.identity=b.identity)) from machines m join endpoints e on e.machine=m.id group by m.id order by alias,m.id").map_err(err)?;
    let rows = s
        .query_map([], |r| {
            Ok(Machine {
                id: r.get(0)?,
                model: if r.get::<_, String>(1)? == "N1" {
                    Model::N1
                } else {
                    Model::P2
                },
                alias: r.get(2)?,
                media: r.get(3)?,
                material: r.get(4)?,
                online: r.get(5)?,
                usb: r.get(6)?,
                ambiguous: r.get(7)?,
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
#[derive(Clone, PartialEq)]
pub struct Job {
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
        result.push(Job {
            id: r.get(0).map_err(err)?,
            phase: r.get(1).map_err(err)?,
            reason: r.get(2).map_err(err)?,
            done: r.get(3).map_err(err)?,
            total: r.get(4).map_err(err)?,
            request: serde_json::from_str(&r.get::<_, String>(5).map_err(err)?).map_err(err)?,
            machine: r.get(6).map_err(err)?,
            source: r.get(7).map_err(err)?,
        })
    }
    Ok(result)
}
pub fn resume(c: &mut Connection, id: &str, action: &str) -> Result<()> {
    let tx = c
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let (phase, raw): (String, String) = tx
        .query_row("select phase,request from jobs where id=?", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(err)?;
    if phase == "uncertain" && matches!(action, "printed" | "reprint") {
        tx.execute("update jobs set done=done+?1,phase=case when done+?1=total then 'finished' else 'ready' end,reason='' where id=?2",params![usize::from(action=="printed"),id]).map_err(err)?;
    } else if phase == "held" {
        let mut r: Request = serde_json::from_str(&raw).map_err(err)?;
        if action == "split" {
            r.allow_split = true
        } else if let Some(v) = action.strip_prefix("density=") {
            r.density = Some(
                v.parse::<u8>()
                    .ok()
                    .filter(|x| (1..=15).contains(x))
                    .ok_or("浓度应为1～15")?,
            )
        } else if action != "retry" {
            return Err("恢复操作无效".into());
        }
        tx.execute(
            "update jobs set request=?,phase='queued',reason='' where id=?",
            params![serde_json::to_string(&r).map_err(err)?, id],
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
            preferred_endpoint(&c, &a).unwrap().as_deref(),
            Some("hid:01")
        );
        c.execute("update endpoints set online=0 where key='hid:01'", [])
            .unwrap();
        assert_eq!(
            preferred_endpoint(&c, &a).unwrap().as_deref(),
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
            preferred_endpoint(&c, &a).unwrap().as_deref(),
            Some("hid:d")
        );
        assert_eq!(machines(&c).unwrap().len(), 2);
    }
    #[test]
    fn duplicate_submit_and_recovery_do_not_repeat_confirmed_pages() {
        let mut c = db();
        let mut r: Request = serde_json::from_value(
            serde_json::json!({"job_id":Uuid::new_v4(),"device":Uuid::new_v4(),"title":"A"}),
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
    c.execute_batch("update endpoints set online=0; update jobs set phase='uncertain',reason='服务重新启动，请核对当前张。' where phase='sending';").map_err(err)
}
pub fn preferred_endpoint(c: &Connection, id: &str) -> Result<Option<String>> {
    c.query_row(
        "select key from endpoints where machine=? and online order by usb desc,key limit 1",
        [id],
        |r| r.get(0),
    )
    .optional()
    .map_err(err)
}
