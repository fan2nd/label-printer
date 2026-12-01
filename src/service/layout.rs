use super::*;
use crate::core::{self, Field, Kind, Media, Row, Template};
#[derive(Clone, PartialEq)]
pub struct PartLayout {
    pub rotation: u16,
    pub key: String,
    pub value: String,
    pub lines: Vec<String>,
    pub font_size: u32,
    pub rects: Vec<[i64; 4]>,
}

#[derive(Clone, PartialEq)]
pub struct Page {
    pub parts: Vec<PartLayout>,
    pub changes: String,
    pub pixels: Vec<u8>,
    pub preview: String,
    pub level: u8,
}
type Rect = (u32, u32, u32, u32);
fn literal(s: &str) -> String {
    s.replace('{', "{{").replace('}', "}}")
}
fn field(kind: Kind, text: &str, size: u32) -> Field {
    Field {
        detail_fields: Vec::new(),
        breaks: Default::default(),
        adaptive: false,
        id: Uuid::new_v4(),
        kind,
        text: literal(text),
        x: 0,
        y: 0,
        w: 32,
        h: 24,
        font_size: Some(size),
        font_family: None,
        module_size: Some(2),
        picture: None,
        rotation: 0,
        stroke_dots: 1,
        filled: false,
    }
}
fn place(
    t: &mut Template,
    occupied: &mut Vec<Rect>,
    f: &Field,
    row: &Row,
    seq: &str,
    shift: u32,
    region: crate::area::DotRect,
    stack: bool,
) -> Result<bool> {
    let (b, _) = core::editor_art(f, row, seq, 0)?;
    let (w, h) = b.footprint();
    let unit = b.module_size.unwrap_or(1);
    let (pad, vertical) = match b.kind {
        Kind::Qr => (4 * unit, 4 * unit),
        Kind::Barcode => (10 * unit, 0),
        _ => (0, 0),
    };
    let (w, h) = (w + pad * 2, h + vertical * 2);
    let (width, height) = t.media.canvas_size();
    let cut = t.media.effective_cut();
    let left = region.x + shift;
    let top = region.y;
    let mut xs = vec![left];
    let mut ys = vec![top];
    for &[x, y, rw, rh] in &cut.regions_dots {
        xs.extend([shift + x, shift + x + cut.radius_dots.min(rw)]);
        ys.extend([y, y + cut.radius_dots.min(rh)]);
    }
    xs.push(shift + cut.radius_dots);
    ys.push(cut.radius_dots);
    for &(x, y, rw, rh) in occupied.iter() {
        if !stack {
            xs.push(x + rw + 2);
        }
        ys.push(y + rh + if stack { 4 } else { 2 })
    }
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();
    for y in ys {
        for &x in &xs {
            if x < left
                || y < top
                || x + w > left + region.w
                || y + h > top + region.h
                || x + w > width
                || y + h > height
                || w == 0
                || h == 0
            {
                continue;
            }
            if ![
                (x, y),
                (x + w - 1, y),
                (x, y + h - 1),
                (x + w - 1, y + h - 1),
            ]
            .into_iter()
            .all(|(px, py)| cut.inside_die(px - shift, py, width, height))
            {
                continue;
            }
            if !cut.regions_dots.is_empty()
                && !cut.regions_dots.iter().any(|&[rx, ry, rw, rh]| {
                    x - shift >= rx && x + w - shift <= rx + rw && y >= ry && y + h <= ry + rh
                })
            {
                continue;
            }
            if occupied
                .iter()
                .any(|&(ox, oy, ow, oh)| x < ox + ow && ox < x + w && y < oy + oh && oy < y + h)
            {
                continue;
            }
            let mut placed = f.clone();
            placed.x = i64::from(x + pad);
            placed.y = i64::from(y + vertical);
            t.elements.push(placed);
            occupied.push((x, y, w, h));
            return Ok(true);
        }
    }
    Ok(false)
}
type Sources = std::collections::BTreeMap<Uuid, (String, String)>;
type Plan = (Vec<Template>, Sources);

