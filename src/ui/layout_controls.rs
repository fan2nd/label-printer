use crate::area::{Edge, PrintArea};
use crate::core::Media;
use crate::stock::Model;
use dioxus::prelude::*;

fn edge_name(edge: Edge) -> &'static str {
    match edge {
        Edge::Left => "左侧",
        Edge::Right => "右侧",
        Edge::Top => "上侧",
        Edge::Bottom => "下侧",
    }
}

fn area_name(area: PrintArea) -> String {
    match area {
        PrintArea::Full => "范围 · 整张".into(),
        PrintArea::Edge { edge, mm } => format!("{} {mm} mm", edge_name(edge)),
        PrintArea::Rect {
            width_mm,
            height_mm,
            ..
        } => format!("范围 {width_mm} × {height_mm}"),
    }
}

#[derive(Clone, PartialEq)]
struct AreaForm {
    mode: String,
    numbers: [String; 4],
}
impl AreaForm {
    fn from_area(area: PrintArea, full: [f64; 2]) -> Self {
        let (mode, numbers) = match area {
            PrintArea::Full => ("整张", [0., 0., full[0], full[1]]),
            PrintArea::Edge { edge, mm } => (edge_name(edge), [0., 0., mm, full[1]]),
            PrintArea::Rect {
                x_mm,
                y_mm,
                width_mm,
                height_mm,
            } => ("自定义", [x_mm, y_mm, width_mm, height_mm]),
        };
        Self {
            mode: mode.into(),
            numbers: numbers.map(|n| n.to_string()),
        }
    }
    fn value(&self) -> Result<PrintArea, String> {
        let num = |i: usize| {
            self.numbers[i]
                .parse::<f64>()
                .map_err(|_| "请输入毫米数".to_string())
        };
        Ok(match self.mode.as_str() {
            "整张" => PrintArea::Full,
            "自定义" => PrintArea::Rect {
                x_mm: num(0)?,
                y_mm: num(1)?,
                width_mm: num(2)?,
                height_mm: num(3)?,
            },
            m => PrintArea::Edge {
                edge: match m {
                    "左侧" => Edge::Left,
                    "右侧" => Edge::Right,
                    "上侧" => Edge::Top,
                    _ => Edge::Bottom,
                },
                mm: num(2)?,
            },
        })
    }
}

#[component]
pub fn AreaPicker(
    area: PrintArea,
    media: Media,
    model: Model,
    on_change: EventHandler<PrintArea>,
) -> Element {
    let mut open = use_signal(|| false);
    let mut original = use_signal(|| area);
    let mut form = use_signal(|| AreaForm::from_area(area, [1., 1.]));
    let turns = model.reading_turns(media.canvas_size());
    let full = if turns % 2 == 1 {
        [media.width_mm as f64, media.length_mm as f64]
    } else {
        [media.length_mm as f64, media.width_mm as f64]
    };
    let valid = |f: &AreaForm| -> Result<PrintArea, String> {
        let a = f.value()?;
        a.paper_rect(&media, model)?;
        Ok(a)
    };
    let err = valid(&form.read()).err();
    let apply = move |f: AreaForm| {
        if let Ok(a) = f.value() {
            if a.paper_rect(&media, model).is_ok() {
                on_change.call(a);
            }
        }
        form.set(f);
    };
    let mut apply_mode = apply.clone();
    rsx! {div{class:"layout-picker",
        button{type:"button","aria-label":"设置打印范围","aria-expanded":open(),onclick:move |_|{
            if open(){return}
            original.set(area);form.set(AreaForm::from_area(area,full));open.set(true);
        },"{area_name(area)}"}
        if open(){
            section{class:"layout-popover",role:"group","aria-label":"编辑打印范围",
                label{"打印范围" select{value:"{form.read().mode}",onchange:move|e|{
                    let mut f=form(); f.mode=e.value();
                    if let "左侧"|"右侧"|"上侧"|"下侧"=f.mode.as_str(){
                        let span=if matches!(f.mode.as_str(),"左侧"|"右侧"){full[0]}else{full[1]};
                        let mm=f.numbers[2].parse::<f64>().unwrap_or(span).min(span);
                        f.numbers[2]=mm.to_string();
                    }
                    apply_mode(f);
                },for mode in ["整张","左侧","右侧","上侧","下侧","自定义"]{option{value:mode,"{mode}"}}}}
                div{class:"range-numbers",
                    for (i,label) in ["距左","距上","宽","高"].into_iter().enumerate().filter(|(i,_)|form.read().mode=="自定义" || (form.read().mode!="整张" && *i==2)){
                        {let mut update=apply.clone();let caption=if i==2 && matches!(form.read().mode.as_str(),"上侧"|"下侧"){"高"}else{label};
                        rsx!{label{"{caption} (mm)" input{type:"number", step:"any",value:"{form.read().numbers[i]}",oninput:move|e|{
                            let mut f=form();f.numbers[i]=e.value();update(f);
                        }}}}}
                    }
                }
                if let Some(message)=err.as_ref(){span{class:"error",role:"status","{message}"}}
                div{class:"actions",
                    button{type:"button",onclick:move |_|{on_change.call(original());open.set(false);},"取消"}
                    button{type:"button",class:"primary",disabled:err.is_some(),onclick:move |_|open.set(false),"完成"}
                }
            }
        }
    }}
}

