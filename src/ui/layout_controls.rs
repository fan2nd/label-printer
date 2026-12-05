use crate::area::{Edge, PrintArea};
use crate::core::{Media, PrintedLine};
use crate::stock::Model;
use dioxus::prelude::*;

// Millimetres in the stock's upright reading orientation: left, right, top, bottom.
fn margins(area: PrintArea, [w, h]: [f64; 2]) -> [f64; 4] {
    match area {
        PrintArea::Full => [0.; 4],
        PrintArea::Edge { edge, mm } => match edge {
            Edge::Left => [0., (w - mm).max(0.), 0., 0.],
            Edge::Right => [(w - mm).max(0.), 0., 0., 0.],
            Edge::Top => [0., 0., 0., (h - mm).max(0.)],
            Edge::Bottom => [0., 0., (h - mm).max(0.), 0.],
        },
        PrintArea::Rect {
            x_mm,
            y_mm,
            width_mm,
            height_mm,
        } => [
            x_mm.clamp(0., w),
            (w - x_mm - width_mm).clamp(0., w),
            y_mm.clamp(0., h),
            (h - y_mm - height_mm).clamp(0., h),
        ],
    }
}
fn selection(fields: &[String; 4], [w, h]: [f64; 2]) -> Result<PrintArea, String> {
    let mut mm = [0.; 4];
    for (out, field) in mm.iter_mut().zip(fields) {
        *out = field
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= 0.)
            .ok_or("留白须为非负毫米数")?;
    }
    if mm == [0.; 4] {
        return Ok(PrintArea::Full);
    }
    let [left, right, top, bottom] = mm;
    let width_mm = w - left - right;
    let height_mm = h - top - bottom;
    if width_mm <= 0. || height_mm <= 0. {
        return Err("留白之和须小于对应的纸张尺寸".into());
    }
    Ok(PrintArea::Rect {
        x_mm: left,
        y_mm: top,
        width_mm,
        height_mm,
    })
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
    let turns = model.reading_turns(media.canvas_size());
    let full = if turns % 2 == 1 {
        [media.width_mm as f64, media.length_mm as f64]
    } else {
        [media.length_mm as f64, media.width_mm as f64]
    };
    let [l, r, t, b] = margins(area, full);
    let width = full[0] - l - r;
    let height = full[1] - t - b;
    let summary = match area {
        PrintArea::Full => "整张".into(),
        PrintArea::Edge { edge, mm } => format!(
            "{}侧 {mm} mm",
            match edge {
                Edge::Left => "左",
                Edge::Right => "右",
                Edge::Top => "上",
                Edge::Bottom => "下",
            }
        ),
        PrintArea::Rect { .. } => format!("{width:.2} × {height:.2} mm"),
    };
    let mut fields = use_signal(|| [l, r, t, b].map(|n| n.to_string()));
    let error = selection(&fields.read(), full).err();
    rsx! {div{class:"layout-picker range-picker",
        button{r#type:"button","aria-expanded":open(),onclick:move |_|{
            if !open(){original.set(area); fields.set(margins(area,full).map(|n|n.to_string()));}
            open.toggle();
        },"打印范围 · {summary}"}
        if open(){section{class:"layout-popover",role:"group","aria-label":"四边留白",
            div{class:"range-numbers",
                for (i,caption) in ["左","右","上","下"].into_iter().enumerate(){
                    label{"{caption} (mm)" input{r#type:"number",step:"any",min:"0",value:"{fields.read()[i]}",oninput:move|e|{
                        fields.write()[i]=e.value();
                        if let Ok(a)=selection(&fields.read(),full){on_change.call(a)}
                    }}}
                }
            }
            if let Some(msg)=error.as_ref(){span{class:"error",role:"status","{msg}"}}
            div{class:"actions",
                button{r#type:"button",onclick:move |_|{fields.set([0;4].map(|n|n.to_string()));on_change.call(PrintArea::Full);},"恢复整张"}
                button{r#type:"button",onclick:move |_|{on_change.call(original());open.set(false);},"取消"}
                button{r#type:"button",class:"primary",disabled:error.is_some(),onclick:move |_|open.set(false),"完成"}
            }
        }}
    }}
}

#[cfg(test)]
mod range_tests {
    use super::*;
    #[test]
    fn four_margins_and_left_strip_use_reading_millimetres() {
        let full = [30., 12.];
        let area = selection(&["1", "1", "0.5", "0.5"].map(String::from), full).unwrap();
        assert_eq!(
            area,
            PrintArea::Rect {
                x_mm: 1.,
                y_mm: 0.5,
                width_mm: 28.,
                height_mm: 11.
            }
        );
        assert_eq!(
            margins(
                PrintArea::Edge {
                    edge: Edge::Left,
                    mm: 18.
                },
                full
            ),
            [0., 12., 0., 0.]
        );
        assert_eq!(
            selection(&["0", "0", "0", "0"].map(String::from), full),
            Ok(PrintArea::Full)
        );
    }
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

pub(crate) fn line_summary(lines: &[PrintedLine]) -> String {
    let mut sizes = lines.iter().map(|line| line.size);
    let Some(first) = sizes.next() else {
        return String::new();
    };
    let (lo, hi) = sizes.fold((first, first), |(lo, hi), n| (lo.min(n), hi.max(n)));
    if lo == hi {
        format!("{} 行 · {lo} 点", lines.len())
    } else {
        format!("{} 行 · {lo}–{hi} 点", lines.len())
    }
}

/// Per-line hit areas use raster coordinates so they follow the element and paper rotations.
#[component]
pub fn DotGaps(
    value: String,
    lines: Vec<PrintedLine>,
    rotation: u16,
    points: Vec<usize>,
    on_toggle: EventHandler<usize>,
) -> Element {
    let mut consumed = 0;
    let mut targets = Vec::new();
    for info in &lines {
        let [x, y, w, h] = info.rect;
        let line = info.text.as_str();
        let Some(byte) = value[consumed..].find(line).map(|i| consumed + i) else {
            continue;
        };
        let base = value[..byte].chars().count();
        consumed = byte + line.len();
        let Ok(stops) = crate::core::text_carets(line, info.size, info.font.as_deref()) else {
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