fn flow(r: &Request, m: &Media, model: Model, size: u32, split: bool) -> Result<Plan> {
    let sheet = m.canvas_size();
    let turns = model.reading_turns(sheet);
    let area = r.print_area();
    if turns == 0 || r.template.is_some() {
        return flow_in_frame(r, m, model, size, split, area.paper_rect(m, model)?);
    }
    let mut view = m.clone();
    std::mem::swap(
        &mut view.printable_width_dots,
        &mut view.printable_length_dots,
    );
    std::mem::swap(&mut view.width_mm, &mut view.length_mm);
    view.cut = m.effective_cut().clone();
    for rect in &mut view.cut.regions_dots {
        let [x, y, w, h] = *rect;
        *rect = [sheet.1 - y - h, x, h, w];
    }
    let (mut pages, sources) =
        flow_in_frame(r, &view, model, size, split, area.reading_rect(m, model)?)?;
    for page in &mut pages {
        page.media = m.clone();
        for f in &mut page.elements {
            let size = core::editor_art(f, &r.fields, &r.sequence, 0)?
                .0
                .footprint();
            crate::editor::place_in_view(f, sheet, turns, (f.x, f.y), size, 0);
        }
    }
    Ok((pages, sources))
}

fn flow_in_frame(
    r: &Request,
    m: &Media,
    model: Model,
    size: u32,
    split: bool,
    region: crate::area::DotRect,
) -> Result<Plan> {
    let empty = Template {
        media: m.clone(),
        ..Default::default()
    };
    let mut t = empty.clone();
    let shift = model.preview_feed_shift(m);
    let mut pages = Vec::new();
    let mut boxes = Vec::new();
    let mut sources = Sources::new();
    let mut items = Vec::new();
    let area = r.print_area();
    if let Some(source) = &r.template {
        let mut source = source.clone();
        source.set_print_area(area, model)?;
        core::validate_template(&source)?;
        for mut f in source.elements {
            if f.kind == Kind::Text {
                let value = core::materialize(&f.text, &r.fields, &r.sequence)?;
                f.breaks.extend(r.breaks.clone());
                if !f.detail_fields.is_empty()
                    || crate::text_layout::is_part_value(&value)
                    || f.breaks.contains_key(&value)
                {
                    sources.insert(f.id, (f.id.to_string(), value));
                }
            }
            if f.adaptive {
                items.push(f);
                continue;
            }
            // Keep the original manual geometry. Only the portion on the
            // sheet occupies space for adaptive items; rasterization clips ink.
            let (bounds, _) = core::editor_art(&f, &r.fields, &r.sequence, 0)?;
            let (w, h) = bounds.footprint();
            let (sw, sh) = m.canvas_size();
            let left = bounds.x.clamp(0, i64::from(sw));
            let top = bounds.y.clamp(0, i64::from(sh));
            let right = bounds
                .x
                .saturating_add(i64::from(w))
                .clamp(left, i64::from(sw));
            let bottom = bounds
                .y
                .saturating_add(i64::from(h))
                .clamp(top, i64::from(sh));
            if right > left && bottom > top {
                boxes.push((
                    left as u32,
                    top as u32,
                    (right - left) as u32,
                    (bottom - top) as u32,
                ));
            }
            t.elements.push(f);
        }
    } else {
        if !r.title.is_empty() {
            let f = field(Kind::Text, &r.title, size + 4);
            if crate::text_layout::is_part_value(&r.title) || r.breaks.contains_key(&r.title) {
                sources.insert(f.id, (String::new(), r.title.clone()));
            }
            items.push(f);
        }
        for (key, v) in &r.fields {
            let part = crate::text_layout::is_part_key(key) || crate::text_layout::is_part_value(v);
            let display = if part || matches!(key.as_str(), "译文" | "中文" | "翻译") {
                v.clone()
            } else {
                format!("{key} {v}")
            };
            let f = field(Kind::Text, &display, size);
            if part {
                sources.insert(f.id, (key.clone(), v.clone()));
            }
            items.push(f);
        }
        if let Some(b) = &r.barcode {
            items.push(field(Kind::Barcode, b, size))
        }
        if let Some(pic) = &r.image {
            let mut f = field(Kind::Image, "", size);
            (f.w, f.h) = pic.size();
            f.picture = Some(pic.clone());
            items.push(f)
        }
    }
    let mut column = region;
    // Reserve a separate code column, including its four-module quiet zone.
    if r.template.is_none() {
        if let Some(q) = &r.qr {
            let mut qr = field(Kind::Qr, q, size);
            let qr_room = |q: &Field| -> Result<u32> {
                let b = core::editor_art(q, &r.fields, &r.sequence, 0)?.0;
                Ok(b.footprint().0 + 8 * b.module_size.unwrap_or(1))
            };
            qr.module_size = Some(3);
            if r.barcode.is_some()
                || (!items.is_empty() && qr_room(&qr)? > region.w * 2 / 5)
                || qr_room(&qr)? > region.h
            {
                qr.module_size = Some(2);
            }
            let extent = qr_room(&qr)?;
            let pad = if region.w > extent + 16 && region.h > extent + 8 {
                4
            } else {
                0
            };
            if extent + pad > region.w || extent > region.h {
                return Err("二维码与静区放不下".into());
            }
            let right = crate::area::DotRect {
                x: if items.is_empty() {
                    region.x + (region.w - extent) / 2
                } else {
                    region.x + region.w - extent - pad
                },
                y: region.y + (region.h - extent) / 2,
                w: extent,
                h: extent,
            };
            if !place(
                &mut t,
                &mut boxes,
                &qr,
                &r.fields,
                &r.sequence,
                shift,
                right,
                false,
            )? {
                return Err("二维码与静区放不下".into());
            }
            column.w = region.w.saturating_sub(extent + pad);
        }
    }
    if r.template.is_none() && column.w >= 90 && column.h >= 40 {
        let gutter = if r.barcode.is_some() {
            4
        } else {
            (region.w / 24).clamp(5, 14).min(column.w / 6)
        };
        column.x += gutter;
        column.w -= gutter + 2;
        column.y += 4;
        column.h -= 8;
    }
    let stack = r.template.is_none();
    let mut cursor = column.y;
    for mut f in items {
        if stack && cursor > column.y {
            cursor = cursor.saturating_add(size);
        }
        if f.kind == Kind::Text && r.template.is_some() {
            f.font_size = Some(size.min(f.text_size()));
        }
        if f.kind == Kind::Image {
            let ratio = (f64::from(column.w) / f64::from(f.w.max(1)))
                .min(f64::from(column.h) / f64::from(f.h.max(1)))
                .min(1.0);
            f.w = ((f.w as f64 * ratio) as u32).max(1);
            f.h = ((f.h as f64 * ratio) as u32).max(1);
        }
        let lines = if f.kind == Kind::Text {
            let value = core::materialize(&f.text, &r.fields, &r.sequence)?;
            let marks = crate::breaks::allowed(
                if r.template.is_some() {
                    &f.breaks
                } else {
                    &r.breaks
                },
                &value,
            );
            let plan = crate::text_layout::wrap(
                &value,
                column.w,
                f.text_size(),
                f.font_family.as_deref(),
                &marks,
                sources.contains_key(&f.id),
            )?
            .ok_or_else(|| format!("「{value}」超出行宽，可调整字号或标注允许的断点"))?;
            plan.lines.into_iter().map(literal).collect()
        } else {
            vec![f.text.clone()]
        };
        for line in lines {
            f.text = line;
            let available = if stack {
                crate::area::DotRect {
                    y: cursor,
                    h: (column.y + column.h).saturating_sub(cursor),
                    ..column
                }
            } else {
                column
            };
            if place(
                &mut t,
                &mut boxes,
                &f,
                &r.fields,
                &r.sequence,
                shift,
                available,
                stack,
            )? {
                if stack {
                    cursor = boxes
                        .last()
                        .map(|&(_, y, _, h)| y + h + (size / 4).max(2))
                        .unwrap_or(cursor);
                }
                continue;
            }
            if split && !t.elements.is_empty() {
                pages.push(t);
                t = empty.clone();
                boxes.clear();
                if place(
                    &mut t,
                    &mut boxes,
                    &f,
                    &r.fields,
                    &r.sequence,
                    shift,
                    column,
                    r.template.is_none(),
                )? {
                    if stack {
                        cursor = boxes
                            .last()
                            .map(|&(_, y, _, h)| y + h + (size / 4).max(2))
                            .unwrap_or(column.y);
                    }
                    continue;
                }
            }
            return Err(format!(
                "「{}」放不下，请调整内容或允许拆张。",
                if f.text.is_empty() { "图片" } else { &f.text }
            ));
        }
    }
    // Align the free text column as a group vertically; horizontal positions stay aligned.
    pages.push(t);
    if r.template.is_none()
        && m.effective_cut().regions_dots.is_empty()
        && m.effective_cut().radius_dots == 0
    {
        for page in &mut pages {
            let mut top = i64::MAX;
            let mut bottom = 0;
            for f in page.elements.iter().filter(|f| f.kind != Kind::Qr) {
                let h = core::editor_art(f, &r.fields, &r.sequence, 0)?
                    .0
                    .footprint()
                    .1;
                top = top.min(f.y);
                bottom = bottom.max(f.y + i64::from(h));
            }
            if top != i64::MAX {
                let delta = i64::from(region.y) + (i64::from(region.h) - (bottom - top)) / 2 - top;
                for f in page.elements.iter_mut().filter(|f| f.kind != Kind::Qr) {
                    f.y += delta;
                }
            }
        }
    }
    Ok((pages, sources))
}

