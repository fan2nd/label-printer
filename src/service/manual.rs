//! Manual editor jobs keep the exact raster the operator reviewed.
use super::{db, err, Media, Model, Request, Transport};
use db::{Machine, Result};
use dioxus::prelude::*;
use rusqlite::{params, Connection, TransactionBehavior};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use uuid::Uuid;

#[derive(Clone, PartialEq)]
pub struct Draft {
    pub media: Media,
    pub title: String,
    pub records: Vec<String>,
    pub copies: usize,
    pub proof: bool,
    pub turns: u8,
}
#[derive(Clone, PartialEq)]
struct Sheet {
    pixels: Vec<u8>,
    preview: String,
    level: Result<u8>,
}
fn prepare(d: &Draft, m: &Machine, preference: Option<u8>) -> Result<Vec<Sheet>> {
    let profile = if m.model == Model::P2 && preference.unwrap_or(0) == 0 {
        crate::quality::preferred(&m.id, &d.media)?
    } else {
        None
    };
    let density = preference.unwrap_or(if profile.is_some() {
        0
    } else {
        crate::p2::DEFAULT_DENSITY
    });
    d.records
        .iter()
        .map(|svg| {
            let pixels = m.model.rasterize(svg, &d.media)?;
            let level = if m.model != Model::P2 {
                Ok(1)
            } else if density != 0 {
                Ok(density)
            } else {
                profile
                    .as_ref()
                    .ok_or_else(|| "缺少纸材校准记录".into())
                    .and_then(|p| crate::quality::recommend(p, &d.media, &pixels, svg))
            };
            let preview =
                crate::raster::preview_png(&pixels, &d.media, m.model.head_dots().unwrap())?;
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
    m: &Machine,
    sheets: &[Sheet],
    levels: &BTreeMap<usize, u8>,
    transport: Option<Transport>,
) -> Result<String> {
    let tx = c
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(err)?;
    let live = db::machines(&tx)?
        .into_iter()
        .find(|v| v.id == m.id && v.online && !v.ambiguous)
        .ok_or("设备已离线或身份已变，请重新选机")?;
    if live.media != m.media || live.material != m.material {
        return Err("装纸登记已变化，请核对后再确认".into());
    }
    let stock = d.media.id.to_string();
    let material = if live.media.as_ref() != Some(&stock) {
        // The previous roll's material does not identify the replacement.
        tx.execute(
            "update machines set media=?,material='' where id=?",
            params![stock, m.id],
        )
        .map_err(err)?;
        String::new()
    } else {
        live.material
    };
    let id = Uuid::new_v4();
    let r:Request=serde_json::from_value(serde_json::json!({"job_id":id,"device":m.id,"media":stock,"material":material,"title":d.title,"copies":d.copies,"transport":transport})).map_err(err)?;
    db::insert_request(
        &tx,
        &r,
        "手动打印",
        &serde_json::to_string(&r).map_err(err)?,
    )?;
    let id = id.to_string();
    for (i, s) in sheets.iter().enumerate() {
        let level = levels
            .get(&i)
            .copied()
            .map(Ok)
            .unwrap_or_else(|| s.level.clone())?;
        for copy in 0..d.copies {
            tx.execute(
                "insert into pages(job,n,pixels,level,preview) values(?,?,?,?,?)",
                params![id, i * d.copies + copy, s.pixels, level, s.preview],
            )
            .map_err(err)?;
        }
    }
    tx.execute("update jobs set machine=?,planned_media=?,planned_material=?,total=?,phase='ready' where id=?",params![m.id,stock,material,sheets.len()*d.copies,id]).map_err(err)?;
    tx.commit().map_err(err)?;
    Ok(id)
}

fn candidates(mut devices: Vec<Machine>, stock: &Media) -> Vec<Machine> {
    devices.retain(|m| m.online && !m.ambiguous && m.model.supports(stock));
    devices.sort_by_key(|m| m.media.as_deref() != Some(&stock.id.to_string()));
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
    editor_target: String,
    on_close: EventHandler<()>,
    on_submit: EventHandler<String>,
) -> Element {
    let d = use_signal(|| draft.clone());
    let mut devices = use_signal(Vec::<Machine>::new);
    let mut selected = use_signal(String::new);
    let mut touched = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut index = use_signal(|| 0usize);
    let mut transport = use_signal(|| None::<Transport>);
    let mut levels = use_signal(BTreeMap::<usize, u8>::new);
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
                                levels.write().clear();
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
        let preference = snapshot
            .as_ref()
            .filter(|m| m.id == editor_target)
            .map(|_| initial_density);
        async move {
            let machine = snapshot?;
            let id = machine.id.clone();
            let sheets = tokio::task::spawn_blocking(move || prepare(&draft, &machine, preference))
                .await
                .map_err(err)
                .and_then(|r| r)
                .map(Arc::new);
            Some((id, sheets))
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
    let verb = if draft.proof { "试打" } else { "打印" };
    let action = format!("{}{verb} {total} 张", if replace { "已换纸，" } else { "" });
    let read = plan.read();
    let result = read
        .as_ref()
        .and_then(Option::as_ref)
        .filter(|(id, _)| Some(id) == machine.as_ref().map(|m| &m.id))
        .map(|(_, r)| r);
    let pages = result.and_then(|r| r.as_ref().ok()).cloned();
    let ready = pages.as_ref().is_some_and(|p| {
        p.iter()
            .enumerate()
            .all(|(i, s)| s.level.is_ok() || levels.read().contains_key(&i))
    });
    let (w, h) = stock.canvas_size();
    let (vw, vh) = if draft.turns % 2 == 1 { (h, w) } else { (w, h) };
    let transform = match draft.turns {
        1 => format!("translate({h} 0) rotate(90)"),
        2 => format!("translate({w} {h}) rotate(180)"),
        3 => format!("translate(0 {w}) rotate(270)"),
        _ => String::new(),
    };
    rsx! {
        dialog{class:"dialog native-dialog manual-print","aria-label":"手动打印",onmounted:move|e|{let _=e;let _=document::eval("const d=document.querySelector('.manual-print');d.showModal();");},oncancel:move|_|on_close.call(()),
            h2{if draft.proof{"试打当前页"}else{"批量打印"}}
            if list.is_empty(){p{role:"status","正在查找支持 {stock.name} 的打印机…"}}
            else {label{"打印机" select{value:"{selected}",onchange:move|e|{touched.set(true);selected.set(e.value());levels.write().clear();transport.set(None);error.set(String::new());},
                option{value:"",selected:selected().is_empty(),"选择打印机"}
                for m in list.iter(){ {let suffix=if list.iter().filter(|v|v.alias==m.alias).count()>1{format!(" · {}",&m.id[m.id.len().saturating_sub(6)..])}else{String::new()};rsx!{option{value:"{m.id}",selected:selected()==m.id,"{m.alias}{suffix} · {stock_name(m)}"}}} }
            }}}
            if let Some(m)=machine.as_ref(){
                if replace{p{"当前登记　{stock_name(m)}"}p{strong{"请装入　{stock.name}"}}}
                if m.model==Model::P0 {label{"链路" select{value:transport().map(Transport::label).unwrap_or("auto"),onchange:move|e|transport.set(match e.value().as_str(){"USB"=>Some(Transport::Usb),"BLE"=>Some(Transport::Ble),_=>None}),option{value:"auto","自动（优先 USB）"}option{"USB"}option{"BLE"}}}}
            }
            if machine.is_some() && result.is_none(){p{role:"status","正在生成打印点阵…"}}
            if let Some(sheets)=pages.as_ref(){
                svg{class:"manual-proof",view_box:"0 0 {vw} {vh}",role:"img","aria-label":"实际打印点阵", image{href:"{sheets[idx].preview}",width:"{w}",height:"{h}",transform:"{transform}"}}
                if !draft.proof{div{class:"actions",button{disabled:idx==0,onclick:move |_|index.set(idx-1),"上一条"}span{"{idx+1}/{n} 条 × {draft.copies} 份"}button{disabled:idx+1>=n,onclick:move |_|index.set(idx+1),"下一条"}}}
                if let Err(reason)=&sheets[idx].level{label{"本条浓度 · {reason}" select{value:levels.read().get(&idx).copied().unwrap_or(0).to_string(),onchange:move|e|{if let Ok(l @ 1..=15)=e.value().parse::<u8>(){levels.write().insert(idx,l);}else{levels.write().remove(&idx);}},option{value:"0","请选择"}for l in 1..=15{option{value:"{l}","{l}"}}}}}
                if !ready && n>1{ {let missing=sheets.iter().enumerate().filter(|(i,s)|s.level.is_err()&&!levels.read().contains_key(i)).map(|(i,_)|i).collect::<Vec<_>>();let first=missing[0];rsx!{div{class:"actions",button{onclick:move |_|index.set(first),"{missing.len()} 条待选浓度"}if let Some(level)=levels.read().get(&idx).copied(){button{onclick:move |_|{for &i in &missing{levels.write().insert(i,level);}},"应用到其余待选条目"}}}}} }
            }
            if let Some(Err(e))=result{p{role:"alert","{e}"}}
            if !error().is_empty(){p{role:"alert","{error}"}}
            footer{class:"actions",button{onclick:move |_|on_close.call(()),"取消"}button{class:"primary",disabled:!ready||submitted(),onclick:move |_|{
                if *submitted.peek(){return}
                let Some(m)=machine.as_ref() else{return};
                let Some(sheets)=pages.as_ref() else{return};
                submitted.set(true);
                match db::open().and_then(|mut c|enqueue(&mut c,&d.read(),m,sheets,&levels.read(),transport())){
                    Ok(id)=>on_submit.call(id),Err(e)=>{error.set(e);submitted.set(false);}
                }
            },"{action}"}}
        }
    }
}

pub fn progress(id: &str) -> Result<(String, usize, usize, String)> {
    db::open()?
        .query_row(
            "select phase,done,total,reason from jobs where id=?",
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
    fn new_roll_and_exact_reviewed_batch_commit_together() {
        let mut c = Connection::open_in_memory().unwrap();
        db::init(&c).unwrap();
        let media = Media::for_model(Model::P0);
        let mut m = machine(&mut c, "A", &media);
        c.execute("update machines set media=null", []).unwrap();
        let d = Draft {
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
                level: Ok(1),
            },
            Sheet {
                pixels: vec![2],
                preview: "second".into(),
                level: Err("待选".into()),
            },
        ];
        let mut levels = BTreeMap::from([(1, 5)]);
        assert!(enqueue(&mut c, &d, &m, &pages, &levels, None).is_err());
        m.media = None;
        levels.clear();
        assert!(enqueue(&mut c, &d, &m, &pages, &levels, None).is_err());
        assert_eq!(db::jobs(&c).unwrap().len(), 0);
        assert_eq!(db::machines(&c).unwrap()[0].media, None);
        levels.insert(1, 5);
        let id = enqueue(&mut c, &d, &m, &pages, &levels, Some(Transport::Ble)).unwrap();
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
