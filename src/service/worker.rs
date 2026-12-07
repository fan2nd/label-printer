use super::*;
use discovery::Devices;
use rusqlite::{params, Connection};
use std::{collections::BTreeSet, time::Duration};
pub async fn schedule(devices: Devices, scans: discovery::Scans) -> Result<()> {
    run(devices, db::open, scans).await
}

async fn run<F>(devices: Devices, open: F, scans: discovery::Scans) -> Result<()>
where
    F: Fn() -> Result<Connection> + Clone + 'static,
{
    let mut waiting = BTreeSet::new();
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
        waiting.retain(|id| jobs.iter().any(|j| &j.id == id));
        for j in jobs
            .iter()
            .filter(|j| matches!(j.phase.as_str(), "queued" | "ready"))
        {
            let online = db::online_targets(&machines, &j.request, j.machine.as_deref());
            let mut candidates = online
                .iter()
                .copied()
                .filter(|m| m.matches_stock(&j.request))
                .collect::<Vec<_>>();
            if candidates.is_empty() {
                let target = j
                    .machine
                    .clone()
                    .or_else(|| j.request.device.map(|id| id.to_string()));
                if machines
                    .iter()
                    .any(|m| m.paused && Some(&m.id) == target.as_ref())
                {
                    c.execute("update jobs set reason='设备已手动断开，请先连接' where id=? and reason<>'设备已手动断开，请先连接' and phase in ('ready','queued')",[&j.id]).map_err(err)?;
                    continue;
                }
                let mut reasons = Vec::new();
                let first = waiting.insert(j.id.clone());
                for (t, scan) in [(Transport::Usb, &scans.usb), (Transport::Ble, &scans.ble)] {
                    if j.request.transport.is_some_and(|v| v != t) {
                        continue;
                    }
                    let target_id = j
                        .request
                        .device
                        .map(|v| v.to_string())
                        .or_else(|| j.machine.clone());
                    let message =
                        scan.waiting_status(first, &c, target_id.as_deref(), &j.request)?;
                    reasons.push(format!("{} · {message}", t.label()));
                }
                let reason = if !online.is_empty() {
                    format!(
                        "等待换纸 · {}",
                        j.request
                            .media
                            .and_then(|id| crate::core::builtin_media()
                                .iter()
                                .map(|(_, stock, _)| stock)
                                .find(|s| s.id == id)
                                .cloned())
                            .map(|s| s.name)
                            .unwrap_or_else(|| j
                                .request
                                .media
                                .map(|id| id.to_string())
                                .unwrap_or_default())
                            + " "
                            + &j.request.material
                    )
                } else {
                    reasons.join(" / ")
                };
                if j.reason != reason {
                    c.execute(
                        "update jobs set reason=? where id=? and phase in ('queued','ready')",
                        params![reason, j.id],
                    )
                    .map_err(err)?;
                }
                continue;
            }
            waiting.remove(&j.id);
            if j.request.model.is_some() && j.request.device.is_none() && candidates.len() > 1 {
                c.execute(
                    "update jobs set phase='held',reason='多台设备匹配，请选择设备' where id=?",
                    [&j.id],
                )
                .map_err(err)?;
                continue;
            }
            candidates.retain(|m| !active.contains(&m.id));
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
                match page::render(&j.request, &stock, m.model) {
                    Ok(p) => {
                        let tx = c.transaction().map_err(err)?;
                        tx.execute("delete from pages where job=?", [&j.id])
                            .map_err(err)?;
                        let count = j.request.copies;
                        tx.execute(
                            "insert into pages(job,n,pixels,preview) values(?,0,?,?)",
                            params![j.id, p.pixels, p.preview],
                        )
                        .map_err(err)?;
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
            let link = if key.starts_with("ble:") {
                "BLE · 发送中"
            } else {
                "USB · 发送中"
            };
            // A P0 status query cannot print. Keep the job ready until the first write.
            if m.model == Model::P0 {
                c.execute("update jobs set machine=?2,planned_material=?3 where id=?1 and phase='ready' and machine is null",
                    params![j.id,m.id,m.material]).map_err(err)?;
            } else {
                let claimed=c.execute("update jobs set phase='sending',machine=?2,planned_material=?4,reason=?3
                where id=?1 and phase='ready' and exists(select 1 from machines where id=?2 and media is jobs.planned_media
                and (jobs.machine is null or material=jobs.planned_material))", params![j.id,m.id,link,m.material]).map_err(err)?;
                if claimed != 1 {
                    continue;
                }
            }
            let id = m.id.clone();
            active.insert(id.clone());
            last_used.insert(id.clone(), std::time::Instant::now());
            let job = j.id.clone();
            let c = open()?;
            tasks.spawn_local(async move {
                let result = send(c, &job, device, &key).await;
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
    key: &str,
) -> Result<()> {
    let bytes: Vec<u8> = c
        .query_row(
            "select pixels from pages join jobs on jobs.id=pages.job where job=? and n=done % (select count(*) from pages where job=?1)",
            [id],
            |r| r.get(0),
        )
        .map_err(err)?;
    let mut printer = device.lock().await;
    let changed=c.execute("update jobs set phase='ready',reason='请装回本任务的标签纸' where id=? and phase in ('ready','sending') and not exists(select 1 from machines where machines.id=jobs.machine and media is planned_media and material=planned_material)",[id]).map_err(err)?;
    if changed > 0 {
        return Ok(());
    }
    if let Device::P0(p) = &mut *printer {
        print_p0(&c, id, p, &bytes, key).await?;
    } else {
        match printer.print_page(&bytes).await {
            Ok(()) => finish_page(
                &c,
                id,
                if key.starts_with("ble:") {
                    "BLE · 已发送"
                } else {
                    "USB · 已发送"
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

use crate::p0::{PageLink, Receipt};

async fn print_p0(
    c: &Connection,
    id: &str,
    p: &mut impl PageLink,
    data: &[u8],
    key: &str,
) -> Result<()> {
    let link = if key.starts_with("ble:") {
        "BLE"
    } else {
        "USB"
    };
    let previous = match p.status().await {
        Ok(r) if r.idle() => r,
        status => {
            let reason = match status {
                Ok(_) => format!("{link} · 等待设备就绪"),
                Err(e) => format!("{link} · 等待设备响应 · {e}"),
            };
            c.execute(
                "update jobs set reason=?2 where id=?1 and phase='ready' and reason<>?2",
                params![id, reason],
            )
            .map_err(err)?;
            return Ok(());
        }
    };
    let mut token = u16::from_be_bytes(Uuid::new_v4().as_bytes()[..2].try_into().unwrap());
    if token == previous.page {
        token = token.wrapping_add(1);
    }
    let commands = match crate::p0::commands(data, token) {
        Ok(v) => v,
        Err(e) => {
            c.execute(
                "update jobs set phase='held',reason=? where id=? and phase='ready'",
                params![e, id],
            )
            .map_err(err)?;
            return Ok(());
        }
    };
    let attempt = {
        let tx = c.unchecked_transaction().map_err(err)?;
        let claimed=tx.execute("update jobs set phase='sending',reason=?2 where id=?1 and phase='ready' and exists(select 1 from machines where id=jobs.machine and media is jobs.planned_media and material=jobs.planned_material)",params![id,format!("{link} · 发送中")]).map_err(err)?;
        if claimed == 0 {
            return Ok(());
        }
        tx.execute("insert into attempts(job,page,endpoint,link,token,status) select id,done+1,?2,?3,?4,'发送中' from jobs where id=?1",params![id,key,link,token]).map_err(err)?;
        let attempt = tx.last_insert_rowid();
        tx.commit().map_err(err)?;
        attempt
    };
    let result = match p.send(commands).await {
        Err(e) => Err(e),
        Ok(()) => {
            c.execute(
                "update attempts set status='已发送 · 等回执' where id=?",
                [attempt],
            )
            .map_err(err)?;
            wait_receipt(c, attempt, p, token).await
        }
    };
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
    tx.commit().map_err(err)
}

async fn wait_receipt(
    c: &Connection,
    attempt: i64,
    p: &mut impl PageLink,
    token: u16,
) -> Result<()> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(12);
    let mut last_error = None;
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let receipt: Receipt = match tokio::time::timeout_at(deadline, p.status()).await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                last_error = Some(e);
                continue;
            }
            Err(_) => break,
        };
        last_error = None;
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
    Err(match last_error {
        Some(e) => format!("未收到本张完成回执 · {e}，请核对出纸"),
        None => "未收到本张完成回执，请核对出纸".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    struct SimulatedP0 {
        checks: usize,
        writes: usize,
        token: u16,
        interrupt_write: bool,
    }

    impl PageLink for SimulatedP0 {
        async fn status(&mut self) -> Result<Receipt> {
            self.checks += 1;
            match self.checks {
                1 => Ok(Receipt { state: 1, page: 0 }),
                2 | 4 => Err("状态查询超时".into()),
                5 => Ok(Receipt {
                    state: 0,
                    page: self.token.wrapping_sub(1),
                }),
                _ => Ok(Receipt {
                    state: 0,
                    page: self.token,
                }),
            }
        }
        async fn send(&mut self, commands: Vec<Vec<u8>>) -> Result<()> {
            self.writes += 1;
            self.token = u16::from_be_bytes([commands[0][3], commands[0][4]]);
            if self.interrupt_write {
                Err("链路中断".into())
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn p0_retries_queries_and_keeps_one_write_per_page() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            for interrupt_write in [false, true] {
                let mut c = Connection::open_in_memory().unwrap();
                db::init(&c).unwrap();
                let machine =
                    db::register(&mut c, "ble:test", false, Model::P0, "test", Some("test"))
                        .unwrap();
                let r: Request = serde_json::from_value(
                    serde_json::json!({"job_id":Uuid::new_v4(),"device":machine,"title":"test","raster":[0]}),
                )
                .unwrap();
                db::submit(&mut c, &r).unwrap();
                let id = r.job_id.to_string();
                c.execute(
                    "update jobs set phase='ready',machine=?,planned_material='',total=1",
                    [machine],
                )
                .unwrap();
                let pixels = vec![0; 240 * 12];
                let mut p = SimulatedP0 {
                    checks: 0,
                    writes: 0,
                    token: 0,
                    interrupt_write,
                };
                for _ in 0..2 {
                    print_p0(&c, &id, &mut p, &pixels, "ble:test")
                        .await
                        .unwrap();
                    db::recover(&c).unwrap();
                    let job = db::jobs(&c).unwrap().pop().unwrap();
                    assert_eq!(job.phase, "ready");
                    assert!(job.attempts.is_empty());
                    assert_eq!(p.writes, 0);
                }
                print_p0(&c, &id, &mut p, &pixels, "ble:test")
                    .await
                    .unwrap();
                db::recover(&c).unwrap();
                let job = db::jobs(&c).unwrap().pop().unwrap();
                assert_eq!(job.attempts.len(), 1);
                assert_eq!(
                    job.phase,
                    if interrupt_write {
                        "uncertain"
                    } else {
                        "finished"
                    }
                );
                assert_eq!(job.done, usize::from(!interrupt_write));
                assert!(db::list_jobs(&c, true).unwrap().is_empty());
                assert_eq!(p.writes, 1);
                if !interrupt_write {
                    assert_eq!(p.checks, 6);
                }
            }
        });
    }
    #[test]
    fn held_review_resumes_its_frozen_page_on_the_selected_printer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("queue");
        let open = move || Connection::open(&path).map_err(err);
        let mut c = open().unwrap();
        db::init(&c).unwrap();
        let devices = Devices::default();
        let stock = Media::for_model(Model::P2);
        let mut stations = Vec::new();
        for key in ["ble:a", "ble:b"] {
            let id = db::register(&mut c, key, false, Model::P2, key, Some(key)).unwrap();
            set_stock(&c, &id, stock.id, "白").unwrap();
            let sink = Arc::new(Mutex::new(Vec::new()));
            devices.lock().unwrap().insert(
                key.into(),
                Arc::new(tokio::sync::Mutex::new(Device::Recorder(sink.clone()))),
            );
            stations.push((id, sink));
        }
        let r: Request = serde_json::from_value(serde_json::json!({
            "job_id":Uuid::new_v4(),"model":"P2","media":stock.id,"material":"白","title":"REVIEWED"
        }))
        .unwrap();
        let id = r.job_id.to_string();
        c.execute(
            "insert into jobs(id,request,original,source) values(?1,?2,?2,'桌面')",
            params![id, serde_json::to_string(&r).unwrap()],
        )
        .unwrap();
        c.execute(
            "insert into pages(job,n,pixels,preview) values(?,0,?,'')",
            params![id, vec![7u8; 240 * 48]],
        )
        .unwrap();
        c.execute("update jobs set phase='ready',total=1,planned_media=?,planned_material='白' where id=?",params![stock.id.to_string(),id]).unwrap();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        tokio::task::LocalSet::new().block_on(&rt, async {
            let worker = tokio::task::spawn_local(run(devices, open, discovery::Scans::default()));
            tokio::time::timeout(Duration::from_secs(5), async {
                while db::jobs(&c).unwrap()[0].phase != "held" {
                    assert!(!worker.is_finished());
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                let selected = &stations[1].0;
                let bind = format!("device={selected}");
                set_stock(&c, selected, stock.id, "银").unwrap();
                assert!(db::resume(&mut c, &id, &bind).is_err());
                assert_eq!(db::jobs(&c).unwrap()[0].phase, "held");
                set_stock(&c, selected, stock.id, "白").unwrap();
                db::resume(&mut c, &id, &bind).unwrap();
                while db::jobs(&c).unwrap()[0].phase != "finished" {
                    assert!(!worker.is_finished());
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .unwrap();
            worker.abort();
        });
        assert!(stations[0].1.lock().unwrap().is_empty());
        assert_eq!(*stations[1].1.lock().unwrap(), [7]);
        assert_eq!(
            db::jobs(&c).unwrap()[0].machine.as_deref(),
            Some(stations[1].0.as_str())
        );
    }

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
        for (material, marker, copies) in [("白", 5, 1), ("银", 3, 3)] {
            let r=serde_json::from_value(serde_json::json!({"job_id":Uuid::new_v4(),"media":stock.id,"material":material,"title":"AO3401A","raster":vec![marker as u8;240*48],"copies":copies})).unwrap();
            db::submit(&mut c, &r).unwrap();
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        tokio::task::LocalSet::new().block_on(&rt, async {
            c.execute("update endpoints set online=0", []).unwrap();
            let scans = discovery::Scans::default();
            let task = tokio::task::spawn_local(run(devices, open, scans.clone()));
            tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    if db::jobs(&c)
                        .unwrap()
                        .iter()
                        .all(|j| j.phase == "queued" && j.reason.contains("正在重新扫描"))
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
            })
            .await
            .unwrap();
            assert!(sinks.iter().all(|s| s.lock().unwrap().is_empty()));
            c.execute("update endpoints set online=1", []).unwrap();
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
