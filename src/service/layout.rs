use super::*;
use crate::core::{self, Field, Kind, Media, Row, Template};
#[derive(Clone, PartialEq)]
pub struct Page {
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
    let mut xs = vec![shift];
    let mut ys = vec![0];
    for &[x, y, rw, rh] in &cut.regions_dots {
        xs.extend([shift + x, shift + x + cut.radius_dots.min(rw)]);
        ys.extend([y, y + cut.radius_dots.min(rh)]);
    }
    xs.push(shift + cut.radius_dots);
    ys.push(cut.radius_dots);
    for &(x, y, rw, rh) in occupied.iter() {
        xs.push(x + rw + 2);
        ys.push(y + rh + 2)
    }
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();
    for y in ys {
        for &x in &xs {
            if x + w > width || y + h > height || w == 0 || h == 0 {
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
fn flow(r: &Request, m: &Media, model: Model, size: u32, split: bool) -> Result<Vec<Template>> {
    let empty = Template {
        media: m.clone(),
        ..Default::default()
    };
    let shift = model.preview_feed_shift(m);
    let mut t = empty.clone();
    let mut boxes = Vec::new();
    let mut pages = Vec::new();
    let mut items = Vec::new();
    if let Some(source) = &r.template {
        core::validate_template(source)?;
        for f in &source.elements {
            if f.adaptive {
                items.push(f.clone());
                continue;
            }
            let (bounds, art) = core::editor_art(f, &r.fields, &r.sequence, 0)?;
            if core::outside_media(m, &bounds, Some(&art), shift) {
                return Err(format!("固定元素「{}」超出纸面", f.text));
            }
            let (w, h) = bounds.footprint();
            boxes.push((bounds.x as u32, bounds.y as u32, w, h));
            t.elements.push(f.clone());
        }
    } else {
        if let Some(q) = &r.qr {
            items.push(field(Kind::Qr, q, size))
        }
        if let Some(b) = &r.barcode {
            items.push(field(Kind::Barcode, b, size))
        }
        if !r.title.is_empty() {
            items.push(field(Kind::Text, &r.title, size + 4))
        }
        for (key, v) in &r.fields {
            items.push(field(Kind::Text, &format!("{key} {v}"), size))
        }
        if let Some(pic) = &r.image {
            let mut f = field(Kind::Image, "", size);
            (f.w, f.h) = pic.size();
            f.picture = Some(pic.clone());
            items.push(f)
        }
    }
    let max_width = m.canvas_size().0 - shift;
    for mut f in items {
        if f.kind == Kind::Text {
            if r.template.is_some() {
                f.font_size = Some(size.min(f.text_size()));
            }
        }
        if f.kind == Kind::Image {
            let ratio = (max_width as f64 / f.w.max(1) as f64)
                .min(m.canvas_size().1 as f64 / f.h.max(1) as f64)
                .min(1.0);
            f.w = (f.w as f64 * ratio).max(1.) as u32;
            f.h = (f.h as f64 * ratio).max(1.) as u32;
        }
        let mut lines = Vec::new();
        if f.kind == Kind::Text {
            let value = core::materialize(&f.text, &r.fields, &r.sequence)?;
            for para in value.lines() {
                let offsets: Vec<_> = para
                    .char_indices()
                    .map(|(i, _)| i)
                    .chain([para.len()])
                    .collect();
                let mut start = 0;
                while start + 1 < offsets.len() {
                    let fits = |end: usize| -> Result<bool> {
                        let text = &para[offsets[start]..offsets[end]];
                        if text.trim().is_empty() {
                            return Ok(true);
                        }
                        let mut measured = f.clone();
                        measured.text = literal(text);
                        Ok(core::editor_art(&measured, &Row::new(), &r.sequence, 0)?
                            .0
                            .footprint()
                            .0
                            <= max_width)
                    };
                    let mut end = offsets.len() - 1;
                    if !fits(end)? {
                        let mut low = start + 1;
                        let mut high = end;
                        while low < high {
                            let middle = low + (high - low).div_ceil(2);
                            if fits(middle)? {
                                low = middle
                            } else {
                                high = middle - 1
                            }
                        }
                        end = low;
                    }
                    let text = &para[offsets[start]..offsets[end]];
                    if !text.trim().is_empty() {
                        lines.push(literal(text))
                    }
                    start = end;
                }
            }
        } else {
            lines.push(f.text.clone())
        }
        for line in lines {
            f.text = line;
            if place(&mut t, &mut boxes, &f, &r.fields, &r.sequence, shift)? {
                continue;
            }
            if split && !t.elements.is_empty() {
                pages.push(t);
                t = empty.clone();
                boxes.clear();
                if place(&mut t, &mut boxes, &f, &r.fields, &r.sequence, shift)? {
                    continue;
                }
            }
            return Err(format!(
                "「{}」放不下，请调整内容或允许拆张。",
                if f.text.is_empty() { "图片" } else { &f.text }
            ));
        }
    }
    pages.push(t);
    Ok(pages)
}
pub fn prepare(r: &Request, m: &Media, model: Model, device: &str) -> Result<Vec<Page>> {
    let head = model.head_dots().ok_or("机型不支持打印")?;
    if let Some(data) = &r.raster {
        return Ok(vec![Page {
            preview: crate::raster::preview_png(data, m, head)?,
            changes: String::new(),
            pixels: data.clone(),
            level: r.density.unwrap_or(1),
        }]);
    }
    m.validate()?;
    if !model.supports(m) {
        return Err("机型不支持该规格".into());
    }
    let mut plan = Err("无可用排版".into());
    for size in (12..=22).rev() {
        plan = flow(r, m, model, size, false);
        if plan.is_ok() {
            break;
        }
    }
    if plan.is_err() && r.allow_split {
        plan = flow(r, m, model, 12, true)
    }
    let profile = if model == Model::P2 && r.density.is_none() {
        crate::quality::preferred(device, m)?
    } else {
        None
    };
    plan?
        .iter()
        .map(|t| {
            let svg = core::render_svg(t, &r.fields, &r.sequence)?;
            let pixels = model.rasterize(&svg, m)?;
            let level = if let Some(p) = &profile {
                crate::quality::recommend(p, m, &pixels, &svg)?
            } else {
                r.density.unwrap_or(1)
            };
            Ok(Page {
                preview: crate::raster::preview_png(&pixels, m, head)?,
                changes: t
                    .elements
                    .iter()
                    .filter(|f| f.kind == Kind::Text)
                    .map(|f| format!("{} · {} 点", f.text, f.text_size()))
                    .collect::<Vec<_>>()
                    .join("　"),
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
