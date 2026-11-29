use super::*;
use discovery::Devices;
use rusqlite::{params, Connection};
use std::{collections::BTreeSet, time::Duration};
pub async fn schedule(devices: Devices) -> Result<()> {
    run(devices, db::open).await
}

async fn run<F>(devices: Devices, open: F) -> Result<()>
where
    F: Fn() -> Result<Connection> + Clone + 'static,
{
    let mut active = BTreeSet::new();
    let mut last_used = std::collections::BTreeMap::new();
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        while let Some(result) = tasks.try_join_next() {
            let (id, res): (String, Result<()>) = result.map_err(err)?;
            active.remove(&id);
            if let Err(e) = res {
                eprintln!("{e}")
            }
        }
        let mut c = open()?;
        let machines = db::machines(&c)?;
        let jobs = db::list_jobs(&c, true)?;
        for j in jobs
            .iter()
            .filter(|j| matches!(j.phase.as_str(), "queued" | "ready"))
        {
            let mut candidates = machines
                .iter()
                .filter(|m| {
                    m.online
                        && j.request.transport.is_none_or(|t| match t {
                            Transport::Usb => m.usb,
                            Transport::Ble => m.ble,
                        })
                        && !m.ambiguous
                        && !active.contains(&m.id)
                        && j.machine.as_ref().is_none_or(|v| v == &m.id)
                        && j.request.device.is_none_or(|id| id.to_string() == m.id)
                        && j.request
                            .media
                            .is_none_or(|id| Some(id.to_string()) == m.media)
                        && (j.request.material.is_empty() || m.material == j.request.material)
                        && (m.media.is_some() || j.request.raster.is_some())
                })
                .collect::<Vec<_>>();
            candidates.sort_by_key(|m| {
                (
                    jobs.iter()
                        .filter(|q| q.machine.as_ref() == Some(&m.id) && q.phase != "finished")
                        .map(|q| q.total.saturating_sub(q.done))
                        .sum::<usize>(),
                    last_used.get(&m.id).copied(),
                )
            });
            let Some(m) = candidates.first() else {
                continue;
            };
            let key = db::preferred_endpoint(&c, &m.id, j.request.transport)?;
            let Some(key) = key else { continue };
            let Some(device) = devices.lock().unwrap().get(&key).cloned() else {
                continue;
            };
            if j.phase == "queued" {
                let stock = media_list()?
                    .into_iter()
                    .find(|s| Some(s.id.to_string()) == m.media)
                    .unwrap_or_else(|| Media::for_model(m.model));
                match layout::prepare(&j.request, &stock, m.model, &m.id) {
                    Ok(pages) => {
                        let tx = c.transaction().map_err(err)?;
                        tx.execute("delete from pages where job=?", [&j.id])
                            .map_err(err)?;
                        let count = pages
                            .len()
                            .checked_mul(j.request.copies)
                            .ok_or("份数溢出")?;
                        for (i, p) in pages.iter().enumerate() {
                            tx.execute(
                                "insert into pages values(?,?,?,?,?)",
                                params![j.id, i, p.pixels, p.level, p.preview],
                            )
                            .map_err(err)?;
                        }
                        tx.execute(
                            "update jobs set phase='ready',machine=?,total=?,planned_media=?,planned_material=?,reason='' where id=?",
                            params![m.id,count,m.media,m.material,j.id],
                        )
                        .map_err(err)?;
                        tx.commit().map_err(err)?;
                    }
                    Err(e) => {
                        c.execute(
                            "update jobs set phase='held',machine=?,reason=? where id=?",
                            params![m.id, e, j.id],
                        )
                        .map_err(err)?;
                        continue;
                    }
                }
            }
            let claimed=c.execute("update jobs set phase='sending' where id=? and phase='ready' and exists(select 1 from machines where id=? and media is jobs.planned_media and material=jobs.planned_material)",params![j.id,m.id]).map_err(err)?;
            if claimed != 1 {
                continue;
            }
            let id = m.id.clone();
            active.insert(id.clone());
            last_used.insert(id.clone(), std::time::Instant::now());
            let job = j.id.clone();
            let model = m.model;
            let c = open()?;
            tasks.spawn_local(async move {
                let result = send(c, &job, device, model, &key).await;
                (id, result)
            });
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}
async fn send(
    c: Connection,
    id: &str,
    device: std::sync::Arc<tokio::sync::Mutex<Device>>,
    model: Model,
    key: &str,
) -> Result<()> {
    let (bytes, level): (Vec<u8>, u8) = c
        .query_row(
            "select pixels,level from pages join jobs on jobs.id=pages.job where job=? and n=done % (select count(*) from pages where job=?1)",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(err)?;
    let mut printer = device.lock().await;
    if let Device::N1(n) = &mut *printer {
        if let Some(code) = n.read_stock_barcode().await {
            let machine: String = c
                .query_row("select machine from jobs where id=?", [id], |r| r.get(0))
                .map_err(err)?;
            discovery::record_stock(&c, &machine, &code)?;
        }
    }
    let changed=c.execute("update jobs set phase='ready',reason='请装回本任务的标签纸' where id=? and not exists(select 1 from machines where machines.id=jobs.machine and media is planned_media and material=planned_material)",[id]).map_err(err)?;
    if changed > 0 {
        return Ok(());
    }
    if let Device::P0(p) = &mut *printer {
        let page: usize = c
            .query_row("select done+1 from jobs where id=?", [id], |r| r.get(0))
            .map_err(err)?;
        let token = u16::from_be_bytes(Uuid::new_v4().as_bytes()[..2].try_into().unwrap());
        let link = if key.starts_with("ble:") {
            "BLE"
        } else {
            "USB"
        };
        c.execute(
            "insert into attempts(job,page,endpoint,link,token,status) values(?,?,?,?,?,'发送中')",
            params![id, page, key, link, token],
        )
        .map_err(err)?;
        let attempt = c.last_insert_rowid();
        let result = send_p0(&c, attempt, p, &bytes, token).await;
        let tx = c.unchecked_transaction().map_err(err)?;
        match result {
            Ok(()) => {
                tx.execute(
                    "update attempts set status='设备已确认',received=token where id=?",
                    [attempt],
                )
                .map_err(err)?;
                finish_page(&tx, id, "设备已确认")?;
            }
            Err(e) => {
                tx.execute("update attempts set status=case when status='发送中' then '发送中断' else '已发送 · 待核对' end where id=?",[attempt]).map_err(err)?;
                tx.execute(
                    "update jobs set phase='uncertain',reason=? where id=?",
                    params![e, id],
                )
                .map_err(err)?;
            }
        }
        tx.commit().map_err(err)?;
    } else {
        match printer.print_page(&bytes, level).await {
            Ok(()) => finish_page(
                &c,
                id,
                if model == Model::N1 {
                    "设备已确认"
                } else {
                    "已发送"
                },
            )?,
            Err(e) => {
                c.execute(
                    "update jobs set phase='uncertain',reason=? where id=?",
                    params![e, id],
                )
                .map_err(err)?;
            }
        }
    }
    Ok(())
}

fn finish_page(c: &Connection, id: &str, reason: &str) -> Result<()> {
    c.execute("update jobs set done=done+1,phase=case when done+1=total then 'finished' else 'ready' end,reason=? where id=?",params![reason,id]).map_err(err)?;
    Ok(())
}

async fn send_p0(
    c: &Connection,
    attempt: i64,
    p: &mut crate::p0::Printer,
    data: &[u8],
    mut token: u16,
) -> Result<()> {
    let previous = p.status().await?;
    if !previous.idle() {
        return Err("设备未就绪".into());
    }
    if previous.page == token {
        token = token.wrapping_add(1);
        c.execute(
            "update attempts set token=? where id=?",
            params![token, attempt],
        )
        .map_err(err)?;
    }
    p.send(data, token).await?;
    c.execute(
        "update attempts set status='已发送 · 等回执' where id=?",
        [attempt],
    )
    .map_err(err)?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let receipt = p.status().await?;
        let received = receipt.page;
        if receipt.completes(token) {
            return Ok(());
        }
        let status = if received == token {
            "已发送 · 等回执"
        } else {
            "已发送 · 收到前张回执"
        };
        c.execute("update attempts set status=?1,received=?2 where id=?3 and (received is not ?2 or status<>?1)",params![status,received,attempt]).map_err(err)?;
    }
    Err("未收到本张完成回执，请核对出纸".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    #[test]
    fn material_routes_to_the_correct_queue_and_dual_transport_writes_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("queue");
        let open = move || Connection::open(&path).map_err(err);
        let mut c = open().unwrap();
        db::init(&c).unwrap();
        let devices = Devices::default();
        let mut sinks = Vec::new();
        let stock = Media::for_model(Model::P2);
        for (key, usb, identity, material) in [
            ("ble:a", false, "A", "银"),
            ("hid:a", true, "A", "银"),
            ("ble:b", false, "B", "白"),
        ] {
            let id = db::register(&mut c, key, usb, Model::P2, identity, Some(identity)).unwrap();
            c.execute(
                "update machines set media=?,material=? where id=?",
                params![stock.id.to_string(), material, id],
            )
            .unwrap();
            let sink = Arc::new(Mutex::new(Vec::new()));
            sinks.push(sink.clone());
            devices.lock().unwrap().insert(
                key.into(),
                Arc::new(tokio::sync::Mutex::new(Device::Recorder(sink))),
            );
        }
        for (material, level, copies) in [("白", 5, 1), ("银", 3, 3)] {
            let r=serde_json::from_value(serde_json::json!({"job_id":Uuid::new_v4(),"media":stock.id,"material":material,"title":"AO3401A","density":level,"copies":copies})).unwrap();
            db::submit(&mut c, &r).unwrap();
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        tokio::task::LocalSet::new().block_on(&rt, async {
            let task = tokio::task::spawn_local(run(devices, open));
            tokio::time::timeout(Duration::from_secs(5), async {
                while db::jobs(&c).unwrap().iter().any(|j| j.phase != "finished") {
                    assert!(!task.is_finished());
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .unwrap();
            task.abort()
        });
        assert!(sinks[0].lock().unwrap().is_empty());
        assert_eq!(*sinks[1].lock().unwrap(), [3, 3, 3]);
        assert_eq!(*sinks[2].lock().unwrap(), [5]);
    }
}
