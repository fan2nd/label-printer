use super::db::Result;
use super::*;
use db::{Job, Machine};
use dioxus::prelude::*;
use rusqlite::params;
fn phase(j: &Job) -> &str {
    match j.phase.as_str() {
        "queued" => "等待设备或装纸",
        "held" => "等待处理",
        "ready" => "已排队",
        "sending" => "发送中",
        "uncertain" => "待核对",
        "finished" => "已结束",
        _ => "等待",
    }
}
fn page_status(job: &Job, page: usize) -> String {
    if let Some(a) = job.attempts.iter().rev().find(|a| a.page == page) {
        return format!("{} · {}", a.link, a.status);
    }
    if matches!(job.phase.as_str(), "queued" | "ready") && !job.reason.is_empty() {
        return job.reason.clone();
    }
    if job.phase == "queued" {
        if let Some(t) = job.request.transport {
            return format!("— · 等待 {} 或装纸", t.label());
        }
    }
    format!("— · {}", phase(job))
}
#[component]
pub fn Center(
    mut open: Signal<bool>,
    on_target: EventHandler<Machine>,
    on_offline: EventHandler<Model>,
    mut notice: Signal<(String, bool)>,
) -> Element {
    let mut machines = use_signal(Vec::<Machine>::new);
    let mut jobs = use_signal(Vec::<Job>::new);
    let mut link = use_signal(String::new);
    use_future(move || async move {
        loop {
            let snapshot = (|| {
                let c = db::open()?;
                Ok::<_, String>((
                    db::machines(&c)?,
                    db::jobs(&c)?,
                    mqtt::read(&c, "mqtt_status")?.unwrap_or_else(|| "未配置".into()),
                ))
            })();
            match snapshot {
                Ok((m, j, s)) => {
                    if *machines.peek() != m {
                        machines.set(m)
                    }
                    if *jobs.peek() != j {
                        jobs.set(j)
                    }
                    if *link.peek() != s {
                        link.set(s)
                    }
                }
                Err(e) => {
                    notice.set((e, true));
                    return;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
        }
    });
    let mut tab = use_signal(|| "设备");
    let mut page = use_signal(|| 0usize);
    let mut selected = use_signal(String::new);
    let mut pending_only = use_signal(|| false);
    let mut stock = use_signal(String::new);
    let mut material = use_signal(String::new);
    let mut alias = use_signal(String::new);
    let mut other = use_signal(String::new);
    let mut edit_job = use_signal(|| None::<Request>);
    let mut index = use_signal(|| 0usize);
    let mut mqtt_config = use_signal(|| mqtt::Broker {
        host: "localhost".into(),
        port: 1883,
        instance: "workshop".into(),
        tls: false,
        username: String::new(),
        password: String::new(),
    });
    let mut diagnose = move |res: Result<()>| {
        if let Err(e) = res {
            notice.set((e, true))
        }
    };
    let list = machines();
    let all_jobs = jobs();
    let pending = all_jobs
        .iter()
        .filter(|j| matches!(j.phase.as_str(), "held" | "uncertain" | "queued"))
        .count();
    let shown: Vec<_> = all_jobs
        .iter()
        .rev()
        .filter(|j| !pending_only() || matches!(j.phase.as_str(), "queued" | "held" | "uncertain"))
        .collect();
    let m = list.iter().find(|m| m.id == selected()).cloned();
    let j = all_jobs.iter().find(|j| j.id == selected()).cloned();
    let stocks = media_list().unwrap_or_default();
    let count = if tab() == "设备" {
        list.len()
    } else {
        shown.len()
    };
    let last = count.saturating_sub(1) / 4;
    let pos = page().min(last);
    let limit = 4;
    let go = move |s: &'static str| {
        tab.set(s);
        page.set(0);
        selected.set(String::new());
        index.set(0)
    };
    let mut go_a = go;
    let mut go_b = go;
    let mut go_c = go;
    if let Some(r) = edit_job() {
        return rsx! {Review{resume:true,initial:r,editable:true,on_close:move |_|edit_job.set(None),on_apply:move |result|match result{Ok(())=>edit_job.set(None),Err(e)=>notice.set((e,true))}}};
    }
    rsx! {section{class:"fleet",
        header{h2{"打印中心"}button{onclick:move |_|open.set(false),"返回编辑器"}}
        nav{button{"aria-pressed":tab()=="设备",onclick:move |_|go_a("设备"),"设备 · {list.len()}"}
            button{"aria-pressed":tab()=="任务",onclick:move |_|{go_b("任务");pending_only.set(pending>0)},"任务 · 待处理 {pending}"}
            button{"aria-pressed":tab()=="MQTT",onclick:move |_|{go_c("MQTT");if let Ok(Some(s))=db::open().and_then(|c|mqtt::read(&c,"broker")){if let Ok(b)=serde_json::from_str(&s){mqtt_config.set(b)}}},"MQTT"}}
        if tab()=="MQTT"{
            p{"MQTT · {link}"}
            label{"服务器" input{value:"{mqtt_config.read().host}",oninput:move|e|mqtt_config.write().host=e.value()}}
            label{"端口" input{type:"number",value:"{mqtt_config.read().port}",onchange:move|e|if let Ok(v)=e.value().parse(){mqtt_config.write().port=v}}}
            label{"实例" input{value:"{mqtt_config.read().instance}",oninput:move|e|mqtt_config.write().instance=e.value()}}
            label{"用户名" input{value:"{mqtt_config.read().username}",oninput:move|e|mqtt_config.write().username=e.value()}}
            label{"密码" input{type:"password",value:"{mqtt_config.read().password}",oninput:move|e|mqtt_config.write().password=e.value()}}
            label{"TLS" input{type:"checkbox",checked:mqtt_config.read().tls,onchange:move|e|mqtt_config.write().tls=e.checked()}}
            button{class:"primary",onclick:move |_|diagnose(db::open().and_then(|c|mqtt::configure(&c,&serde_json::to_string(&*mqtt_config.read()).map_err(err)?))),"保存连接设置"}
        }else{
        div{class:if selected().is_empty(){"fleet-body"}else{"fleet-body has-detail"},
        div{class:"fleet-list",
            if tab()=="设备"{
                if list.is_empty(){p{"正在查找 USB 和蓝牙标签机…"}}
                for machine in list.iter().skip(pos*limit).take(limit).cloned(){
                    {let label=stocks.iter().find(|s|Some(s.id.to_string())==machine.media).map(|s|format!("{} × {} mm",s.width_mm,s.length_mm)).unwrap_or_else(||"待登记".into());
                    let status=if machine.ambiguous{"待确认身份"}else if !machine.online{"离线"}else if machine.usb && machine.ble{"USB、BLE 在线"}else if machine.usb{"USB 在线"}else{"BLE 在线"};
                    let queued=all_jobs.iter().filter(|j|j.phase!="finished"&&(j.machine.as_deref()==Some(&machine.id)||j.request.device.is_some_and(|d|d.to_string()==machine.id))).count();
                    rsx!{button{class:"fleet-row",onclick:move |_|{stock.set(machine.media.clone().unwrap_or_default());material.set(machine.material.clone());alias.set(machine.alias.clone());other.set(String::new());selected.set(machine.id.clone())},
                        strong{"{machine.alias}"}span{"{status} · {label} {machine.material} · {queued} 项"}}}}
                }
                div{class:"actions","离线编辑" for model in [Model::N1,Model::P2,Model::P0]{button{onclick:move |_|on_offline.call(model),"{model.name()}"}}}
            }else{
                label{"只看待处理" input{type:"checkbox",checked:pending_only(),onchange:move|e|{pending_only.set(e.checked());page.set(0)}}}
                if shown.is_empty(){p{"没有任务"}}
                for job in shown.into_iter().skip(pos*limit).take(limit).cloned(){
                    {let title=if job.request.title.is_empty(){job.request.template.as_ref().map(|t|t.name.clone()).unwrap_or_else(||job.id.chars().take(8).collect())}else{job.request.title.clone()};
                    let summary=page_status(&job,job.done.min(job.total.saturating_sub(1))+1);
                    rsx!{button{class:"fleet-row",onclick:move |_|{index.set(job.done.min(job.total.saturating_sub(1)));selected.set(job.id.clone())},strong{"{title}"}span{"{summary} · {job.done}/{job.total}"}}}}
                }
            }
            if last>0{footer{button{disabled:pos==0,onclick:move |_|page.set(pos-1),"上一页"}span{"{pos+1} / {last+1}"}button{disabled:pos==last,onclick:move |_|page.set(pos+1),"下一页"}}}
        }
        if let Some(m)=m{ div{class:"fleet-detail",
            {let id=m.id.clone();let save_id=id.clone();let merge_id=id.clone();let diff_id=id.clone();let related=list.iter().filter(|v|v.model==m.model&&v.id!=id&&v.ambiguous).cloned().collect::<Vec<_>>();
            rsx!{
                {let links=db::open().and_then(|c|{let mut s=c.prepare("select key from endpoints where machine=? and online order by usb desc").map_err(err)?;let ks=s.query_map([&id],|r|r.get::<_,String>(0)).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err)?;Ok(ks)}).unwrap_or_default();let text=links.iter().map(|k|if k.starts_with("ble:"){"蓝牙"}else{"USB"}).collect::<Vec<_>>().join(" · ");rsx!{span{"{m.model.name()}　{text}"}}}
                if let Ok(Some(code))=db::open().and_then(|c|mqtt::read(&c,&format!("rfid:{id}"))){span{"耗材编码　{code}"}}
                label{"工位" input{value:"{alias}",oninput:move|e|alias.set(e.value())}}
                label{"已装纸型" select{value:"{stock}",onchange:move|e|stock.set(e.value()),option{value:"","请选择"}for s in stocks.iter().filter(|s|m.model.offers(s)){option{value:"{s.id}","{s.name}"}}}}
                label{"纸材" input{value:"{material}",oninput:move|e|material.set(e.value())}}
                {let waiting=all_jobs.iter().filter(|j|j.phase=="queued"&&j.request.device.is_none_or(|d|d.to_string()==id)&&j.request.media.is_none_or(|v|v.to_string()==stock())&&(j.request.material.is_empty()||j.request.material==material())).count();rsx!{span{"匹配的等待任务 · {waiting}"}}}
                div{class:"actions",button{onclick:move |_|{let r=(||{let c=db::open()?;set_stock(&c,&save_id,stock().parse().map_err(|_|"请选择纸型")?,&material())?;c.execute("update machines set alias=? where id=?",params![alias(),save_id]).map_err(err)?;Ok(())})();if r.is_ok(){selected.set(String::new())}diagnose(r)},"保存装纸"}
                button{class:"primary",disabled:!m.online||m.ambiguous,onclick:move |_|on_target.call(m.clone()),"设为编辑器目标"}}
                if !related.is_empty(){
                    label{"核对设备" select{value:"{other}",onchange:move|e|other.set(e.value()),option{value:"","选择另一接口"}for m in related{option{value:"{m.id}","{m.alias} · {m.id}"}}}}
                    div{class:"actions",button{disabled:other().is_empty(),onclick:move |_|diagnose(db::open().and_then(|mut c|db::resolve(&mut c,&merge_id,Some(&other())))),"同一台，合并"}button{disabled:other().is_empty(),onclick:move |_|diagnose(db::open().and_then(|c|db::separate(&c,&diff_id,&other()))),"不同设备"}}
                }
            }}
        }}else if let Some(j)=j{ div{class:"fleet-detail",
            {let id=j.id.clone();let current=index().min(j.total.saturating_sub(1));
            let img={db::open().ok().and_then(|c|c.query_row("select preview from pages where job=?1 and n=?2 % (select count(*) from pages where job=?1)",params![id,current],|r|r.get::<_,String>(0)).ok())};
            let model=list.iter().find(|m|Some(&m.id)==j.machine.as_ref()).map(|m|m.model).or(j.request.model);
            let img=img.and_then(|url|match model {Some(m)=>crate::raster::reading_preview(url,m).ok(),None=>Some((url,"←"))});
            let n=j.total; let summary=page_status(&j,current+1); let requested=j.request.transport.map(Transport::label).unwrap_or("自动");
            let resolve=move |act:&str|diagnose(db::open().and_then(|mut c|db::resume_page(&mut c,&id,act,Some(current+1))));
            let mut next=resolve.clone();let mut retry=resolve;
            rsx!{
                p{"{phase(&j)} · {j.done}/{j.total}　{j.reason}"}
                span{"派单 {requested} · 第 {current+1} 张　{summary}"}
                {let device=j.machine.clone().or_else(||j.request.device.map(|id|id.to_string()));let target=device.as_ref().and_then(|id|list.iter().find(|m|&m.id==id)).map(|m|m.alias.clone()).or(device).unwrap_or_else(||"按装纸选机".into());let paper=stocks.iter().find(|s|Some(s.id)==j.request.media).map(|s|s.name.as_str()).unwrap_or("");rsx!{span{"{j.source} · {target}　{paper} {j.request.material}"}}}
                if j.attempts.iter().filter(|a|a.page==current+1).count()>1 {
                    select{"aria-label":"本张发送记录",for a in j.attempts.iter().filter(|a|a.page==current+1).rev(){option{"{a.link} · {a.status} · {a.token:04X}"}}}
                }
                if let Some((img,arrow))=img{span{"出纸 {arrow}"} img{class:"fleet-preview",src:img,alt:"打印点阵预览"}}
                if n>0{div{class:"actions",button{disabled:index()==0,onclick:move |_|index.set(index()-1),"上一张"}span{"{index()+1} / {n}"}button{disabled:index()+1>=n,onclick:move |_|index.set(index()+1),"下一张"}}}
                if j.phase=="uncertain" && current==j.done{div{class:"actions",button{onclick:move |_|next("printed"),"第 {j.done+1} 张已出，继续"}button{onclick:move |_|retry("reprint"),"补打第 {j.done+1} 张后继续"}}}
                if j.phase=="held"{
                    HeldActions{key:"{j.id}",job:j.clone(),machines:list.clone(),on_edit:move|r|edit_job.set(Some(r)),on_result:move|r|diagnose(r)}

                }
            }}
        }
        }}}
        if !selected().is_empty(){button{onclick:move |_|{selected.set(String::new());index.set(0)},"返回列表"}}
    }}
}
#[component]
fn HeldActions(
    job: Job,
    machines: Vec<Machine>,
    on_edit: EventHandler<Request>,
    on_result: EventHandler<Result<()>>,
) -> Element {
    let mut selected = use_signal(String::new);
    let mut request = job.request.clone();
    if request.device.is_none() {
        request.device = job.machine.as_ref().and_then(|id| id.parse().ok());
    }
    let choices = if request.device.is_none() && request.model.is_some() {
        match db::open().and_then(|c| db::online_targets(&c, &machines, &request, None)) {
            Ok(targets) => targets
                .into_iter()
                .filter(|m| m.matches_stock(&request))
                .collect::<Vec<_>>(),
            Err(e) => return rsx! {span{role:"status","{e}"}},
        }
    } else {
        Vec::new()
    };
    let selected_id = selected();
    let choose_device = choices.len() > 1 || !selected_id.is_empty();
    let picked = choices.iter().find(|m| m.id == selected_id);
    if let Some(m) = picked {
        request.device = m.id.parse().ok();
    }
    let disabled = choose_device && picked.is_none();
    let action = picked.map_or_else(|| "retry".to_owned(), |m| format!("device={}", m.id));
    let label = if job.total > 0 {
        "按原稿继续"
    } else {
        "重新排队"
    };
    let id = job.id.clone();
    rsx! {
        if choose_device {
            label{"打印设备" select{value:"{selected}",onchange:move|e|selected.set(e.value()),
                option{value:"","请选择设备"}
                for m in choices { option{value:"{m.id}","{m.alias} · {m.id.chars().take(8).collect::<String>()}"} }
            }}
        }
        div{class:"actions",
            button{disabled,onclick:move |_|on_result.call(db::open().and_then(|mut c|db::resume_page(&mut c,&id,&action,Some(job.done+1)))), "{label}"}
            if job.may_relayout() {
                button{disabled,onclick:move |_|on_edit.call(request.clone()),"修改本次内容与排版"}
            }
        }
    }
}

