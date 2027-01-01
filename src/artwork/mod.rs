//! Render a caller-supplied page in unrotated paper coordinates, without an editor template.
mod regions;
mod svg;

use crate::{
    core::Media,
    raster::{self, Sheet},
    safety::{Ink, Margins},
    stock::{dots_at, Model},
};
pub(crate) use regions::Region;
use resvg::tiny_skia::{Color, IntRect, Pixmap, PixmapPaint, Transform};

pub(crate) enum PageContent {
    Svg(String),
    Regions(Vec<Region>),
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct Error {
    pub code: &'static str,
    pub error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<usize>,
}

impl Error {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            error: message.into(),
            page: None,
            region: None,
        }
    }

    pub fn at_region(mut self, region: usize) -> Self {
        self.region = Some(region);
        self.error = format!("第 {region} 个区域，{}", self.error);
        self
    }

    pub fn at_page(mut self, page: usize) -> Self {
        self.page = Some(page);
        self.error = format!("第 {page} 页，{}", self.error);
        self
    }
}

pub(crate) struct RenderedPage {
    pub sheet: Sheet,
    ink: Ink,
    pub items: Vec<LayerInk>,
}

pub(crate) struct LayerInk {
    pub outside: bool,
    pub ink: Ink,
}

fn composite(media: &Media, canvas: &mut Pixmap, x: i32, y: i32, layer: &Pixmap) -> LayerInk {
    let (along, across) = media.canvas_size();
    let offset = (canvas.height() - across) / 2;
    let cut = media.effective_cut();
    let mut item = LayerInk {
        outside: false,
        ink: Ink::empty(),
    };
    for (row, pixels) in layer
        .data()
        .chunks_exact(4 * layer.width() as usize)
        .enumerate()
    {
        let py = (y as u32 + row as u32).checked_sub(offset);
        for (column, px) in pixels.chunks_exact(4).enumerate() {
            if !raster::ink_on_white(px) {
                continue;
            }
            let px = x as u32 + column as u32;
            if let Some(py) =
                py.filter(|&py| py < across && px < along && cut.inside_die(px, py, along, across))
            {
                item.ink.include(px, py);
            } else {
                item.outside = true;
            }
        }
    }
    canvas.draw_pixmap(
        x,
        y,
        layer.as_ref(),
        &PixmapPaint::default(),
        Transform::identity(),
        None,
    );
    item
}

impl RenderedPage {
    pub fn warnings(&self, media: &Media, margins: Margins) -> Vec<String> {
        let excess = self
            .ink
            .excess_at((0, 0), margins.dots(media), media.canvas_size());
        ["左", "右", "上", "下"]
            .into_iter()
            .zip(excess)
            .filter(|(_, dots)| *dots > 0)
            .map(|(side, dots)| format!("墨点超出{side}侧安全边界 {dots} 点"))
            .collect()
    }
}

pub(crate) fn render_page(
    model: Model,
    media: &Media,
    content: &PageContent,
) -> Result<RenderedPage, Error> {
    let (length, width) = (
        dots_at(media.length_mm, media.dpi),
        dots_at(media.width_mm, media.dpi),
    );
    let alloc = || Error::new("RENDER_ERROR", "无法分配标签画布");
    let mut canvas = Pixmap::new(length, width).ok_or_else(alloc)?;
    canvas.fill(Color::WHITE);
    let items = match content {
        PageContent::Svg(source) => {
            let viewport =
                svg::Viewport::Sheet(f64::from(media.length_mm), f64::from(media.width_mm));
            let layer = svg::render(source, viewport, (length, width))?;
            vec![composite(media, &mut canvas, 0, 0, &layer)]
        }
        PageContent::Regions(items) => regions::render(items, media, &mut canvas)?,
    };
    // The roll is centred across the head. Crop wide stock without rescaling artwork.
    let (along, across) = media.canvas_size();
    if (length, width) != (along, across) {
        let rect = IntRect::from_xywh(0, ((width - across) / 2) as i32, along, across)
            .ok_or_else(alloc)?;
        canvas = canvas.clone_rect(rect).ok_or_else(alloc)?;
    }
    let head = model
        .head_dots()
        .ok_or_else(|| Error::new("MODEL_MISMATCH", "未知打印头宽度"))?;
    let mut ink = Ink::empty();
    let render_error = |e| Error::new("RENDER_ERROR", e);
    let pixels = raster::pack_pixmap(&canvas, head, 0, media.effective_cut(), |x, y| {
        ink.include(x, y)
    })
    .map_err(render_error)?;
    Ok(RenderedPage {
        sheet: Sheet::new(pixels, media, head).map_err(render_error)?,
        ink,
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn outside_depends_on_the_cut_and_only_on_each_layers_own_ink() {
        let mut media = Media::for_model(Model::P0);
        media.cut.radius_dots = 8;
        let content=PageContent::Regions(serde_json::from_value(json!([
            {"type":"svg","x":0,"y":0,"w":2,"h":2,"svg":"<svg><rect width='2' height='2'/></svg>"},
            {"type":"svg","x":0,"y":0,"w":2,"h":2,"svg":"<svg><rect x='1' y='1' width='1' height='1'/></svg>"}
        ])).unwrap());
        let page = render_page(Model::P0, &media, &content).unwrap();
        assert!(page.items[0].outside);
        assert!(!page.items[1].outside);
        assert_eq!(
            page.items[0]
                .ink
                .excess_at((0, 0), [8; 4], media.canvas_size()),
            [8, 0, 8, 0]
        );
        assert_eq!(
            page.items[1]
                .ink
                .excess_at((0, 0), [8; 4], media.canvas_size()),
            [0; 4]
        );
    }

    #[test]
    fn both_formats_share_actual_dots_after_white_compositing_and_die_cut() {
        let mut m = Media::for_model(Model::P0);
        m.cut.radius_dots = 8;
        m.cut.combined = Some(true);
        m.cut.regions_dots = vec![[0, 0, 100, 96], [140, 0, 100, 96]];
        let svg = "<svg viewBox='0 0 30 12'><rect width='30' height='12'/><rect x='1' width='1' height='12' fill='white' opacity='0.8'/></svg>";
        let a = render_page(Model::P0, &m, &PageContent::Svg(svg.into())).unwrap();
        let b = render_page(
            Model::P0,
            &m,
            &PageContent::Regions(
                serde_json::from_value(json!([
                    {"type":"svg","x":0,"y":0,"w":30,"h":12,"svg":svg}
                ]))
                .unwrap(),
            ),
        )
        .unwrap();
        assert_eq!(a.sheet.pixels, b.sheet.pixels);
        assert_eq!(a.sheet.preview_id(), b.sheet.preview_id());
        assert_eq!(a.warnings(&m, Margins::default()).len(), 4);
        assert!(a.warnings(&m, Margins([0.; 4])).is_empty());
        let ink = |x: usize, y: usize| {
            a.sheet.pixels[x * 12 + (95 - y) / 8] & (0x80 >> ((95 - y) % 8)) != 0
        };
        assert!(!ink(0, 0) && ink(0, 48) && !ink(10, 48));
        assert!(ink(99, 48) && !ink(100, 48) && !ink(139, 48) && ink(140, 48));
    }
}