#[component]
pub fn BreakEditor(
    value: String,
    current: Vec<usize>,
    summary: String,
    on_change: EventHandler<Vec<usize>>,
    on_cancel: EventHandler<()>,
    on_done: EventHandler<()>,
) -> Element {
    let mut remember = use_signal(|| false);
    let mut error = use_signal(String::new);
    let mut offset = use_signal(|| 0usize);
    let chars = value.chars().collect::<Vec<_>>();
    let len = chars.len();
    let start = offset();
    let pages = len.div_ceil(16);
    rsx! {section{class:"break-editor",role:"group","aria-label":"编辑料号断点",
        div{class:"break-title",strong{"料号断点"} span{class:"muted","{summary}"}}
        div{class:"break-letters",for (i,c) in chars.into_iter().enumerate().skip(start).take(16){
            span {"{c}"}
            if i+1<len {
                {let points=current.clone();let mark=current.contains(&(i+1));
                rsx!{button{type:"button",class:"break-gap","aria-label":"第 {i+1} 字后允许换行","aria-pressed":mark,
                    onclick:move |_|{on_change.call(toggle_point(points.clone(),i+1));},
                    if mark{"│"}else{"·"}
                }}}
            }
        }}
        if pages>1{div{class:"actions",button{type:"button",disabled:start==0,onclick:move |_|offset.set(start.saturating_sub(16)),"前段"}
            span{"{start/16+1} / {pages}"}button{type:"button",disabled:start+16>=len,onclick:move |_|offset.set(start+16),"后段"}}}
        if !error().is_empty(){span{class:"error",role:"alert","{error}"}}
        div{class:"break-footer",label{input{type:"checkbox",checked:remember(),onchange:move|e|remember.set(e.checked())}"记住此料号"}
            button{type:"button",onclick:move |_|on_cancel.call(()),"取消"}button{type:"button",class:"primary",onclick:move |_|{
                if remember(){if let Err(e)=crate::breaks::remember(&value,&current){error.set(e);return;}}
                on_done.call(());
            },"完成"}}
    }}
}

pub fn toggle_point(mut points: Vec<usize>, index: usize) -> Vec<usize> {
    match points.binary_search(&index) {
        Ok(i) => {
            points.remove(i);
        }
        Err(i) => points.insert(i, index),
    }
    points
}

/// Per-line hit areas use raster coordinates so they follow the element and paper rotations.
#[component]
pub fn DotGaps(
    value: String,
    lines: Vec<String>,
    rects: Vec<[i64; 4]>,
    rotation: u16,
    size: u32,
    font: Option<String>,
    points: Vec<usize>,
    on_toggle: EventHandler<usize>,
) -> Element {
    let mut consumed = 0;
    let mut targets = Vec::new();
    for (line, [x, y, w, h]) in lines.iter().zip(rects) {
        let Some(byte) = value[consumed..].find(line).map(|i| consumed + i) else {
            continue;
        };
        let base = value[..byte].chars().count();
        consumed = byte + line.len();
        let Ok(stops) = crate::core::text_carets(line, size, font.as_deref()) else {
            continue;
        };
        for (j, &t) in stops.iter().enumerate().skip(1) {
            if j + 1 == stops.len() && consumed == value.len() {
                continue;
            }
            let lo = (t + stops[j - 1]) * 0.5;
            let hi = stops.get(j + 1).map_or(1., |n| (t + n) * 0.5);
            let (x, y, w, h) = (x as f64, y as f64, w as f64, h as f64);
            let (bx, by, bw, bh, x1, y1, x2, y2) = match rotation {
                90 => (
                    x,
                    y + h * lo,
                    w,
                    h * (hi - lo),
                    x,
                    y + h * t,
                    x + w,
                    y + h * t,
                ),
                180 => (
                    x + w * (1. - hi),
                    y,
                    w * (hi - lo),
                    h,
                    x + w * (1. - t),
                    y,
                    x + w * (1. - t),
                    y + h,
                ),
                270 => (
                    x,
                    y + h * (1. - hi),
                    w,
                    h * (hi - lo),
                    x,
                    y + h * (1. - t),
                    x + w,
                    y + h * (1. - t),
                ),
                _ => (
                    x + w * lo,
                    y,
                    w * (hi - lo),
                    h,
                    x + w * t,
                    y,
                    x + w * t,
                    y + h,
                ),
            };
            targets.push((base + j, bx, by, bw, bh, x1, y1, x2, y2));
        }
    }
    rsx! {g{for (i,x,y,w,h,x1,y1,x2,y2) in targets{
        rect{class:"dot-gap",x:"{x}",y:"{y}",width:"{w}",height:"{h}",role:"button",tabindex:"0","aria-label":"点阵第 {i} 字后允许换行","aria-pressed":points.contains(&i),
            onclick:move|e|{e.stop_propagation();on_toggle.call(i)},
            onkeydown:move|e|if e.key()==Key::Enter || e.key()==Key::Character(" ".into()){e.prevent_default();on_toggle.call(i)}}
        if points.contains(&i){line{class:"gap-mark",x1:"{x1}",y1:"{y1}",x2:"{x2}",y2:"{y2}"}}
    }}}
}