fn field_breaks_mut<'a>(r: &'a mut Request, key: &str) -> &'a mut crate::breaks::Breaks {
    if let Some(f) = r
        .template
        .as_mut()
        .and_then(|t| t.elements.iter_mut().find(|f| f.id.to_string() == key))
    {
        &mut f.breaks
    } else {
        &mut r.breaks
    }
}
#[component]
pub fn Review(
    initial: Request,
    on_close: EventHandler<()>,
    on_apply: EventHandler<Result<()>>,
    #[props(default)] resume: bool,
    editable: bool,
) -> Element {
    let mut draft = use_signal(|| initial.clone());
    let mut page = use_signal(|| 0usize);
    let mut details = use_signal(|| false);
    let mut editing = use_signal(|| None::<(String, String, Option<Vec<usize>>)>);
    let mut field = use_signal(String::new);
    let plan = use_memo(move || db::open().and_then(|c| preview(&c, &draft())));
    let r = draft();
    let key = field();
    let value = if key.is_empty() {
        r.title.clone()
    } else {
        r.fields.get(&key).cloned().unwrap_or_default()
    };
    let result = plan.read();
    let area_media = result
        .as_ref()
        .ok()
        .map(|(m, model, _)| (m.clone(), *model))
        .or_else(|| {
            r.template
                .as_ref()
                .map(|t| t.media.clone())
                .or_else(|| {
                    media_list()
                        .ok()?
                        .into_iter()
                        .find(|m| Some(m.id) == r.media)
                })
                .and_then(|m| {
                    r.model
                        .or_else(|| {
                            crate::core::builtin_media()
                                .iter()
                                .find(|(_, s, _)| s.id == m.id)
                                .map(|v| v.0)
                        })
                        .map(|model| (m, model))
                })
        });
    let mut begin = move |key: String, value: String| {
        if editing
            .peek()
            .as_ref()
            .is_some_and(|(k, v, _)| k == &key && v == &value)
        {
            return;
        }
        let previous = field_breaks_mut(&mut draft(), &key).get(&value).cloned();
        editing.set(Some((key, value, previous)));
    };
    rsx! {section{class:"fleet",
        header{h2{"自动排版预览"}button{onclick:move |_|on_close.call(()),"返回"}}
        if let Some((m,model))=area_media {div{class:"actions",
            span{"{m.width_mm} × {m.length_mm} mm · 出纸 {crate::stock::feed_arrow(model.reading_turns(m.canvas_size()))}"}
            crate::ui::layout_controls::AreaPicker{media:m,model,area:r.area.or_else(||r.template.as_ref().map(|t|t.area)).unwrap_or_default(),on_change:move|a|{draft.write().area=Some(a);page.set(0);}}
        }}
        if editable{
            label{"修改本次内容" select{value:"{key}",onchange:move|e|field.set(e.value()),option{value:"","标题"}for name in r.fields.keys(){option{value:"{name}","{name}"}}}}
            input{"aria-label":"字段内容",value:"{value}",oninput:move|e|{let k=field();if k.is_empty(){draft.write().title=e.value()}else{draft.write().fields.insert(k,e.value());}page.set(0)}}
        }
        div{class:"actions",label{"链路" select{value:r.transport.map(Transport::label).unwrap_or("auto"),onchange:move|e|draft.write().transport=match e.value().as_str(){"USB"=>Some(Transport::Usb),"BLE"=>Some(Transport::Ble),_=>None},option{value:"auto","自动（优先 USB）"}option{value:"USB","USB"}option{value:"BLE","BLE"}}}label{"允许拆张" input{type:"checkbox",checked:r.allow_split,onchange:move|e|{draft.write().allow_split=e.checked();page.set(0)}}}
            label{"浓度" select{value:r.density.unwrap_or(0).to_string(),onchange:move|e|draft.write().density=e.value().parse::<u8>().ok().filter(|v|*v>0),option{value:"0","随设备"}for n in 1..=15{option{value:"{n}","{n}"}}}}}
        if let Some((key,value,previous))=editing(){
            {let summary=result.as_ref().ok().and_then(|(_,_,pages)|pages.get(page()).and_then(|p|p.parts.iter().find(|part|part.key==key && part.value==value))).map(|p|format!("{} 行 · {} 点",p.lines.len(),p.font_size)).unwrap_or_default();
            let current=crate::breaks::allowed(field_breaks_mut(&mut draft(),&key),&value);
            let key2=key.clone();let value2=value.clone();
            rsx!{crate::ui::layout_controls::BreakEditor{key:"{key}:{value}",value:value.clone(),current,summary,
                on_change:move|v|{field_breaks_mut(&mut draft.write(),&key2).insert(value2.clone(),v);},
                on_cancel:move |_|{let mut req=draft.write();let b=field_breaks_mut(&mut req,&key);if let Some(v)=&previous{b.insert(value.clone(),v.clone());}else{b.remove(&value);}editing.set(None);},on_done:move |_|editing.set(None)}}
            }
        }
        match &*result{
            Ok((media,model,pages))=>{let n=pages.len();let i=page().min(n-1);let p=&pages[i];
            let (w,h)=media.canvas_size();let (vw,vh)=if model.reading_turns((w,h))%2==1{(h,w)}else{(w,h)};
            rsx!{svg{class:"fleet-preview",view_box:"0 0 {vw} {vh}",role:"group","aria-label":"当前物理页打印点阵",
                image{href:"{p.preview}",width:"{vw}",height:"{vh}"}
                if let Ok(rect)=r.print_area().reading_rect(media,*model){
                    rect{class:"area-outline",x:"{rect.x}",y:"{rect.y}",width:"{rect.w}",height:"{rect.h}"}}
                for part in &p.parts {for &[x,y,w,h] in &part.rects{
                    {let key=part.key.clone();let text=part.value.clone();
                     rsx!{rect{class:"break-hit",x:"{x}",y:"{y}",width:"{w}",height:"{h}",role:"button",tabindex:"0","aria-label":"编辑 {text} 的断点",
                         onclick:{let key=key.clone();let text=text.clone();move |_|begin(key.clone(),text.clone())},
                         onkeydown:move |e|if e.key()==Key::Enter || e.key()==Key::Character(" ".into()){begin(key.clone(),text.clone())}
                     }}}
                }
                if editing().as_ref().is_some_and(|(k,v,_)|*k==part.key && *v==part.value){
                    {let key=part.key.clone();let value=part.value.clone();let points=crate::breaks::allowed(field_breaks_mut(&mut draft(),&key),&value);
                     let font=r.template.as_ref().and_then(|t|t.elements.iter().find(|f|f.id.to_string()==key)).and_then(|f|f.font_family.clone());
                     let rects=part.rects.iter().map(|r|r.map(i64::from)).collect();
                     rsx!{crate::ui::layout_controls::DotGaps{value:value.clone(),lines:part.lines.clone(),rects,rotation:part.rotation,size:part.font_size,font,points:points.clone(),
                         on_toggle:move|i|{field_breaks_mut(&mut draft.write(),&key).insert(value.clone(),crate::ui::layout_controls::toggle_point(points.clone(),i));}
                     }}}
                }
                }
            }
                div{class:"actions",button{disabled:i==0,onclick:move |_|page.set(i-1),"上一张"}span{"{i+1} / {n}"}button{disabled:i+1>=n,onclick:move |_|page.set(i+1),"下一张"}button{onclick:move |_|details.toggle(),"字号与换行"}}
                if details(){select{"aria-label":"各行实际字号",for line in p.changes.split("　"){option{"{line}"}}}}
                footer{button{class:"primary",onclick:move |_|{let result=match &*plan.read(){Ok((media,model,pages))=>db::open().and_then(|mut c|freeze_review(&mut c,&draft(),media,*model,pages,resume)),Err(e)=>Err(e.clone())};on_apply.call(result)},"按预览打印 · {n*r.copies} 张"}}
            }},
            Err(e)=>rsx!{p{role:"status","{e}"}if editing().is_none() && !value.trim().is_empty() && (key.is_empty() || crate::text_layout::is_part_key(&key)){
                button{onclick:move |_|begin(key.clone(),value.clone()),"调整断点"}
            } }
        }
    }}
}
