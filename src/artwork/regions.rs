//! Region coordinates are in millimetres on the unrotated paper.
use super::{composite, svg, Error, LayerInk};
use crate::{
    breaks,
    core::{Media, MAX_MEDIA_WIDTH_DOTS, MAX_VALUE, MIN_FONT_SIZE},
    text_layout, thermal_font,
};
use resvg::tiny_skia::{Color, IntRect, Pixmap};
use serde::Deserialize;

#[derive(Deserialize)]
pub(crate) struct Region {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    #[serde(flatten)]
    content: Content,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
enum Content {
    Text { text: String },
    Svg { svg: String },
}

impl Region {
    fn bounds(&self, media: &Media) -> Result<IntRect, Error> {
        if ![self.x, self.y, self.w, self.h]
            .into_iter()
            .all(f64::is_finite)
            || self.w <= 0.
            || self.h <= 0.
        {
            return Err(Error::new(
                "INVALID_REGION",
                "区域坐标须为有限数，宽高须大于零",
            ));
        }
        let right = self.x + self.w;
        let bottom = self.y + self.h;
        if self.x < 0.
            || self.y < 0.
            || right > f64::from(media.length_mm)
            || bottom > f64::from(media.width_mm)
        {
            return Err(Error::new(
                "REGION_OUT_OF_BOUNDS",
                format!(
                    "区域超出纸面范围，X 沿走纸长度 {} mm，Y 沿纸宽 {} mm",
                    media.length_mm, media.width_mm
                ),
            ));
        }

        // Both neighbours round the same boundary, independent of region width.
        let dot = |mm: f64| (mm * f64::from(media.dpi) / 25.4).round() as i32;
        IntRect::from_ltrb(dot(self.x), dot(self.y), dot(right), dot(bottom))
            .ok_or_else(|| Error::new("INVALID_REGION", "区域宽高换算后须至少各有一个打印点"))
    }

