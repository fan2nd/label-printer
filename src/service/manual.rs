//! Manual editor jobs keep the exact raster the operator reviewed.
use super::{db, err, Media, Model, Request, Transport};
use db::{Machine, Result};
use dioxus::prelude::*;
use rusqlite::{params, Connection, TransactionBehavior};
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

#[derive(Clone, PartialEq)]
pub struct Draft {
    pub area: crate::area::PrintArea,
    pub model: Model,
    pub media: Media,
    pub title: String,
    pub records: Vec<String>,
    pub record_inputs: Vec<(crate::core::Template, crate::core::Row, String)>,
    pub copies: usize,
    pub proof: bool,
    pub turns: u8,
}
#[derive(Clone, PartialEq)]
struct Sheet {
    pixels: Vec<u8>,
    preview: String,
    level: u8,
}
fn prepare(d: &Draft, model: Model, preference: Option<u8>) -> Result<Vec<Sheet>> {
    let density = preference.unwrap_or(crate::p2::DEFAULT_DENSITY);
    d.records
        .iter()
        .enumerate()
        .map(|(i, original_svg)| {
            let updated;
            let svg = if let Some((t, row, seq)) =
                d.record_inputs.get(i).filter(|(t, _, _)| t.area != d.area)
            {
                let mut task = t.clone();
                task.set_print_area(d.area, model)?;
                updated = crate::core::render_svg(&task, row, seq)?;
                &updated
            } else {
                original_svg
            };
            let pixels = model.rasterize_in_area(svg, &d.media, d.area)?;
            let level = if model == Model::P2 { density } else { 1 };
            let preview =
                crate::raster::preview_png(&pixels, &d.media, model.head_dots().unwrap())?;
            Ok(Sheet {
                pixels,
                preview,
                level,
            })
        })
        .collect()
}

fn enqueue(
    c: &mut Connection,
    d: &Draft,
    machine: Option<&Machine>,
    sheets: &[Sheet],
    transport: Option<Transport>,
) -> Result<String> {
    let tx = c
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let id = insert_sheets(&tx, d, machine, sheets, transport)?;
    tx.commit().map_err(err)?;
    Ok(id)
}

