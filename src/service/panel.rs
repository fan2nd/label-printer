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
        let id = r.job_id.to_string();
        return rsx! {Review{initial:r,editable:true,on_close:move |_|edit_job.set(None),on_apply:move |r|match apply(&id,&r){Ok(())=>edit_job.set(None),Err(e)=>notice.set((e,true))}}};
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
                    button{onclick:move |_|{let mut r=j.request.clone();if r.device.is_none(){r.device=j.machine.as_deref().and_then(|id|id.parse().ok())}edit_job.set(Some(r))},"修改本次内容与排版"}

                }
            }}
        }
        }}}
        if !selected().is_empty(){button{onclick:move |_|{selected.set(String::new());index.set(0)},"返回列表"}}
    }}
}
fn apply(id: &str, r: &Request) -> Result<()> {
    let c = db::open()?;
    let n = c
        .execute(
            "update jobs set request=?,phase='queued',reason='' where id=? and phase='held'",
            params![serde_json::to_string(r).map_err(err)?, id],
        )
        .map_err(err)?;
    if n == 0 {
        return Err("任务状态已更新".into());
    }
    Ok(())
}

#[component]
pub fn Review(
    initial: Request,
    on_close: EventHandler<()>,
    on_apply: EventHandler<Request>,
    editable: bool,
) -> Element {
    let mut draft = use_signal(|| initial.clone());
    let mut page = use_signal(|| 0usize);
    let mut details = use_signal(|| false);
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
    rsx! {section{class:"fleet",
        header{h2{"自动排版预览"}button{onclick:move |_|on_close.call(()),"返回"}}
        if let Ok((m,model,_))=&*result{span{"{m.width_mm} × {m.length_mm} mm · 出纸 {crate::stock::feed_arrow(model.reading_turns(m.canvas_size()))}"}}
        if editable{
            label{"修改本次内容" select{value:"{key}",onchange:move|e|field.set(e.value()),option{value:"","标题"}for name in r.fields.keys(){option{value:"{name}","{name}"}}}}
            input{"aria-label":"字段内容",value:"{value}",oninput:move|e|{if key.is_empty(){draft.write().title=e.value()}else{draft.write().fields.insert(key.clone(),e.value());}page.set(0)}}
        }
        div{class:"actions",label{"链路" select{value:r.transport.map(Transport::label).unwrap_or("auto"),onchange:move|e|draft.write().transport=match e.value().as_str(){"USB"=>Some(Transport::Usb),"BLE"=>Some(Transport::Ble),_=>None},option{value:"auto","自动（优先 USB）"}option{value:"USB","USB"}option{value:"BLE","BLE"}}}label{"允许拆张" input{type:"checkbox",checked:r.allow_split,onchange:move|e|{draft.write().allow_split=e.checked();page.set(0)}}}
            label{"浓度" select{value:r.density.unwrap_or(0).to_string(),onchange:move|e|draft.write().density=e.value().parse::<u8>().ok().filter(|v|*v>0),option{value:"0","随设备"}for n in 1..=15{option{value:"{n}","{n}"}}}}}
        match &*result{
            Ok((_,_,pages))=>{let n=pages.len();let i=page().min(n-1);let p=&pages[i];
            rsx!{img{class:"fleet-preview",src:"{p.preview}",alt:"当前物理页打印点阵"}
                div{class:"actions",button{disabled:i==0,onclick:move |_|page.set(i-1),"上一张"}span{"{i+1} / {n}"}button{disabled:i+1>=n,onclick:move |_|page.set(i+1),"下一张"}button{onclick:move |_|details.toggle(),"字号与换行"}}
                if details(){select{"aria-label":"各行实际字号",for line in p.changes.split("　"){option{"{line}"}}}}
                footer{button{class:"primary",disabled:r.device.is_none()&&r.material.trim().is_empty(),onclick:move |_|on_apply.call(draft()),"按预览打印 · {n*r.copies} 张"}}
            }},
            Err(e)=>rsx!{p{role:"status","{e}"}}
        }
    }}
}