    fn paint(&self, media: &Media, canvas: &mut Pixmap) -> Result<LayerInk, Error> {
        let rect = self.bounds(media)?;
        let size = (rect.width(), rect.height());
        let layer = match &self.content {
            Content::Text { text } => paint_text(text, size)?,
            Content::Svg { svg } => svg::render(svg, svg::Viewport::Region(self.w, self.h), size)?,
        };
        Ok(composite(media, canvas, rect.x(), rect.y(), &layer))
    }
}

pub(super) fn render(
    regions: &[Region],
    media: &Media,
    canvas: &mut Pixmap,
) -> Result<Vec<LayerInk>, Error> {
    if regions.is_empty() {
        return Err(Error::new("INVALID_REGION", "每页至少需要一个区域"));
    }
    if regions
        .iter()
        .all(|region| matches!(&region.content, Content::Text {text} if text.trim().is_empty()))
    {
        return Err(Error::new("INVALID_REGION", "整张标签没有可打印内容"));
    }
    regions
        .iter()
        .enumerate()
        .map(|(index, region)| {
            region
                .paint(media, canvas)
                .map_err(|e| e.at_region(index + 1))
        })
        .collect()
}

fn font_error(message: String) -> Error {
    let code = if message.contains("U+") {
        "MISSING_GLYPH"
    } else {
        "INVALID_REGION"
    };
    Error::new(code, message)
}

fn paint_text(text: &str, (width, height): (u32, u32)) -> Result<Pixmap, Error> {
    if text.len() > MAX_VALUE {
        return Err(Error::new(
            "INVALID_REGION",
            format!("区域文字不能超过 {MAX_VALUE} 字节"),
        ));
    }
    let mut canvas =
        Pixmap::new(width, height).ok_or_else(|| Error::new("RENDER_ERROR", "无法分配文字图层"))?;
    if text.trim().is_empty() {
        return Ok(canvas);
    }
    // Treat user text literally, including braces. Measure before drawing anything:
    // the editor's overflow fallback would let ink spill into adjacent regions.
    let marks = breaks::allowed(&Default::default(), text);
    let plan = text_layout::fit(text, width, height, MAX_MEDIA_WIDTH_DOTS, &marks, false)
        .map_err(font_error)?
        .ok_or_else(|| {
            Error::new(
                "TEXT_OVERFLOW",
                format!("最小字号 {MIN_FONT_SIZE} 点仍无法完整显示区域文字"),
            )
        })?;

    let black = Color::BLACK.premultiply().to_color_u8();
    let stride = canvas.width() as usize;
    let mut y = (height - plan.height) / 2;
    for line in plan.lines {
        if line.trim().is_empty() {
            y += plan.size + plan.gap;
            continue;
        }
        let ink = thermal_font::shape(line, plan.size).map_err(font_error)?;
        let x = (width - ink.width) / 2;
        let start = y as usize * stride + x as usize;
        let rows = ink.ink.chunks_exact(ink.width.div_ceil(8) as usize);
        for (bits, row) in rows.zip(canvas.pixels_mut()[start..].chunks_mut(stride)) {
            for (i, pixel) in row[..ink.width as usize].iter_mut().enumerate() {
                if bits[i / 8] & (0x80 >> (i % 8)) != 0 {
                    *pixel = black;
                }
            }
        }
        y += ink.height + plan.gap;
    }
    Ok(canvas)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stock::Model;
    use serde_json::{json, Value};

    fn draw(data: Value) -> Result<Pixmap, Error> {
        let regions: Vec<Region> = serde_json::from_value(data).unwrap();
        let media = Media::for_model(Model::P0);
        let (w, h) = media.canvas_size();
        let mut paper = Pixmap::new(w, h).unwrap();
        paper.fill(Color::WHITE);
        render(&regions, &media, &mut paper)?;
        Ok(paper)
    }

    #[test]
    fn literal_text_is_centered_by_ink_and_grows_with_the_box() {
        let mut heights = Vec::new();
        for h in [4, 10] {
            let paper =
                draw(json!([{"type":"text","x":1,"y":1,"w":28,"h":h,"text":"{β}"}])).unwrap();
            let (mut left, mut top, mut right, mut bottom) = (paper.width(), paper.height(), 0, 0);
            for (i, _) in paper
                .pixels()
                .iter()
                .enumerate()
                .filter(|(_, p)| p.red() == 0)
            {
                let (x, y) = (i as u32 % paper.width(), i as u32 / paper.width());
                left = left.min(x);
                top = top.min(y);
                right = right.max(x + 1);
                bottom = bottom.max(y + 1);
            }
            assert!(left >= 8 && right <= 232 && top >= 8 && bottom <= 8 + h * 8);
            assert!(left.abs_diff(240 - right) <= 1);
            assert!((top - 8).abs_diff(8 + h * 8 - bottom) <= 1);
            heights.push(bottom - top);
        }
        assert!(heights[0] > 0 && heights[1] > heights[0]);
    }

    #[test]
    fn part_numbers_break_only_at_legal_points_and_errors_name_the_region() {
        let mut items = json!([
            {"type":"text","x":1,"y":1,"w":10,"h":10,"text":"稳压\n3.3 V"},
            {"type":"text","x":12,"y":1,"w":7,"h":10,"text":"CW32L012C8U6"}
        ]);
        draw(items.clone()).unwrap();
        for (text, code) in [("UNKNOWNSERIES", "TEXT_OVERFLOW"), ("🦀", "MISSING_GLYPH")] {
            items[1]["text"] = json!(text);
            let error = draw(items.clone()).err().unwrap();
            assert_eq!(error.code, code);
            assert_eq!(error.region, Some(2));
        }
    }

    #[test]
    fn fractional_bounds_round_shared_edges_and_reject_physical_overflow() {
        let media = Media::for_model(Model::P0);
        let mut region: Region = serde_json::from_value(json!(
            {"type":"text","x":0.07,"y":0,"w":1.07,"h":12,"text":"X"}
        ))
        .unwrap();
        let first = region.bounds(&media).unwrap();
        assert_eq!(first.width(), 8);
        region.x = 1.14;
        assert_eq!(first.right(), region.bounds(&media).unwrap().left());
        region.x = 0.;
        region.w = 30.001;
        assert_eq!(
            region.bounds(&media).unwrap_err().code,
            "REGION_OUT_OF_BOUNDS"
        );
        region.w = 0.001;
        assert_eq!(region.bounds(&media).unwrap_err().code, "INVALID_REGION");
    }

    #[test]
    fn svg_layers_use_local_coordinates_and_preserve_transparency() {
        let page = draw(json!([
            {"type":"svg","x":0,"y":0,"w":4,"h":2,
             "svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 4 2'><rect width='8' height='2'/></svg>"},
            {"type":"svg","x":1,"y":0,"w":4,"h":2,
             "svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 4 2'><rect width='2' height='2' fill='white'/></svg>"}
        ])).unwrap();
        let red = |x| page.pixel(x, 8).unwrap().red();
        assert_eq!([red(4), red(12), red(28), red(36)], [0, 255, 0, 255]);
    }
}
