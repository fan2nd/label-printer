use super::db::Result;
use super::*;
use db::{Job, Machine};
use dioxus::prelude::*;
use rusqlite::params;
fn matches_filter(filter: &str, phase: &str) -> bool {
    match filter {
        "all" => true,
        "pending" => matches!(phase, "queued" | "held" | "uncertain"),
        selected => selected == phase,
    }
}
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
    on_connect: EventHandler<()>,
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
    let mut filter = use_signal(|| "all".to_string());
    let mut stock = use_signal(String::new);
    let mut material = use_signal(String::new);
    let mut alias = use_signal(String::new);
    let mut other = use_signal(String::new);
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
        .filter(|j| matches_filter("pending", &j.phase))
        .count();
    let shown: Vec<_> = all_jobs
        .iter()
        .rev()
        .filter(|j| matches_filter(&filter.read(), &j.phase))
        .collect();
    let m = list.iter().find(|m| m.id == selected()).cloned();
    let j = shown
        .iter()
        .find(|j| j.id == selected())
        .map(|j| (**j).clone());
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
    rsx! {section{class:"fleet",
        header{class:"device-header",h2{"打印中心"}HeaderActions{destination:"编辑器",on_connect,on_switch:move |_|open.set(false)}}
        nav{button{"aria-pressed":tab()=="设备",onclick:move |_|go_a("设备"),"设备 · {list.len()}"}
            button{"aria-pressed":tab()=="任务",onclick:move |_|go_b("任务"),"任务 · 待处理 {pending}"}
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
                div{class:"actions","离线编辑" for model in [Model::P2,Model::P0]{button{onclick:move |_|on_offline.call(model),"{model.name()}"}}}
            }else{
                label{"状态" select{value:"{filter}",onchange:move|e|{filter.set(e.value());page.set(0);selected.set(String::new())},
                    for (key,name) in [("all","全部"),("pending","待处理"),("queued","等待设备或装纸"),("held","等待处理"),("ready","已排队"),("sending","发送中"),("uncertain","待核对"),("finished","已结束")]{option{value:key,"{name}"}}
                }}
                if shown.is_empty(){if filter()=="all"{p{"没有任务"}}else{p{"没有符合条件的任务"} button{onclick:move |_|{filter.set("all".into());page.set(0);selected.set(String::new())},"查看全部"}}}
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
                if j.phase=="held" && j.reason!=MISSING_ARTWORK{
                    HeldActions{key:"{j.id}",job:j.clone(),machines:list.clone(),on_result:move|r|diagnose(r)}

                }
            }}
        }
        }}}
        if !selected().is_empty(){button{onclick:move |_|{selected.set(String::new());index.set(0)},"返回列表"}}
    }}
}
#[component]
fn HeldActions(job: Job, machines: Vec<Machine>, on_result: EventHandler<Result<()>>) -> Element {
    let mut selected = use_signal(String::new);
    let mut request = job.request.clone();
    if request.device.is_none() {
        request.device = job.machine.as_ref().and_then(|id| id.parse().ok());
    }
    let choices = if request.device.is_none() && request.model.is_some() {
        db::online_targets(&machines, &request, None)
            .into_iter()
            .filter(|m| m.matches_stock(&request))
            .collect::<Vec<_>>()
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

        }
    }
}

#[component]
pub fn HeaderActions(
    destination: &'static str,
    #[props(default)] disabled: bool,
    on_connect: EventHandler<()>,
    on_switch: EventHandler<()>,
) -> Element {
    rsx! {div {class:"header-actions",
        button {r#type:"button",disabled,onclick:move |_|on_connect.call(()),"连接设备"}
        button {r#type:"button",disabled,onclick:move |_|on_switch.call(()),"{destination}"}
    }}
}
#[component]
pub fn ConnectDevices(on_close: EventHandler<()>) -> Element {
    let mut usb = use_signal(|| true);
    let mut page = use_signal(|| 0usize);
    let mut rows = use_signal(Vec::<(String, String, String, String)>::new);
    let mut error = use_signal(String::new);
    use_future(move || async move {
        loop {
            let result=db::open().and_then(|c|{
                let mut q=c.prepare("select d.key,d.name,case when d.state='online' and coalesce(e.online,0)=0 then 'failed' else d.state end,d.reason from discovered d left join endpoints e on e.key=d.key where d.usb=? order by d.name,d.key").map_err(err)?;
                let result=q.query_map([*usb.peek()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(err);
                result
            });
            match result {
                Ok(v) => {
                    if *rows.peek() != v {
                        rows.set(v)
                    }
                }
                Err(e) => error.set(e),
            }
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
    });
    let list = rows();
    let last = list.len().saturating_sub(1) / 4;
    let pos = page().min(last);
    let link = if usb() { "USB" } else { "BLE" };
    rsx! {dialog{id:"connect-devices",class:"dialog native-dialog","aria-label":"连接设备",
        onmounted:move |_|{let _=document::eval("document.getElementById('connect-devices').showModal()");},
        oncancel:move |_|on_close.call(()),
        h2{"连接设备"}
        nav{class:"actions",for (value,name) in [(true,"USB"),(false,"BLE")]{
            button{"aria-pressed":usb()==value,onclick:move |_|{if usb()!=value{usb.set(value);rows.set(vec![]);page.set(0);error.set(String::new());}}, "{name}"}
        }}
        if list.is_empty(){p{"正在查找 {link} 标签机…"}}
        for (key,name,state,reason) in list.into_iter().skip(4*pos).take(4){
            {let busy=matches!(state.as_str(),"online"|"requested"|"connecting");
             let caption=match state.as_str(){"online"=>"已连接","connecting"|"requested"=>"连接中…","failed"=>"重连",_=>"连接"};
             rsx!{div{key:"{key}",class:"connection-row",
                div{strong{"{name} · {link}"} small{title:"{key}","{key}"}}
                button{disabled:busy,onclick:move |_|{
                    if let Err(e)=db::open().and_then(|c|c.execute("update discovered set state='requested',reason='' where key=? and state in ('available','failed','online')",[&key]).map_err(err)){error.set(e)}
                },"{caption}"}
                if state=="failed" && !reason.is_empty(){span{class:"error",role:"status","{reason}"}}
             }}}
        }
        if last>0{div{class:"actions",button{disabled:pos==0,onclick:move |_|page.set(pos-1),"上一页"}span{"{pos+1}/{last+1}"}button{disabled:pos==last,onclick:move |_|page.set(pos+1),"下一页"}}}
        if !error.read().is_empty(){p{class:"error",role:"status","{error}"}}
        footer{class:"actions",button{onclick:move |_|on_close.call(()),"关闭"}}
    }}
}

#[cfg(test)]
mod filter_tests {
    use super::matches_filter;
    #[test]
    fn resuming_a_held_job_removes_it_from_pending_but_keeps_it_in_all() {
        assert!(matches_filter("pending", "held"));
        assert!(!matches_filter("pending", "ready"));
        assert!(matches_filter("ready", "ready") && matches_filter("all", "ready"));
        assert!(matches_filter("pending", "uncertain") && !matches_filter("held", "uncertain"));
    }
}