fn plan(r: &Request, m: &Media, model: Model) -> Result<Plan> {
    m.validate()?;
    if !model.supports(m) {
        return Err("机型不支持该规格".into());
    }
    let compare_columns = r.template.is_none() && r.qr.is_some() && !r.title.is_empty();
    let mut best = None;
    let mut best_score = i64::MIN;
    let mut last = Err("无可用排版".into());
    for size in (12..=22).rev() {
        match flow(r, m, model, size, false) {
            Ok(p) if !compare_columns => return Ok(p),
            Ok(p) => {
                // A short heading is easier to scan beside a QR. Give the
                // third and subsequent heading lines a higher cost than body lines.
                let text: Vec<_> = p.0[0]
                    .elements
                    .iter()
                    .filter(|f| f.kind == Kind::Text)
                    .collect();
                let title_lines = text.first().map_or(0, |title| {
                    text.iter().take_while(|f| f.id == title.id).count()
                });
                let score = i64::from(size) * 3
                    - text.len() as i64 * 17
                    - title_lines.saturating_sub(2) as i64 * 14;
                if score > best_score {
                    best = Some(p);
                    best_score = score;
                }
            }
            Err(e) => last = Err(e),
        }
    }
    if let Some(p) = best {
        return Ok(p);
    }
    if r.allow_split {
        flow(r, m, model, 12, true)
    } else {
        last
    }
}