fn insert_sheets(
    tx: &rusqlite::Transaction<'_>,
    d: &Draft,
    machine: Option<&Machine>,
    sheets: &[Sheet],
    transport: Option<Transport>,
) -> Result<String> {
    let stock = d.media.id.to_string();
    let id_target = machine.map(|m| m.id.as_str());
    let material = if let Some(m) = machine {
        let live = db::machines(tx)?
            .into_iter()
            .find(|v| v.id == m.id && !v.ambiguous)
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
    let id = Uuid::new_v4();
    let r:Request=serde_json::from_value(serde_json::json!({"job_id":id,"device":id_target,"model":machine.map(|m|m.model).unwrap_or(d.model),"media":stock,"material":material,"title":d.title,"area":d.area,"copies":d.copies,"transport":transport})).map_err(err)?;
    db::insert_request(tx, &r, "手动打印", &serde_json::to_string(&r).map_err(err)?)?;
    let id = id.to_string();
    for (i, s) in sheets.iter().enumerate() {
        let level = s.level;
        for copy in 0..d.copies {
            tx.execute(
                "insert into pages(job,n,pixels,level,preview) values(?,?,?,?,?)",
                params![id, i * d.copies + copy, s.pixels, level, s.preview],
            )
            .map_err(err)?;
        }
    }
    tx.execute("update jobs set machine=?,planned_media=?,planned_material=?,total=?,phase='ready' where id=?",params![id_target,stock,material,sheets.len()*d.copies,id]).map_err(err)?;
    Ok(id)
}

fn direct_target(c: &Connection, d: &Draft) -> Result<Option<Machine>> {
    let devices = candidates(db::machines(c)?, &d.media);
    let mut online = devices.into_iter().filter(|m| m.online);
    let target = online.next();
    Ok(target.filter(|m| {
        online.next().is_none() && m.model == d.model && m.media == Some(d.media.id.to_string())
    }))
}

pub fn try_direct(d: &Draft, density: u8) -> Result<Option<String>> {
    try_direct_on(&mut db::open()?, d, density)
}

fn try_direct_on(c: &mut Connection, d: &Draft, density: u8) -> Result<Option<String>> {
    let Some(target) = direct_target(c, d)? else {
        return Ok(None);
    };
    let sheets = prepare(d, target.model, Some(density))?;
    let tx = c
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    if direct_target(&tx, d)?.as_ref() != Some(&target) {
        return Ok(None);
    }
    let id = insert_sheets(&tx, d, Some(&target), &sheets, None)?;
    tx.commit().map_err(err)?;
    Ok(Some(id))
}

fn candidates(mut devices: Vec<Machine>, stock: &Media) -> Vec<Machine> {
    devices.retain(|m| !m.ambiguous && m.model.supports(stock));
    devices.sort_by_key(|m| (!m.online, m.media.as_deref() != Some(&stock.id.to_string())));
    devices
}
fn default_machine(list: &[Machine], stock: &Media) -> Option<String> {
    let id = stock.id.to_string();
    let mut matched = list.iter().filter(|m| m.media.as_ref() == Some(&id));
    let first = matched.next();
    if matched.next().is_some() {
        return None;
    }
    first
        .or_else(|| list.first().filter(|_| list.len() == 1))
        .map(|m| m.id.clone())
}

#[component]
pub fn Confirm(
    draft: Arc<Draft>,
    initial_density: u8,
    on_close: EventHandler<()>,
    on_submit: EventHandler<String>,
) -> Element {
    let mut d = use_signal(|| draft.clone());
    let mut devices = use_signal(Vec::<Machine>::new);
    let mut selected = use_signal(String::new);
    let mut touched = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut index = use_signal(|| 0usize);
    let mut transport = use_signal(|| None::<Transport>);
    let mut submitted = use_signal(|| false);
    let stocks = use_hook(|| super::media_list().unwrap_or_default());
    use_future(move || async move {
        loop {
            match db::open().and_then(|c| db::machines(&c)) {
                Ok(items) => {
                    let list = candidates(items, &d.peek().media);
                    if !touched() {
                        let choice = default_machine(&list, &d.peek().media).unwrap_or_default();
                        if selected.peek().as_str() != choice {
                            if !selected.peek().is_empty()
                                && !list.iter().any(|m| m.id == *selected.peek())
                            {
                                touched.set(true);
                                error.set("所选设备已离线，请重新选择或等待恢复".into());
                            } else {
                                selected.set(choice);
                            }
                        }
                    }
                    if *devices.peek() != list {
                        devices.set(list)
                    }
                }
                Err(e) => error.set(e),
            }
            tokio::time::sleep(Duration::from_millis(450)).await;
        }
    });
    let target = use_memo(move || devices.read().iter().find(|m| m.id == selected()).cloned());
    let plan = use_resource(move || {
        let snapshot = target();
        let draft = d();
        let searching = devices.read().is_empty();
        let preference = Some(initial_density);
        async move {
            if snapshot.is_none() && !searching {
                return None;
            }
            let model = snapshot.as_ref().map_or(draft.model, |m| m.model);
            let id = snapshot.map(|m| m.id);
            let key = (id.clone(), draft.area, preference);
            let sheets = tokio::task::spawn_blocking(move || prepare(&draft, model, preference))
                .await
                .map_err(err)
                .and_then(|r| r)
                .map(Arc::new);
            Some((key, sheets))
        }
    });
    let list = devices.read();
    let machine = target();
    let stock = &draft.media;
    let n = draft.records.len();
    let total = n * draft.copies;
    let idx = index().min(n - 1);
    let stock_name = |m: &Machine| {
        stocks
            .iter()
            .find(|s| Some(s.id.to_string()) == m.media)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "未登记".into())
    };
    let replace = machine
        .as_ref()
        .is_some_and(|m| m.media != Some(stock.id.to_string()));
    let action = format!("{}打印 {total} 张", if replace { "已换纸并" } else { "" });
    let read = plan.read();
    let result = read
        .as_ref()
        .and_then(Option::as_ref)
        .filter(|((id, area, _), _)| {
            *area == d.read().area
                && id.as_deref() == machine.as_ref().map(|m| m.id.as_str())
                && (machine.is_some() || list.is_empty())
        })
        .map(|(_, r)| r);
    let pages = result.and_then(|r| r.as_ref().ok()).cloned();
    let ready = pages.is_some();
    let (w, h) = stock.canvas_size();
    let (vw, vh) = if draft.turns % 2 == 1 { (h, w) } else { (w, h) };
    let arrow = crate::stock::feed_arrow(draft.turns);
    let transform = match draft.turns {
        1 => format!("translate({h} 0) rotate(90)"),
        2 => format!("translate({w} {h}) rotate(180)"),
        3 => format!("translate(0 {w}) rotate(270)"),
        _ => String::new(),
    };
    rsx! {
        dialog{class:"dialog native-dialog manual-print","aria-label":"手动打印",onmounted:move|e|{let _=e;let _=document::eval("const d=document.querySelector('.manual-print');d.showModal();");},oncancel:move|_|on_close.call(()),
            div{class:"section-row",h2{if draft.proof{"打印这张"}else{"打印全部"}}
            crate::ui::layout_controls::AreaPicker{media:stock.clone(),model:machine.as_ref().map(|m|m.model).unwrap_or(draft.model),area:d.read().area,
                on_change:move|area|{ Arc::make_mut(&mut *d.write()).area=area; }
            }}
            if list.is_empty(){p{role:"status","等待 {draft.model.name()} · 提交后自动重扫"}}
            else {label{"打印机" select{value:"{selected}",onchange:move|e|{touched.set(true);selected.set(e.value());transport.set(None);error.set(String::new());},
                option{value:"",selected:selected().is_empty(),"选择打印机"}
                for m in list.iter(){ {let suffix=if list.iter().filter(|v|v.alias==m.alias).count()>1{format!(" · {}",&m.id[m.id.len().saturating_sub(6)..])}else{String::new()};rsx!{option{value:"{m.id}",selected:selected()==m.id,"{m.alias}{suffix} · {stock_name(m)}"}}} }
            }}}
            if let Some(m)=machine.as_ref(){
                if !m.online{p{role:"status","设备离线，提交后自动重扫"}}
                if replace{p{"当前登记　{stock_name(m)}"}p{strong{"请装入　{stock.name}"}}}
                if m.model==Model::P0 {label{"链路" select{value:transport().map(Transport::label).unwrap_or("auto"),onchange:move|e|transport.set(match e.value().as_str(){"USB"=>Some(Transport::Usb),"BLE"=>Some(Transport::Ble),_=>None}),option{value:"auto","自动（优先 USB）"}option{"USB"}option{"BLE"}}}}
            }
            if machine.is_some() && result.is_none(){p{role:"status","正在生成打印点阵…"}}
            if let Some(sheets)=pages.as_ref(){
                span{class:"muted","出纸 {arrow}"} svg{class:"manual-proof",view_box:"0 0 {vw} {vh}",role:"img","aria-label":"实际打印点阵", image{href:"{sheets[idx].preview}",width:"{w}",height:"{h}",transform:"{transform}"}
                    if let Ok(rect)=d.read().area.paper_rect(stock,machine.as_ref().map(|m|m.model).unwrap_or(draft.model)){
                        rect{class:"area-outline",x:"{rect.x}",y:"{rect.y}",width:"{rect.w}",height:"{rect.h}",transform:"{transform}"}}
                }
                if !draft.proof{div{class:"actions",button{disabled:idx==0,onclick:move |_|index.set(idx-1),"上一条"}span{"{idx+1}/{n} 条 × {draft.copies} 份"}button{disabled:idx+1>=n,onclick:move |_|index.set(idx+1),"下一条"}}}
            }
            if let Some(Err(e))=result{p{role:"alert","{e}"}}
            if !error().is_empty(){p{role:"alert","{error}"}}
            footer{class:"actions",button{onclick:move |_|on_close.call(()),"取消"}button{class:"primary",disabled:!ready||submitted(),onclick:move |_|{
                if *submitted.peek(){return}
                if machine.is_none() && !devices.peek().is_empty(){return;}
                let Some(sheets)=pages.as_ref() else{return};
                submitted.set(true);
                match db::open().and_then(|mut c|enqueue(&mut c,&d.read(),machine.as_ref(),sheets,transport())){
                    Ok(id)=>on_submit.call(id),Err(e)=>{error.set(e);submitted.set(false);}
                }
            },"{action}"}}
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    fn machine(c: &mut Connection, serial: &str, media: &Media) -> Machine {
        let key = format!("ble:{serial}");
        let id = db::register(c, &key, false, Model::P0, serial, Some(serial)).unwrap();
        c.execute(
            "update machines set media=?,material='原纸材' where id=?",
            params![media.id.to_string(), id],
        )
        .unwrap();
        db::machines(c)
            .unwrap()
            .into_iter()
            .find(|m| m.id == id)
            .unwrap()
    }
    #[test]
    fn selection_counts_physical_machines_and_prefers_loaded_stock() {
        let mut c = Connection::open_in_memory().unwrap();
        db::init(&c).unwrap();
        let media = Media::for_model(Model::P0);
        let a = machine(&mut c, "A", &media);
        db::register(&mut c, "hid:a", true, Model::P0, "A", Some("A")).unwrap();
        let mut list = candidates(db::machines(&c).unwrap(), &media);
        assert_eq!(list.len(), 1);
        assert_eq!(default_machine(&list, &media), Some(a.id.clone()));
        list.push(machine(&mut c, "B", &media));
        assert_eq!(default_machine(&list, &media), None);
        list[1].media = None;
        assert_eq!(default_machine(&list, &media), Some(a.id));
    }
    #[test]
    fn direct_print_requires_one_online_machine_and_registered_stock() {
        let mut c = Connection::open_in_memory().unwrap();
        db::init(&c).unwrap();
        let media = Media::for_model(Model::P0);
        let draft = Draft {
            area: Default::default(),
            model: Model::P0,
            media: media.clone(),
            title: "测试".into(),
            records: vec![format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='{}' height='{}'></svg>",
                media.canvas_size().0,
                media.canvas_size().1
            )],
            record_inputs: vec![],
            copies: 1,
            proof: true,
            turns: 0,
        };
        let a = machine(&mut c, "A", &media);
        db::register(&mut c, "hid:A", true, Model::P0, "A", Some("A")).unwrap();
        let id = try_direct_on(&mut c, &draft, 1).unwrap().unwrap();
        let jobs = db::jobs(&c).unwrap();
        assert_eq!(jobs[0].id, id);
        assert_eq!(jobs[0].total, 1);
        assert_eq!(jobs[0].machine.as_ref(), Some(&a.id));
        assert_eq!(progress_on(&c, &id).unwrap().0, "ready");
        c.execute(
            "update jobs set done=1,phase='finished',reason='已发送' where id=?",
            [&id],
        )
        .unwrap();
        assert!(!progress_on(&c, &id).unwrap().3.contains("设备已回执"));
        c.execute("insert into attempts(job,page,endpoint,link,token,status,received) values(?,1,'hid:A','USB',42,'设备已确认',42)",[&id]).unwrap();
        let result = progress_on(&c, &id).unwrap().3;
        assert!(result.contains("USB · 设备已回执 002A"), "{result}");
        machine(&mut c, "B", &media);
        assert!(try_direct_on(&mut c, &draft, 1).unwrap().is_none());
        c.execute("update endpoints set online=0 where machine<>?", [&a.id])
            .unwrap();
        c.execute("update machines set media=null where id=?", [&a.id])
            .unwrap();
        assert!(try_direct_on(&mut c, &draft, 1).unwrap().is_none());
        c.execute("update endpoints set online=0", []).unwrap();
        assert!(try_direct_on(&mut c, &draft, 1).unwrap().is_none());
        assert_eq!(db::jobs(&c).unwrap().len(), 1);
    }
    #[test]
    fn new_roll_and_exact_reviewed_batch_commit_together() {
        let mut c = Connection::open_in_memory().unwrap();
        db::init(&c).unwrap();
        let media = Media::for_model(Model::P0);
        let mut m = machine(&mut c, "A", &media);
        c.execute("update machines set media=null", []).unwrap();
        let d = Draft {
            record_inputs: Vec::new(),
            area: Default::default(),
            model: Model::P0,
            title: "料号".into(),
            media: media.clone(),
            proof: false,
            turns: 1,
            copies: 2,
            records: vec![],
        };
        let pages = [
            Sheet {
                pixels: vec![1],
                preview: "first".into(),
                level: 1,
            },
            Sheet {
                pixels: vec![2],
                preview: "second".into(),
                level: 5,
            },
        ];
        assert!(enqueue(&mut c, &d, Some(&m), &pages, None).is_err());
        m.media = None;
        assert_eq!(db::jobs(&c).unwrap().len(), 0);
        assert_eq!(db::machines(&c).unwrap()[0].media, None);
        let id = enqueue(&mut c, &d, Some(&m), &pages, Some(Transport::Ble)).unwrap();
        let job = db::jobs(&c).unwrap().pop().unwrap();
        assert_eq!(
            (job.total, job.machine, job.phase.as_str()),
            (4, Some(m.id), "ready")
        );
        assert_eq!(
            db::machines(&c).unwrap()[0].media,
            Some(media.id.to_string())
        );
        let mut stmt = c
            .prepare("select pixels,preview,level from pages where job=? order by n")
            .unwrap();
        let rows = stmt
            .query_map([id], |r| {
                Ok((
                    r.get::<_, Vec<u8>>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, u8>(2)?,
                ))
            })
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![
                (vec![1], "first".into(), 1),
                (vec![1], "first".into(), 1),
                (vec![2], "second".into(), 5),
                (vec![2], "second".into(), 5)
            ]
        );
    }
}
