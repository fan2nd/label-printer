//! Manual editor jobs keep the exact raster the operator reviewed.
use super::{db, err, Media, Model, Request, Transport};
use db::{Machine, Result};
use rusqlite::{params, Connection};

use uuid::Uuid;

#[derive(Clone, PartialEq)]
pub struct Draft {
    pub area: crate::area::PrintArea,
    pub model: Model,
    pub media: Media,
    pub title: String,
    pub copies: usize,
}
#[derive(Clone, PartialEq)]
pub(super) struct Sheet {
    pub(super) pixels: Vec<u8>,
    pub(super) preview: String,
}
pub(super) fn insert_local(
    tx: &rusqlite::Transaction<'_>,
    d: &Draft,
    machine: Option<&Machine>,
    sheets: &[Sheet],
    transport: Option<Transport>,
    id: Uuid,
) -> Result<String> {
    let stock = d.media.id.to_string();
    let id_target = machine.map(|m| m.id.as_str());
    let material = if let Some(m) = machine {
        let live = db::machines(tx)?
            .into_iter()
            .find(|v| v.id == m.id && v.model == m.model && !v.ambiguous)
            .ok_or("设备身份已变，请重新选机")?;
        if live.media != m.media || live.material != m.material {
            return Err("装纸登记已变化，请核对后再确认".into());
        }
        if live.media.as_ref() != Some(&stock) {
            tx.execute(
                "update machines set media=?,material='' where id=?",
                params![stock, m.id],
            )
            .map_err(err)?;
            String::new()
        } else {
            live.material
        }
    } else {
        String::new()
    };
    let r:Request=serde_json::from_value(serde_json::json!({"job_id":id,"device":id_target,"model":machine.map(|m|m.model).unwrap_or(d.model),"media":stock,"material":material,"title":d.title,"area":d.area,"copies":d.copies,"transport":transport})).map_err(err)?;
    db::insert_request(tx, &r, "手动打印", &serde_json::to_string(&r).map_err(err)?)?;
    let id = id.to_string();
    for (i, s) in sheets.iter().enumerate() {
        for copy in 0..d.copies {
            tx.execute(
                "insert into pages(job,n,pixels,preview) values(?,?,?,?)",
                params![id, i * d.copies + copy, s.pixels, s.preview],
            )
            .map_err(err)?;
        }
    }
    tx.execute("update jobs set machine=?,planned_media=?,planned_material=?,total=?,phase='ready' where id=?",params![id_target,stock,material,sheets.len()*d.copies,id]).map_err(err)?;
    Ok(id)
}

pub fn progress(id: &str) -> Result<(String, usize, usize, String)> {
    progress_on(&db::open()?, id)
}

fn progress_on(c: &Connection, id: &str) -> Result<(String, usize, usize, String)> {
    c.query_row(
            "select phase,done,total,trim(coalesce(m.alias || ' · ','') || case when phase='finished' and a.received=a.token and a.status='设备已确认' then a.link || ' · 设备已回执 ' || printf('%04X',a.received) else j.reason end,' ·')
             from jobs j left join machines m on m.id=j.machine left join attempts a on a.id=(select max(id) from attempts where job=j.id and page=j.done) where j.id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .map_err(err)
}
pub fn stop(id: &str) -> Result<()> {
    db::open()?.execute("update jobs set total=case when phase='sending' then done+1 else done end,phase=case when phase='sending' then phase else 'finished' end,reason='已停止后续打印' where id=? and source='手动打印' and phase in ('ready','sending')",[id]).map_err(err)?;
    Ok(())
}