pub(crate) fn single_text_svg(
    value: &str,
    m: &Media,
    model: Model,
    area: crate::area::PrintArea,
) -> Result<String> {
    let r: Request = serde_json::from_value(
        serde_json::json!({"job_id":Uuid::new_v4(),"title":value,"area":area,"model":model}),
    )
    .map_err(err)?;
    let (pages, _) = plan(&r, m, model)?;
    core::render_svg(&pages[0], &r.fields, &r.sequence)
}

fn describe_text(
    t: &Template,
    sources: &Sources,
    r: &Request,
    model: Model,
) -> Result<(Vec<PartLayout>, String)> {
    let mut parts: Vec<PartLayout> = Vec::new();
    let mut changes = Vec::new();
    for f in t.elements.iter().filter(|f| f.kind == Kind::Text) {
        let content = core::materialize(&f.text, &r.fields, &r.sequence)?;
        let Some((key, value)) = sources.get(&f.id) else {
            changes.push(format!("{content} · {} 点", f.text_size()));
            continue;
        };
        let bounds = core::editor_art(f, &r.fields, &r.sequence, 0)?.0;
        let (w, h) = bounds.footprint();
        let (lines, size, raw) = if f.detail_fields.is_empty() {
            (
                vec![content],
                f.text_size(),
                vec![[bounds.x, bounds.y, i64::from(w), i64::from(h)]],
            )
        } else {
            let (lines, size) = core::part_plan(f, &r.fields, &r.sequence)?;
            (
                lines,
                size,
                core::part_line_rects(f, &r.fields, &r.sequence)?,
            )
        };
        changes.extend(lines.iter().map(|line| format!("{line} · {size} 点")));
        let turns = model.reading_turns(t.media.canvas_size());
        let rotation = (f.rotation + u16::from(turns) * 90) % 360;
        let rects: Vec<_> = raw
            .into_iter()
            .map(|[x, y, w, h]| {
                let x = x.saturating_sub(i64::from(model.preview_feed_shift(&t.media)));
                if turns == 1 {
                    [
                        i64::from(t.media.canvas_size().1).saturating_sub(y.saturating_add(h)),
                        x,
                        h,
                        w,
                    ]
                } else {
                    [x, y, w, h]
                }
            })
            .collect();
        if let Some(p) = parts
            .iter_mut()
            .find(|p| p.key == *key && p.value == *value)
        {
            p.lines.extend(lines);
            p.rects.extend(rects);
        } else {
            parts.push(PartLayout {
                key: key.clone(),
                value: value.clone(),
                lines,
                font_size: size,
                rects,
                rotation,
            });
        }
    }
    Ok((parts, changes.join("　")))
}
pub fn prepare(r: &Request, m: &Media, model: Model, device: &str) -> Result<Vec<Page>> {
    let head = model.head_dots().ok_or("机型不支持打印")?;
    let area = r.print_area();
    if let Some(data) = &r.raster {
        let mut pixels = data.clone();
        area.mask(&mut pixels, m, model)?;
        return Ok(vec![Page {
            parts: vec![],
            preview: crate::raster::preview_png(&pixels, m, head)?,
            pixels,
            level: r.density.unwrap_or(1),
            changes: String::new(),
        }]);
    }
    let (plan, sources) = plan(r, m, model)?;
    let profile = if model == Model::P2 && r.density.is_none() {
        crate::quality::preferred(device, m)?
    } else {
        None
    };
    plan.iter()
        .map(|t| {
            let svg = core::render_svg(t, &r.fields, &r.sequence)?;
            let pixels = model.rasterize_in_area(&svg, m, area)?;
            let level = if let Some(p) = &profile {
                crate::quality::recommend(p, m, &pixels, &svg)?
            } else {
                r.density.unwrap_or(1)
            };
            let (parts, changes) = describe_text(t, &sources, r, model)?;
            Ok(Page {
                parts,
                preview: crate::raster::preview_png(&pixels, m, head)?,
                changes,
                pixels,
                level,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn english_and_translation_stay_in_the_column_left_of_the_complete_qr() {
        let media = Media::for_model(Model::P2);
        let request:Request=serde_json::from_value(serde_json::json!({
            "job_id":Uuid::new_v4(),"title":"Would it be okay if we played it by ear?",
            "fields":{"译文":"我们到时候再看情况，好吗？"},"qr":"Would it be okay if we played it by ear?",
            "area":crate::area::PrintArea::Rect{x_mm:1.0,y_mm:2.0,width_mm:38.0,height_mm:26.0}
        })).unwrap();
        let bounds = request
            .print_area()
            .reading_rect(&media, Model::P2)
            .unwrap();
        let mut view = media.clone();
        std::mem::swap(&mut view.width_mm, &mut view.length_mm);
        std::mem::swap(
            &mut view.printable_width_dots,
            &mut view.printable_length_dots,
        );
        let (pages, _) = flow_in_frame(&request, &view, Model::P2, 20, false, bounds).unwrap();
        let els = &pages[0].elements;
        let code = els.iter().find(|f| f.kind == Kind::Qr).unwrap();
        assert_eq!(code.text, request.title);
        let mut eng = vec![];
        for text in els.iter().filter(|f| f.kind == Kind::Text) {
            let field = core::editor_art(text, &request.fields, &request.sequence, 0)
                .unwrap()
                .0;
            assert!(field.x >= i64::from(bounds.x));
            assert!(
                field.x + i64::from(field.w) <= code.x - i64::from(4 * code.module_size.unwrap())
            );
            if text.text.is_ascii() {
                eng.push(text.text.as_str())
            }
        }
        assert!(eng.len() > 1);
        assert_eq!(eng.join(" "), request.title);
        let job = prepare(&request, &media, Model::P2, "").unwrap();
        assert_eq!(job.len(), 1);
    }
    #[test]
    fn short_bilingual_label_balances_headline_while_preserving_qr_readability() {
        let m = Media::for_model(Model::P2);
        let title = "Something came up at the last minute.";
        let r: Request = serde_json::from_value(serde_json::json!({
            "job_id":Uuid::new_v4(), "title":title, "fields":{"译文":"临时出了点事。"}, "qr":title
        }))
        .unwrap();
        let (pages, _) = plan(&r, &m, Model::P2).unwrap();
        let qr = pages[0]
            .elements
            .iter()
            .find(|f| f.kind == Kind::Qr)
            .unwrap();
        assert_eq!(qr.module_size, Some(3));
        let texts: Vec<_> = pages[0]
            .elements
            .iter()
            .filter(|f| f.kind == Kind::Text)
            .collect();
        assert_eq!(
            texts.iter().map(|f| f.text.as_str()).collect::<Vec<_>>(),
            ["Something came up", "at the last minute.", "临时出了点事。"]
        );
    }

    #[test]
    fn p0_parts_use_exact_permitted_breaks_and_keep_unknown_parts_whole() {
        let preset = crate::storage::presets()
            .iter()
            .find(|p| p.template.name == "P0 元器件 · 左侧 18 mm")
            .unwrap();
        let mut f = preset.template.elements[0].clone();
        for (part, marks) in [
            ("CW32L012C8U6", vec![4, 8]),
            ("TLV75533PDBVR", vec![8]),
            ("UNKNOWN123456789", vec![]),
        ] {
            let row = Row::from([("型号".into(), part.to_owned())]);
            f.breaks.insert(part.to_owned(), marks.clone());
            let (lines, _) = core::part_plan(&f, &row, "1").unwrap();
            assert_eq!(lines.concat(), part);
            if marks.is_empty() {
                assert_eq!(lines.len(), 1)
            } else {
                assert!(lines.len() > 1);
                let mut len = 0;
                for l in lines.iter().take(lines.len() - 1) {
                    len += l.chars().count();
                    assert!(marks.contains(&len));
                }
            }
        }
    }
    #[test]
    fn fixed_template_keeps_overlapping_and_off_sheet_items_in_the_reviewed_raster() {
        let media = Media::for_model(Model::P0);
        let area = crate::area::PrintArea::Edge {
            edge: crate::area::Edge::Left,
            mm: 18.0,
        };
        let mut rect = field(Kind::Rectangle, "", 18);
        (rect.x, rect.y, rect.w, rect.h) = (-8, 24, 164, 18);
        rect.filled = true;
        let mut part = field(Kind::Text, "AB123", 18);
        (part.x, part.y) = (-6, 26);
        let mut outside = field(Kind::Text, "OFF", 18);
        outside.x = 300;
        let t = Template {
            media: media.clone(),
            elements: vec![rect, part, outside],
            area,
            ..Template::default()
        };
        let request: Request = serde_json::from_value(serde_json::json!({
            "job_id":Uuid::new_v4(),"template":t,"model":"P0","media":media.id
        }))
        .unwrap();
        let svg = core::render_svg(&t, &request.fields, &request.sequence).unwrap();
        let page = prepare(&request, &media, Model::P0, "").unwrap().remove(0);
        assert_eq!(
            page.pixels,
            Model::P0.rasterize_in_area(&svg, &media, area).unwrap()
        );
        let stride = Model::P0.head_dots().unwrap().div_ceil(8) as usize;
        let left = area.reading_rect(&media, Model::P0).unwrap().w as usize;
        assert!(page.pixels[..left * stride].iter().any(|&b| b != 0));
        assert!(page.pixels[left * stride..].iter().all(|&b| b == 0));
        assert_eq!(page.parts[0].rects[0][0], -6);
        assert_eq!(
            page.preview,
            crate::raster::preview_png(&page.pixels, &media, 96).unwrap()
        );
    }
    #[test]
    fn automatic_content_reads_upright_on_the_physical_feed_rows() {
        use base64::Engine;
        for (model, arrow) in [(Model::P2, "↑"), (Model::P0, "←")] {
            let media = Media::for_model(model);
            let mut view = media.clone();
            if model == Model::P2 {
                std::mem::swap(&mut view.width_mm, &mut view.length_mm);
                std::mem::swap(
                    &mut view.printable_width_dots,
                    &mut view.printable_length_dots,
                );
            }
            let request:Request=serde_json::from_value(serde_json::json!({"job_id":Uuid::new_v4(),"density":1,"barcode":"AB","qr":"right"})).unwrap();
            let page = prepare(&request, &media, model, "").unwrap().remove(0);
            let (url, direction) = crate::raster::reading_preview(page.preview, model).unwrap();
            assert_eq!(direction, arrow);
            let decode = |s: &str| {
                let png = base64::engine::general_purpose::STANDARD
                    .decode(s.split_once(',').unwrap().1)
                    .unwrap();
                image::load_from_memory(&png).unwrap().to_luma8()
            };
            let planned = flow_in_frame(
                &request,
                &view,
                model,
                22,
                false,
                crate::area::DotRect {
                    x: 0,
                    y: 0,
                    w: view.canvas_size().0,
                    h: view.canvas_size().1,
                },
            )
            .unwrap()
            .0
            .remove(0);
            let svg = core::render_svg(&planned, &request.fields, &request.sequence).unwrap();
            let expected = crate::raster::stock_preview_png(&svg, &view).unwrap();
            assert_eq!(decode(&url), decode(&expected));
            // The top of a P2 reading preview is the first emitted row, with bits left-to-right.
            if model == Model::P2 {
                let img = decode(&url);
                let head = model.head_dots().unwrap();
                let margin = (head - img.width()) / 2;
                for (x, y, pixel) in img.enumerate_pixels() {
                    let bit = x + margin;
                    let byte = page.pixels[(y * head.div_ceil(8) + bit / 8) as usize];
                    assert_eq!(pixel[0] == 0, byte & (0x80 >> (bit % 8)) != 0);
                }
            }
        }
    }
    #[test]
    fn pagination_is_opt_in_and_keeps_every_field() {
        let m = Media::for_model(Model::N1);
        let mut request: Request = serde_json::from_value(
            serde_json::json!({"job_id":Uuid::new_v4(),"fields":{},"density":1}),
        )
        .unwrap();
        for n in 0..18 {
            request
                .fields
                .insert(format!("F{n:02}"), "0603 10k 1%".into());
        }
        assert!(prepare(&request, &m, Model::N1, "").is_err());
        request.allow_split = true;
        let pages = prepare(&request, &m, Model::N1, "").unwrap();
        assert!(pages.len() > 1);
        let text = pages.iter().map(|p| p.changes.as_str()).collect::<String>();
        for k in request.fields.keys() {
            assert!(text.contains(k), "{k}");
        }
        for p in pages {
            assert_eq!(
                p.preview,
                crate::raster::preview_png(&p.pixels, &m, 96).unwrap()
            )
        }
    }
}
