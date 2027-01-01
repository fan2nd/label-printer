use crate::symbol;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt::Write};

use crate::stock::{dots_at, Model, DPI};
pub use crate::stock::{MAX_MEDIA_LENGTH_DOTS, P2_HEAD_DOTS};
pub const MAX_MEDIA_WIDTH_DOTS: u32 = P2_HEAD_DOTS;
pub const DEFAULT_FONT_SIZE: u32 = 32;
pub const MIN_FONT_SIZE: u32 = 16;

fn read_font_size<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    // Keep zero invalid. Older templates may request smaller positive sizes.
    Ok(Option::<u32>::deserialize(d)?.map(|n| if n == 0 { n } else { n.max(MIN_FONT_SIZE) }))
}

pub const MAX_BATCH: usize = 500;
pub const MAX_FIELDS: usize = 24;
pub(crate) const MAX_VALUE: usize = 4096;
pub type Row = BTreeMap<String, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Text,
    Qr,
    Barcode,
    Image,
    Line,
    Rectangle,
    Ellipse,
}

impl Kind {
    pub fn is_shape(self) -> bool {
        matches!(self, Self::Line | Self::Rectangle | Self::Ellipse)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Diagonal {
    Up,
    Down,
}

fn default_stroke() -> u32 {
    1
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    #[serde(default, skip_serializing_if = "crate::breaks::Breaks::is_empty")]
    pub breaks: crate::breaks::Breaks,
    /// Optional second-line variables for a centered, auto-sized text block.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detail_fields: Vec<String>,
    /// Fit ordinary text within the stored field. Text with detail fields always fits both lines.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_size: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_wrap: Option<bool>,
    /// Preserve the placement picked on the canvas as text or encoded content changes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub center_anchor: bool,
    /// Slope in the unrotated line box. Omission keeps prior axis-aligned line geometry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagonal: Option<Diagonal>,
    #[serde(default = "uuid::Uuid::new_v4")]
    pub id: uuid::Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<crate::picture::Picture>,
    #[serde(default)]
    pub rotation: u16,
    #[serde(default = "default_stroke")]
    pub stroke_dots: u32,
    #[serde(default)]
    pub filled: bool,
    pub kind: Kind,
    pub text: String,
    pub x: i64,
    pub y: i64,
    pub w: u32,
    pub h: u32,
    #[serde(
        default,
        deserialize_with = "read_font_size",
        skip_serializing_if = "Option::is_none"
    )]
    pub font_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub module_size: Option<u32>,
}

impl Field {
    pub fn fitted_text(&self) -> bool {
        self.kind == Kind::Text && (self.auto_size || !self.detail_fields.is_empty())
    }

    pub fn swaps_axes(&self) -> bool {
        matches!(self.rotation, 90 | 270)
    }

    pub fn footprint(&self) -> (u32, u32) {
        if self.swaps_axes() {
            (self.h, self.w)
        } else {
            (self.w, self.h)
        }
    }

    pub fn text_size(&self) -> u32 {
        self.font_size
            .unwrap_or(DEFAULT_FONT_SIZE)
            .max(MIN_FONT_SIZE)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Media {
    #[serde(default)]
    pub id: uuid::Uuid,
    #[serde(default = "default_dpi")]
    pub dpi: u32,
    #[serde(default)]
    pub cut: crate::stock::Cut,
    pub name: String,
    pub width_mm: u16,
    pub length_mm: u16,
    pub printable_width_dots: u32,
    pub printable_length_dots: u32,
}

fn default_dpi() -> u32 {
    DPI
}

pub fn builtin_media() -> &'static [(Model, Media, &'static [&'static str])] {
    static MEDIA: std::sync::OnceLock<Vec<(Model, Media, &'static [&'static str])>> =
        std::sync::OnceLock::new();
    MEDIA.get_or_init(|| include!(concat!(env!("OUT_DIR"), "/labels.rs")))
}

impl Default for Media {
    fn default() -> Self {
        Self::for_model(Model::P2)
    }
}

impl Media {
    pub fn for_model(model: Model) -> Self {
        builtin_media()
            .iter()
            .find(|(m, _, _)| *m == model)
            .expect("机型均有构建时验证的默认规格")
            .1
            .clone()
    }

    #[cfg(test)]
    pub fn p2() -> Self {
        Self {
            id: uuid::Uuid::new_v4(),
            dpi: DPI,
            cut: Default::default(),
            name: "P2 test".into(),
            width_mm: 48,
            length_mm: 50,
            printable_width_dots: 384,
            printable_length_dots: 400,
        }
    }

    #[cfg(test)]
    pub fn p2_40x30() -> Self {
        Self {
            id: uuid::Uuid::new_v4(),
            dpi: DPI,
            cut: Default::default(),
            name: "P2 small test".into(),
            width_mm: 40,
            length_mm: 30,
            printable_width_dots: 320,
            printable_length_dots: 240,
        }
    }

    pub fn supports_p2(&self) -> bool {
        self.dpi == DPI
            && self.width_mm <= 57
            && self.printable_width_dots <= P2_HEAD_DOTS
            && self.validate().is_ok()
    }

    pub fn canvas_size(&self) -> (u32, u32) {
        (self.printable_length_dots, self.printable_width_dots)
    }

    pub fn effective_cut(&self) -> &crate::stock::Cut {
        if self.cut == crate::stock::Cut::default() {
            if let Some((_, stock, _)) = builtin_media().iter().find(|(_, m, _)| {
                m.name == self.name
                    && m.width_mm == self.width_mm
                    && m.length_mm == self.length_mm
                    && m.canvas_size() == self.canvas_size()
            }) {
                return &stock.cut;
            }
        }
        &self.cut
    }

    pub fn validate(&self) -> Result<(), String> {
        let (along, across) = self.canvas_size();
        if self.width_mm == 0 || self.length_mm == 0 {
            return Err("标签宽度和长度必须大于 0 mm。".into());
        }
        if !(1..=MAX_MEDIA_WIDTH_DOTS).contains(&across)
            || !(1..=MAX_MEDIA_LENGTH_DOTS).contains(&along)
        {
            return Err(format!("可印尺寸须为横向 1～{MAX_MEDIA_WIDTH_DOTS} 点、走纸方向 1～{MAX_MEDIA_LENGTH_DOTS} 点。"));
        }
        self.effective_cut().validate(along, across)?;
        if self.dpi != DPI {
            return Err("标签规格需要 203 dpi。".into());
        }
        if across > dots_at(self.width_mm, self.dpi) || along > dots_at(self.length_mm, self.dpi) {
            return Err(format!("可印尺寸不能超过纸面尺寸（{} dpi）。", self.dpi));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Template {
    #[serde(default, skip_serializing_if = "crate::area::PrintArea::is_full")]
    pub area: crate::area::PrintArea,
    #[serde(default)]
    pub id: uuid::Uuid,
    pub name: String,
    pub media: Media,
    pub elements: Vec<Field>,
}

impl Default for Template {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4(),
            name: "物料标签".into(),
            area: Default::default(),
            media: Media::default(),
            elements: Vec::new(),
        }
    }
}

impl Template {
    /// Area-sized part-number groups follow the page window. Manually positioned artwork keeps its geometry.
    pub fn set_print_area(
        &mut self,
        area: crate::area::PrintArea,
        model: Model,
    ) -> Result<(), String> {
        let old = self.area.paper_rect(&self.media, model)?;
        let new = area.paper_rect(&self.media, model)?;
        if old != new && new.w > 0 && new.h > 0 {
            for f in &mut self.elements {
                if f.fitted_text()
                    && (f.x, f.y, f.footprint())
                        == (i64::from(old.x), i64::from(old.y), (old.w, old.h))
                {
                    f.x = i64::from(new.x);
                    f.y = i64::from(new.y);
                    (f.w, f.h) = if f.swaps_axes() {
                        (new.h, new.w)
                    } else {
                        (new.w, new.h)
                    };
                }
            }
        }
        self.area = area;
        Ok(())
    }
    pub fn duplicate(&self) -> Self {
        let mut copy = self.clone();
        copy.id = uuid::Uuid::new_v4();
        for field in &mut copy.elements {
            field.id = uuid::Uuid::new_v4();
        }
        copy
    }
}

#[cfg(test)]
impl Template {
    pub(crate) fn example() -> Self {
        Self {
            id: uuid::Uuid::new_v4(),
            name: "物料标签".into(),
            area: Default::default(),
            media: Media::default(),
            elements: vec![
                Field {
                    detail_fields: Vec::new(),
                    diagonal: None,
                    auto_size: false,
                    auto_wrap: None,
                    center_anchor: false,
                    breaks: Default::default(),
                    rotation: 0,
                    stroke_dots: 1,
                    filled: false,
                    id: uuid::Uuid::new_v4(),
                    picture: None,
                    kind: Kind::Text,
                    font_size: Some(22),
                    module_size: None,
                    text: "物料 {seq}".into(),
                    x: 8,
                    y: 7,
                    w: 292,
                    h: 28,
                },
                Field {
                    detail_fields: Vec::new(),
                    diagonal: None,
                    auto_size: false,
                    auto_wrap: None,
                    center_anchor: false,
                    breaks: Default::default(),
                    rotation: 0,
                    stroke_dots: 1,
                    filled: false,
                    id: uuid::Uuid::new_v4(),
                    picture: None,
                    kind: Kind::Barcode,
                    font_size: None,
                    module_size: Some(2),
                    text: "P-{seq}".into(),
                    x: 8,
                    y: 42,
                    w: 292,
                    h: 43,
                },
                Field {
                    detail_fields: Vec::new(),
                    diagonal: None,
                    auto_size: false,
                    auto_wrap: None,
                    center_anchor: false,
                    breaks: Default::default(),
                    rotation: 0,
                    stroke_dots: 1,
                    filled: false,
                    id: uuid::Uuid::new_v4(),
                    picture: None,
                    kind: Kind::Qr,
                    font_size: None,
                    module_size: Some(4),
                    text: "P-{seq}".into(),
                    x: 309,
                    y: 5,
                    w: 86,
                    h: 86,
                },
            ],
        }
    }
}

#[cfg(test)]
impl Template {
    pub fn p2_example(media: Media) -> Self {
        let compact = media.printable_length_dots < 400 && media.printable_width_dots >= 180;
        let mut draft = Self {
            media,
            ..Self::example()
        };
        if compact {
            for item in &mut draft.elements {
                match item.kind {
                    Kind::Text => item.w = 220,
                    Kind::Image | Kind::Line | Kind::Rectangle | Kind::Ellipse => (),
                    Kind::Barcode => {
                        item.w = 220;
                        item.text = "{seq}".into();
                    }
                    Kind::Qr => {
                        item.x = 8;
                        item.y = 96;
                    }
                }
            }
        }
        draft
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Sequence {
    pub start: i64,
    pub step: i64,
    pub pad: usize,
}

impl Default for Sequence {
    fn default() -> Self {
        Self {
            start: 1,
            step: 1,
            pad: 4,
        }
    }
}

impl Sequence {
    pub fn at(self, index: usize) -> Result<String, String> {
        if self.pad > 18 {
            return Err("补零位数应为 0～18。".into());
        }
        if self.step == 0 {
            return Err("递增步长不能为 0。".into());
        }
        let value = i128::from(self.start)
            + i128::from(self.step) * i128::try_from(index).map_err(|_| "序号位置超出范围。")?;
        let value = i64::try_from(value).map_err(|_| "序号超出范围。")?;
        let sign = if value < 0 { "-" } else { "" };
        Ok(format!(
            "{sign}{:0width$}",
            value.unsigned_abs(),
            width = self.pad
        ))
    }
}

pub fn materialize(source: &str, row: &Row, seq: &str) -> Result<String, String> {
    expand_fields(source, |name, out| {
        let value = if name == "seq" {
            seq
        } else {
            row.get(name).ok_or_else(|| format!("缺少字段：{name}"))?
        };
        out.push_str(value);
        Ok(())
    })
}

pub fn variable_names(template: &Template) -> Vec<String> {
    let mut names = Vec::new();
    for item in template
        .elements
        .iter()
        .filter(|item| matches!(item.kind, Kind::Text | Kind::Qr | Kind::Barcode))
    {
        let _ = expand_fields(&item.text, |name, _| {
            if name != "seq" && !names.iter().any(|n| n == name) {
                names.push(name.to_owned());
            }
            Ok(())
        });
    }
    for key in template.elements.iter().flat_map(|f| &f.detail_fields) {
        if !names.contains(key) {
            names.push(key.clone());
        }
    }
    names
}

fn expand_fields(
    source: &str,
    mut field_value: impl FnMut(&str, &mut String) -> Result<(), String>,
) -> Result<String, String> {
    if source.len() > MAX_VALUE {
        return Err("内容太长。".into());
    }
    let mut out = String::new();
    let mut chars = source.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        match ch {
            '{' if chars.peek().is_some_and(|(_, next)| *next == '{') => {
                chars.next();
                out.push('{');
            }
            '}' if chars.peek().is_some_and(|(_, next)| *next == '}') => {
                chars.next();
                out.push('}');
            }
            '{' => {
                let mut field = String::new();
                loop {
                    match chars.next() {
                        Some((_, '}')) if !field.is_empty() => break,
                        Some((_, c)) if c != '{' && c != '}' => field.push(c),
                        _ => return Err("字段占位符格式错误；字面大括号用 {{ 或 }}。".into()),
                    }
                }
                field_value(&field, &mut out)?;
            }
            '}' => return Err("字段占位符格式错误；字面大括号用 {{ 或 }}。".into()),
            c => out.push(c),
        }
        if out.len() > MAX_VALUE {
            return Err("替换后的内容太长。".into());
        }
    }
    Ok(out)
}

/// Validates editable templates without requiring a finished printable layout.
pub(crate) fn validate_template(template: &Template) -> Result<(), String> {
    template.area.validate()?;
    for f in &template.elements {
        for (value, points) in &f.breaks {
            crate::breaks::validate(value, points)?;
        }
    }
    template.media.validate()?;
    if template.elements.len() > MAX_FIELDS {
        return Err(format!("模板最多可包含 {MAX_FIELDS} 个元素。"));
    }
    for (idx, field) in template.elements.iter().enumerate() {
        if field.kind.is_shape() && field.stroke_dots == 0 {
            return Err(format!("元素 {} 的线宽必须大于零。", idx + 1));
        }
        if field.diagonal.is_some()
            && (field.kind != Kind::Line || field.w.min(field.h) < field.stroke_dots)
        {
            return Err(format!("元素 {} 的斜线宽度和高度不能小于线宽。", idx + 1));
        }
        if !matches!(field.rotation, 0 | 90 | 180 | 270) {
            return Err(format!(
                "元素 {} 的旋转角度须为 0、90、180 或 270 度。",
                idx + 1
            ));
        }
        let (width, height) = field.footprint();
        if field.w == 0
            || field.h == 0
            || field.x.checked_add(i64::from(width)).is_none()
            || field.y.checked_add(i64::from(height)).is_none()
        {
            return Err(format!("元素 {} 的尺寸为 0 或坐标超出范围。", idx + 1));
        }
        if [field.font_size, field.module_size]
            .into_iter()
            .flatten()
            .any(|n| !(1..=MAX_MEDIA_WIDTH_DOTS).contains(&n))
        {
            return Err(format!(
                "元素 {} 的字号范围为 {MIN_FONT_SIZE}～{MAX_MEDIA_WIDTH_DOTS} 点，模块尺寸范围为 1～{MAX_MEDIA_WIDTH_DOTS} 点。",
                idx + 1
            ));
        }
        match (&field.kind, &field.picture) {
            (Kind::Image, Some(picture)) => picture.validate()?,
            (Kind::Image, None) => return Err(format!("元素 {} 缺少图片数据。", idx + 1)),
            (_, Some(_)) => return Err(format!("元素 {} 的类型与图片数据不匹配。", idx + 1)),
            _ => (),
        }
        if field.text.len() > MAX_VALUE {
            return Err(format!("元素 {} 的内容超过 {MAX_VALUE} 字节。", idx + 1));
        }
    }
    Ok(())
}

pub(crate) use crate::thermal_font::measure as measure_text;

/// Final ink bounds and typography for a physical line of label text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PrintedLine {
    pub text: String,
    pub size: u32,
    pub rect: [i64; 4],
    pub heading: bool,
}

/// Browser insertion offsets are UTF-16 units into the expanded value.
/// Coordinates use the same paper axes as the submitted raster.
#[derive(Debug, Serialize)]
pub(crate) struct EditLine {
    pub start: usize,
    pub end: usize,
    pub size: u32,
    pub rect: [i64; 4],
    pub carets: Vec<f64>,
}

/// The final size is chosen before rasterization. Ordinary text, auto-sized
/// lines and part headings use the same bitmap and positioning code.
struct InkLine {
    text: String,
    size: u32,
    w: u32,
    h: u32,
    image: String,
    start: Option<usize>,
    carets: Vec<f64>,
}

impl InkLine {
    fn paint(text: &str, size: u32, start: Option<usize>) -> Result<Self, String> {
        let (w, h, image, carets) = if text.trim().is_empty() {
            let stops = if start.is_some() {
                vec![0.5; text.encode_utf16().count() + 1]
            } else {
                Vec::new()
            };
            (0, size, String::new(), stops)
        } else {
            let ink = crate::thermal_font::shape_line(text, size, start.is_some())?;
            let image = crate::picture::monochrome_image(ink.width, ink.height, &ink.ink)?;
            (ink.width, ink.height, image, ink.carets)
        };
        Ok(Self {
            text: text.to_owned(),
            size,
            w,
            h,
            image,
            start,
            carets,
        })
    }
}

/// Transform a line's tight bounds inside a rotated field into paper coordinates.
fn line_paper_rect(f: &Field, x: u32, y: u32, w: u32, h: u32) -> [i64; 4] {
    // A terminal newline has a virtual caret below the last printed row.
    // Rotating that row can legitimately put it above or left of the field.
    let (x, y, w, h) = (i64::from(x), i64::from(y), i64::from(w), i64::from(h));
    let rx = i64::from(f.w) - x - w;
    let ry = i64::from(f.h) - y - h;
    let (dx, dy, rw, rh) = match f.rotation {
        90 => (ry, x, h, w),
        180 => (rx, ry, w, h),
        270 => (y, rx, h, w),
        _ => (x, y, w, h),
    };
    [f.x.saturating_add(dx), f.y.saturating_add(dy), rw, rh]
}

#[cfg(test)]
fn text_dimensions(content: &str, font_size: u32) -> Result<(u32, u32), String> {
    measure_text(content, font_size)
}

pub(crate) fn xml_text(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

pub(crate) struct Artwork {
    pub bounds: Field,
    pub image: String,
    pub lines: Vec<PrintedLine>,
    pub edit_lines: Vec<EditLine>,
}

impl Artwork {
    pub(crate) fn new(
        field: &Field,
        row: &Row,
        serial: &str,
        _index: usize,
    ) -> Result<Self, String> {
        Self::render(field, row, serial, false)
    }

    pub(crate) fn render(
        field: &Field,
        row: &Row,
        serial: &str,
        editing: bool,
    ) -> Result<Self, String> {
        let mut art = Self::unrotated(field, row, serial, editing)?;
        if art.image.is_empty() {
            return Ok(art);
        }
        if field.fitted_text()
            || (field.center_anchor && matches!(field.kind, Kind::Text | Kind::Qr | Kind::Barcode))
        {
            let (old_w, old_h) = field.footprint();
            let (w, h) = art.bounds.footprint();
            let centered = |origin: i64, old: u32, now: u32| {
                let offset = (i64::from(old) - i64::from(now)).div_euclid(2);
                let start = origin.checked_add(offset).ok_or("元素位置超出范围。")?;
                start
                    .checked_add(i64::from(now))
                    .ok_or("元素位置超出范围。")?;
                Ok::<_, String>(start)
            };
            art.bounds.x = centered(field.x, old_w, w)?;
            art.bounds.y = centered(field.y, old_h, h)?;
            for rect in art
                .edit_lines
                .iter_mut()
                .map(|l| &mut l.rect)
                .chain(art.lines.iter_mut().map(|l| &mut l.rect))
            {
                rect[0] = rect[0].saturating_add(art.bounds.x - field.x);
                rect[1] = rect[1].saturating_add(art.bounds.y - field.y);
            }
        }
        let transform = match field.rotation {
            0 => return Ok(art),
            90 => format!("translate({} 0) rotate(90)", art.bounds.h),
            180 => format!("translate({} {}) rotate(180)", art.bounds.w, art.bounds.h),
            270 => format!("translate(0 {}) rotate(270)", art.bounds.w),
            _ => return Err("元素旋转角度无效。".into()),
        };
        let (w, h) = art.bounds.footprint();
        art.image = format!("<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}'><g transform='{transform}'>{}</g></svg>", art.image);
        Ok(art)
    }

    fn fitted_lines(
        field: &Field,
        row: &Row,
        title: &str,
        editing: bool,
    ) -> Result<Vec<(InkLine, bool, u32)>, String> {
        if title.trim().is_empty() {
            return Err("请填写主文字。".into());
        }
        let detail = field
            .detail_fields
            .iter()
            .filter_map(|k| row.get(k))
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .collect::<Vec<_>>()
            .join("·");
        // Legacy part-number cards reserve a tenth of each side. An explicit
        // text box uses its full bounds, including when aligned to safe margins.
        let part = !field.detail_fields.is_empty();
        let inset = |extent: u32| {
            if part {
                extent - 2 * (extent / 10)
            } else {
                extent
            }
        };
        let (width, height) = (inset(field.w), inset(field.h));
        // A missing cap in automatic mode is distinct from a missing fixed size.
        let cap = field.font_size.unwrap_or(MAX_MEDIA_WIDTH_DOTS);
        let mut lines = Vec::new();
        let mut available = height;
        if !detail.is_empty() {
            let heading_h = (height / 3).max(1);
            let size = crate::text_layout::fit_size(cap / 2, |size| {
                let (w, h) = measure_text(&detail, size)?;
                Ok((w <= width && h <= heading_h).then_some(()))
            })?
            .map_or(MIN_FONT_SIZE, |(size, ())| size);
            let heading = InkLine::paint(&detail, size, None)?;
            let gap = (height / 12).max(1);
            available = height.saturating_sub(heading.h + gap).max(1);
            lines.push((heading, true, gap));
        }
        let wrap = field.auto_wrap.unwrap_or(true);
        let marks = if wrap {
            crate::breaks::allowed(&field.breaks, title)
        } else {
            Vec::new()
        };
        let plan = crate::text_layout::fit(title, width, available, cap, &marks, part || !wrap)?;
        let plan = match plan {
            Some(plan) => plan,
            None => {
                // Retain legal breaks when only the height overflows.
                let wrap_at_floor =
                    |w| crate::text_layout::wrap(title, w, MIN_FONT_SIZE, &marks, part || !wrap);
                match wrap_at_floor(width)? {
                    Some(plan) => plan,
                    None => wrap_at_floor(u32::MAX)?.expect("unbounded line width"),
                }
            }
        };
        // The planner returns slices into the original, including duplicate
        // words. Derive offsets from the slices, never by searching the text.
        for line in plan.lines {
            let start = editing.then(|| {
                let at = title.substr_range(line).unwrap().start;
                title[..at].encode_utf16().count()
            });
            let ink = InkLine::paint(line, plan.size, start)?;
            lines.push((ink, false, plan.gap));
        }
        Ok(lines)
    }

    fn text(field: &Field, row: &Row, content: &str, editing: bool) -> Result<Self, String> {
        let fitted = field.fitted_text();
        let mut bounds = field.clone();
        let mut lines = if fitted {
            Self::fitted_lines(field, row, content, editing)?
        } else {
            let size = field.text_size();
            let gap = (size / 7).max(1);
            bounds.font_size = Some(size);
            let mut lines = Vec::new();
            let mut started = false;
            for text in content.lines() {
                let start = editing.then(|| {
                    let at = content.substr_range(text).unwrap().start;
                    content[..at].encode_utf16().count()
                });
                let ink = InkLine::paint(text, size, start)?;
                // Leading blank rows use the original line height without gaps.
                started |= !ink.image.is_empty();
                lines.push((ink, false, if started { gap } else { 0 }));
            }
            bounds.w = lines.iter().map(|(ink, _, _)| ink.w).max().unwrap();
            lines
        };
        if let Some((_, _, gap)) = lines.last_mut() {
            *gap = 0;
        }
        let total = lines.iter().map(|(ink, _, gap)| ink.h + gap).sum::<u32>();
        if fitted {
            // Keep the requested box intact. The bitmap can extend beyond it.
            bounds.w = bounds
                .w
                .max(lines.iter().map(|(ink, _, _)| ink.w).max().unwrap_or(0));
            bounds.h = bounds.h.max(total);
        } else {
            bounds.h = total;
        }
        let mut y = bounds.h.saturating_sub(total) / 2;
        let mut image = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='{}' height='{}'><title>{}</title>",
            bounds.w,
            bounds.h,
            xml_text(content)
        );
        let mut printed = Vec::new();
        let mut edit_lines = Vec::new();
        for (ink, heading, gap) in lines {
            let x = bounds.w.saturating_sub(ink.w) / 2;
            if !ink.image.is_empty() {
                write!(image, "<g transform='translate({x} {y})'>").unwrap();
                if fitted {
                    write!(image, "<title>{}</title>", xml_text(&ink.text)).unwrap();
                }
                image.push_str(&ink.image);
                image.push_str("</g>");
            }
            if let Some(start) = ink.start {
                let rect = if ink.w == 0 {
                    line_paper_rect(&bounds, 0, y, bounds.w, ink.h)
                } else {
                    line_paper_rect(&bounds, x, y, ink.w, ink.h)
                };
                edit_lines.push(EditLine {
                    start,
                    end: start + ink.carets.len() - 1,
                    size: ink.size,
                    rect,
                    carets: ink.carets,
                });
            }
            if fitted {
                printed.push(PrintedLine {
                    size: ink.size,
                    text: ink.text,
                    rect: line_paper_rect(&bounds, x, y, ink.w, ink.h),
                    heading,
                });
            }
            y += ink.h + gap;
        }
        if editing && !fitted && content.ends_with('\n') {
            let end = content.encode_utf16().count();
            let size = bounds.text_size();
            edit_lines.push(EditLine {
                start: end,
                end,
                size,
                rect: line_paper_rect(&bounds, 0, total + (size / 7).max(1), bounds.w, size),
                carets: vec![0.5],
            });
        }
        image.push_str("</svg>");
        Ok(Self {
            bounds,
            image,
            lines: printed,
            edit_lines,
        })
    }

    fn unrotated(field: &Field, row: &Row, serial: &str, editing: bool) -> Result<Self, String> {
        if field.kind == Kind::Image {
            let picture = field.picture.as_ref().ok_or("缺少图片数据。")?;
            return Ok(Self {
                bounds: field.clone(),
                lines: Vec::new(),
                edit_lines: Vec::new(),
                image: picture.svg(field.w, field.h)?,
            });
        }
        if field.kind.is_shape() {
            let (w, h) = (field.w, field.h);
            let solid = field.kind == Kind::Line
                || field.filled
                || field.stroke_dots.saturating_mul(2) >= w.min(h);
            let stroke = if solid { 0 } else { field.stroke_dots };
            let inset = f64::from(stroke) / 2.0;
            let (inner_w, inner_h) = (w - stroke, h - stroke);
            let fill = if solid { "black" } else { "none" };
            let attrs = format!("fill='{fill}' stroke='black' stroke-width='{stroke}'");
            let shape = if let (Kind::Line, Some(diagonal)) = (field.kind, field.diagonal) {
                let thickness = field.stroke_dots;
                let radius = f64::from(thickness) / 2.;
                let (x1, x2) = (radius, f64::from(w) - radius);
                let (y1, y2) = match diagonal {
                    Diagonal::Down => (radius, f64::from(h) - radius),
                    Diagonal::Up => (f64::from(h) - radius, radius),
                };
                format!("<line x1='{x1}' y1='{y1}' x2='{x2}' y2='{y2}' stroke='black' stroke-width='{thickness}' stroke-linecap='round' shape-rendering='crispEdges'/>")
            } else if field.kind == Kind::Ellipse {
                format!(
                    "<ellipse cx='{}' cy='{}' rx='{}' ry='{}' {attrs}/>",
                    f64::from(w) / 2.0,
                    f64::from(h) / 2.0,
                    f64::from(inner_w) / 2.0,
                    f64::from(inner_h) / 2.0
                )
            } else {
                format!(
                    "<rect x='{inset}' y='{inset}' width='{inner_w}' height='{inner_h}' {attrs}/>"
                )
            };
            return Ok(Self { bounds:field.clone(), lines:Vec::new(), edit_lines:Vec::new(), image:format!("<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}'>{shape}</svg>") });
        }
        let content = materialize(&field.text, row, serial)?;
        if content.trim().is_empty() && field.detail_fields.is_empty() {
            return Ok(Self {
                bounds: field.clone(),
                lines: Vec::new(),
                edit_lines: Vec::new(),
                image: String::new(),
            });
        }
        let mut image = String::new();
        let bounds = match field.kind {
            Kind::Image | Kind::Line | Kind::Rectangle | Kind::Ellipse => unreachable!(),
            Kind::Text => return Self::text(field, row, &content, editing),
            Kind::Qr | Kind::Barcode => {
                let symbol = symbol::encode(field.kind, &content)?;
                let bounds = symbol.layout(field)?;
                let local = Field {
                    x: 0,
                    y: 0,
                    ..bounds.clone()
                };
                write!(
                    image,
                    "<svg xmlns='http://www.w3.org/2000/svg' width='{}' height='{}'>",
                    local.w, local.h
                )
                .unwrap();
                symbol.draw(&mut image, &local);
                image.push_str("</svg>");
                bounds
            }
        };
        Ok(Self {
            bounds,
            image,
            lines: Vec::new(),
            edit_lines: Vec::new(),
        })
    }
}

pub fn editor_art(
    field: &Field,
    row: &Row,
    serial: &str,
    index: usize,
) -> Result<(Field, String), String> {
    let art = Artwork::new(field, row, serial, index)?;
    Ok((art.bounds, art.image))
}

#[cfg(test)]
pub fn render_editor_item(field: &Field, row: &Row, serial: &str) -> Result<String, String> {
    Ok(editor_art(field, row, serial, 0)?.1)
}

pub fn check_overlap(items: &[(Field, Option<String>)]) -> Result<(), String> {
    // Only rasterize when a symbol shares space with another element. White
    // space between glyphs or in a loose legacy box introduces no printed dots.
    let art: Vec<_> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, (f, svg))| {
            if f.w > MAX_MEDIA_LENGTH_DOTS || f.h > MAX_MEDIA_WIDTH_DOTS {
                return None;
            }
            svg.as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| (f, s, idx))
        })
        .collect();
    let mut masks = vec![None; art.len()];
    for (i, target) in art
        .iter()
        .enumerate()
        .filter(|(_, a)| matches!(a.0.kind, Kind::Qr | Kind::Barcode))
    {
        let a = target.0;
        for (j, other) in art.iter().enumerate() {
            if i == j {
                continue;
            }
            let b = other.0;
            let (aw, ah) = a.footprint();
            let (bw, bh) = b.footprint();
            let x0 = a.x.max(b.x);
            let y0 = a.y.max(b.y);
            let x1 =
                a.x.saturating_add(i64::from(aw))
                    .min(b.x.saturating_add(i64::from(bw)));
            let y1 =
                a.y.saturating_add(i64::from(ah))
                    .min(b.y.saturating_add(i64::from(bh)));
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            for k in [i, j] {
                if masks[k].is_none() {
                    masks[k] = Some(crate::raster::ink_mask(art[k].1)?);
                }
            }
            let target_mask = masks[i].as_ref().unwrap();
            let other_mask = masks[j].as_ref().unwrap();
            for y in y0..y1 {
                for x in x0..x1 {
                    if other_mask[((y - b.y) * i64::from(bw) + (x - b.x)) as usize]
                        && !target_mask[((y - a.y) * i64::from(aw) + (x - a.x)) as usize]
                    {
                        return Err(format!(
                            "元素 {} 的墨点遮挡了元素 {} 的码图，请调整位置。",
                            other.2 + 1,
                            target.2 + 1
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Check the resolved element for this record against the same geometry as the print head.
#[cfg(test)]
pub fn outside_media(media: &Media, field: &Field, artwork: Option<&str>, shift: u32) -> bool {
    let mask = artwork.and_then(|svg| crate::raster::ink_mask(svg).ok());
    outside_mask(media, field, mask.as_deref(), shift)
}
pub(crate) fn outside_mask(
    media: &Media,
    field: &Field,
    mask: Option<&[bool]>,
    shift: u32,
) -> bool {
    let (width, height) = field.footprint();
    let (w, h) = media.canvas_size();
    if field.x < 0 || field.y < 0 || field.x >= i64::from(w) || field.y >= i64::from(h) {
        return true;
    }
    let Some(mask) = mask else {
        return false;
    };
    if field
        .x
        .checked_add(i64::from(width))
        .is_none_or(|end| end > i64::from(w))
        || field
            .y
            .checked_add(i64::from(height))
            .is_none_or(|end| end > i64::from(h))
    {
        return true;
    }
    let (left, top) = (field.x as u32, field.y as u32);
    let cut = media.effective_cut();
    if cut.radius_dots == 0
        && cut.regions_dots.is_empty()
        && left >= shift
        && left + width <= w + shift
    {
        return false;
    };
    mask.iter().enumerate().any(|(i, &black)| {
        let x = left + (i as u32 % width);
        let y = top + (i as u32 / width);
        black
            && x.checked_sub(shift)
                .is_none_or(|px| !cut.inside_die(px, y, w, h))
    })
}

pub fn render_svg(template: &Template, row: &Row, seq: &str) -> Result<String, String> {
    validate_template(template)?;
    let mut art = Vec::with_capacity(template.elements.len());
    for (i, field) in template.elements.iter().enumerate() {
        let item = Artwork::new(field, row, seq, i).map_err(|e| format!("元素 {}：{e}", i + 1))?;
        art.push(item);
    }
    Ok(sheet_svg(
        &template.media,
        art.iter().map(|item| (&item.bounds, item.image.as_str())),
    ))
}

/// An unfinished label can render the valid items even when print checks fail.
pub fn draft_svg(media: &Media, items: &[(Field, Option<String>)]) -> String {
    sheet_svg(
        media,
        items
            .iter()
            .filter_map(|(field, art)| art.as_deref().map(|svg| (field, svg))),
    )
}

fn sheet_svg<'a>(media: &Media, items: impl Iterator<Item = (&'a Field, &'a str)>) -> String {
    let (width, height) = media.canvas_size();
    let mut svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='{width}' height='{height}' viewBox='0 0 {width} {height}'><rect width='{width}' height='{height}' fill='white'/>");
    for (field, artwork) in items.filter(|(_, art)| !art.is_empty()) {
        write!(
            svg,
            "<g transform='translate({} {})'>{artwork}</g>",
            field.x, field.y
        )
        .unwrap();
    }
    svg.push_str("</svg>");
    svg
}

#[cfg(test)]
pub fn preflight(
    template: &Template,
    rows: &[Row],
    quantity: usize,
    seq: Sequence,
) -> Result<Vec<String>, String> {
    let count = if rows.is_empty() {
        quantity
    } else {
        rows.len()
    };
    if count == 0 || count > MAX_BATCH {
        return Err(format!("单批须为 1～{MAX_BATCH} 条。"));
    }
    let empty = Row::new();
    (0..count)
        .map(|i| {
            seq.at(i)
                .and_then(|s| render_svg(template, rows.get(i).unwrap_or(&empty), &s))
                .map_err(|e| format!("第 {} 张：{e}", i + 1))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thermal_text_editor_and_print_keep_every_native_dot() {
        let mut template = Template::example();
        template.elements.truncate(1);
        let field = &mut template.elements[0];
        field.text = "稳压 3.3 V · 10 kΩ".into();
        field.font_size = Some(12);
        (field.x, field.y) = (4, 4);
        let ink = crate::thermal_font::shape(&field.text, 16).unwrap();
        let row = Row::new();
        let (bounds, svg) = editor_art(field, &row, "", 0).unwrap();
        assert_eq!((bounds.w, bounds.h), (ink.width, ink.height));
        let editor = crate::raster::ink_mask(&svg).unwrap();
        let print =
            crate::raster::packed_p2(&render_svg(&template, &row, "").unwrap(), &template.media)
                .unwrap();
        assert!(ink.ink.iter().any(|&b| b != 0));
        let stride = ink.width.div_ceil(8) as usize;
        let (along, across) = template.media.canvas_size();
        for y in 0..across {
            for x in 0..along {
                let inside = (4..4 + ink.width).contains(&x) && (4..4 + ink.height).contains(&y);
                let black = inside
                    && ink.ink[(y - 4) as usize * stride + (x - 4) as usize / 8]
                        & (0x80 >> ((x - 4) % 8))
                        != 0;
                if inside {
                    assert_eq!(editor[((y - 4) * ink.width + x - 4) as usize], black);
                }
                {
                    let pin = (384 - across) / 2 + across - 1 - y;
                    let byte = print[(x * 48 + pin / 8) as usize];
                    assert_eq!(byte & (0x80 >> (pin % 8)) != 0, black);
                }
            }
        }
    }

    #[test]
    fn rotated_variable_text_and_codes_keep_the_anchor_for_each_record() {
        let mut f = Template::example().elements.remove(0);
        (f.x, f.y, f.w, f.h) = (87, 131, 65, 21);
        f.text = "{value}".into();
        f.font_size = Some(12);
        f.module_size = Some(1);
        for kind in [Kind::Text, Kind::Barcode, Kind::Qr] {
            f.kind = kind;
            for rotation in [0, 90, 180, 270] {
                f.rotation = rotation;
                let (w, h) = f.footprint();
                for value in ["A", "TLV75533PDBVR", "CW32L012C8U6-A1234"] {
                    let row = Row::from([("value".into(), value.into())]);
                    f.center_anchor = false;
                    let legacy = Artwork::new(&f, &row, "", 0).unwrap();
                    assert_eq!((legacy.bounds.x, legacy.bounds.y), (f.x, f.y));
                    f.center_anchor = true;
                    let centered = Artwork::new(&f, &row, "", 0).unwrap();
                    let (cw, ch) = centered.bounds.footprint();
                    assert!(
                        (2 * f.x + i64::from(w)).abs_diff(2 * centered.bounds.x + i64::from(cw))
                            <= 1
                    );
                    assert!(
                        (2 * f.y + i64::from(h)).abs_diff(2 * centered.bounds.y + i64::from(ch))
                            <= 1
                    );
                }
            }
        }
    }

    #[test]
    fn multiline_keeps_ink_size_and_blank_lines_before_element_rotation() {
        let mut f = Template::example().elements.remove(0);
        f.font_size = Some(12);
        f.text = "USB3320C".into();
        let single = Artwork::new(&f, &Row::new(), "", 0).unwrap();
        let dots = crate::raster::ink_mask(&single.image).unwrap();
        f.text = "USB3320C\r\n\nUSB3320C".into();
        let double = Artwork::new(&f, &Row::new(), "", 0).unwrap();
        let mask = crate::raster::ink_mask(&double.image).unwrap();
        assert_eq!(double.bounds.w, single.bounds.w);
        assert!(double.bounds.h >= 2 * single.bounds.h + 12);
        assert!(mask.starts_with(&dots) && mask.ends_with(&dots));
        assert!(mask[dots.len()..mask.len() - dots.len()]
            .iter()
            .all(|dot| !*dot));
        f.rotation = 270;
        let rotated = Artwork::new(&f, &Row::new(), "", 0).unwrap();
        assert_eq!(
            rotated.bounds.footprint(),
            (double.bounds.h, double.bounds.w)
        );
        f.auto_size = true;
        f.text.clear();
        assert!(Artwork::new(&f, &Row::new(), "", 0)
            .unwrap()
            .image
            .is_empty());
    }

    #[test]
    fn uncapped_text_grows_and_shrinks_in_its_box_without_changing_the_value() {
        let mut field = Template::example().elements.remove(0);
        field.text = "{型号}".into();
        field.auto_size = true;
        field.font_size = None;
        field.auto_wrap = Some(false);
        field.w = 213;
        field.h = 112;
        let size = |f: &Field, value: &str| {
            let row = Row::from([("型号".into(), value.into())]);
            let art = Artwork::new(f, &row, "", 0).unwrap();
            let line = &art.lines[0];
            assert_eq!(line.text, value);
            assert!(line.rect[2] <= i64::from(f.w) && line.rect[3] <= i64::from(f.h));
            assert!(art.edit_lines.is_empty());
            line.size
        };
        let roomy = size(&field, "SS8050");
        assert!(roomy > 32);
        let long = size(&field, "TLV75533PDBVR");
        assert!(long < roomy);
        field.w /= 2;
        assert!(size(&field, "SS8050") < roomy);
        field.w = 213;
        field.h /= 4;
        assert!(size(&field, "SS8050") < roomy);
        field.h = 112;
        field.font_size = Some(12);
        assert_eq!(size(&field, "SS8050"), 16);
        field.font_size = None;
        assert_eq!(size(&field, "SS8050"), roomy);
    }

    #[test]
    fn inline_mapping_distinguishes_repeated_wrapped_values_and_skips_the_heading() {
        let mut f = Template::example().elements.remove(0);
        f.text = "{型号}".into();
        f.detail_fields = vec!["品牌".into()];
        f.font_size = Some(24);
        f.w = 96;
        f.h = 160;
        f.breaks.insert("1234512345".into(), vec![5]);
        let row = Row::from([
            ("型号".into(), "1234512345".into()),
            ("品牌".into(), "TI".into()),
        ]);
        for angle in [0, 90, 180, 270] {
            f.rotation = angle;
            let art = Artwork::render(&f, &row, "", true).unwrap();
            let original = Artwork::new(&f, &row, "", 0).unwrap();
            assert_eq!(art.image, original.image);
            assert!(art.lines[0].heading);
            assert_eq!(art.edit_lines.len(), 2);
            for (n, line) in art.edit_lines.iter().enumerate() {
                assert_eq!((line.start, line.end), (n * 5, n * 5 + 5));
                assert_eq!(line.rect, art.lines[n + 1].rect);
                assert_eq!(line.carets.len(), 6);
            }
        }
    }

    #[test]
    fn terminal_caret_does_not_shift_fixed_ink() {
        let mut field = Template::example().elements.remove(0);
        field.center_anchor = true;
        field.font_size = Some(16);
        field.rotation = 90;
        field.text = "SS8050".into();
        let single = Artwork::render(&field, &Row::new(), "", true).unwrap();
        field.text.push('\n');
        let next = Artwork::render(&field, &Row::new(), "", true).unwrap();
        assert_eq!(single.edit_lines[0].rect, next.edit_lines[0].rect);
        assert_eq!(
            crate::raster::ink_mask(&single.image).unwrap(),
            crate::raster::ink_mask(&next.image).unwrap()
        );
        assert!(next.edit_lines[1].rect[0] < next.bounds.x);
    }

    #[test]
    fn inline_mapping_preserves_blank_lines_and_original_utf16_offsets() {
        let mut f = Template::example().elements.remove(0);
        f.text = "稳A\n\n稳A\n".into();
        f.w = 126;
        f.h = 96;
        f.font_size = Some(16);
        f.center_anchor = true;
        for fitted in [false, true] {
            f.auto_size = fitted;
            let art = Artwork::render(&f, &Row::new(), "", true).unwrap();
            let lines = &art.edit_lines;
            let spans: Vec<_> = lines.iter().map(|l| (l.start, l.end)).collect();
            assert_eq!(spans, [(0, 2), (3, 3), (4, 6), (7, 7)]);
            assert_eq!(lines[1].carets, [0.5]);
            assert_eq!(lines[3].carets, [0.5]);
            assert!(lines
                .windows(2)
                .all(|pair| pair[0].rect[1] < pair[1].rect[1]));
        }
    }

    #[test]
    fn fitted_text_preserves_explicit_breaks_and_only_wraps_on_request() {
        let mut f = Template::example().elements.remove(0);
        f.text = "power supply".into();
        f.auto_size = true;
        f.font_size = Some(24);
        f.w = 84;
        f.h = 72;
        let lines = |field: &Field| Artwork::new(field, &Row::new(), "", 0).unwrap().lines;
        let fitted = lines(&f);
        assert_eq!(
            fitted.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["power", "supply"]
        );
        f.auto_wrap = Some(false);
        let unwrapped = lines(&f);
        assert_eq!(unwrapped.len(), 1);
        assert!(unwrapped[0].size < fitted[0].size);
        f.text = "power\nsupply".into();
        assert_eq!(lines(&f), fitted);
        f.auto_size = false;
        f.detail_fields = vec!["品牌".into()];
        f.text = "CW32L012C8U6".into();
        f.breaks.insert(f.text.clone(), vec![4, 8]);
        assert_eq!(lines(&f).len(), 1);
        f.auto_wrap = Some(true);
        assert!(lines(&f).len() > 1);
    }

    #[test]
    fn rotated_text_image_and_barcode_keep_their_ink_after_template_roundtrip() {
        use base64::Engine;
        for kind in [Kind::Image, Kind::Text, Kind::Barcode] {
            let mut original = Template::example().elements.remove(0);
            original.kind = kind;
            original.w = 16;
            original.h = 8;
            original.text = "AB".into();
            original.module_size = Some(1);
            if kind == Kind::Image {
                let gray = base64::engine::general_purpose::STANDARD.encode([0u8, 255, 0, 0]);
                original.picture = Some(
                    serde_json::from_value(serde_json::json!({
                        "width":2, "height":2, "gray":gray,
                        "threshold":128, "dither":false, "invert":false
                    }))
                    .unwrap(),
                );
            }
            let row = Row::new();
            let (art, svg) = editor_art(&original, &row, "", 0).unwrap();
            let expected = crate::raster::ink_mask(&svg).unwrap();
            for t in 0..4 {
                let mut template = Template::default();
                let mut item = original.clone();
                item.rotation = (4 - t) % 4 * 90;
                template.elements.push(item);
                let restored: Template =
                    serde_json::from_slice(&serde_json::to_vec(&template).unwrap()).unwrap();
                let (f, svg) = editor_art(&restored.elements[0], &row, "", 0).unwrap();
                let pixels = crate::raster::ink_mask(&svg).unwrap();
                let (w, h) = f.footprint();
                for y in 0..h {
                    for x in 0..w {
                        let (sx, sy) = match t {
                            1 => (h - 1 - y, x),
                            2 => (w - 1 - x, h - 1 - y),
                            3 => (y, w - 1 - x),
                            _ => (x, y),
                        };
                        assert_eq!(
                            pixels[(y * w + x) as usize],
                            expected[(sy * art.w + sx) as usize],
                            "{kind:?} view {t}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn template_roundtrip_preserves_layer_paint_order() {
        let mut template = Template::default();
        for x in [11, 22, 33] {
            let mut item = Template::example().elements.remove(0);
            item.kind = Kind::Rectangle;
            item.y = 8;
            item.w = 84;
            item.h = 84;
            item.x = x;
            template.elements.push(item);
        }
        let ids: Vec<_> = template.elements.iter().map(|item| item.id).collect();
        template.elements.reverse();
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("layers.json");
        crate::storage::export_template(&file, &template).unwrap();
        let saved = crate::storage::import_template(&file).unwrap();
        assert_eq!(
            saved.elements.iter().map(|f| f.id).collect::<Vec<_>>(),
            [ids[2], ids[1], ids[0]]
        );
        let row = Row::new();
        let svg = render_svg(&saved, &row, "1").unwrap();
        let positions = [33, 22, 11].map(|x| svg.find(&format!("translate({x} 8)")).unwrap());
        assert!(positions[0] < positions[1] && positions[1] < positions[2]);
        let items: Vec<_> = saved
            .elements
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let (bounds, art) = editor_art(f, &row, "1", i).unwrap();
                (bounds, Some(art))
            })
            .collect();
        assert_eq!(draft_svg(&saved.media, &items), svg);
    }

    #[test]
    fn diagonal_lines_reach_both_ends_without_filling_their_box() {
        let mut f = Template::example().elements.remove(0);
        (f.kind, f.w, f.h) = (Kind::Line, 53, 31);
        for slope in [Diagonal::Down, Diagonal::Up] {
            f.diagonal = Some(slope);
            for width in [1, 2, 4] {
                f.stroke_dots = width;
                let (_, svg) = editor_art(&f, &Row::new(), "", 0).unwrap();
                let mask = crate::raster::ink_mask(&svg).unwrap();
                let (w, h) = (f.w as usize, f.h as usize);
                let i = (width / 2) as usize;
                let y = if slope == Diagonal::Down {
                    i
                } else {
                    h - i - 1
                };
                assert!(mask[y * w + i] && mask[(h - y - 1) * w + w - i - 1]);
                assert!(!mask[y * w + w - i - 1] && !mask[(h - y - 1) * w + i]);
                for x in 0..w {
                    assert!(
                        (0..h).any(|y| mask[y * w + x]),
                        "gap in {slope:?} at {x} with width {width}"
                    );
                }
            }
        }
    }

    #[test]
    fn shape_masks_preserve_edges_holes_and_rotation() {
        let mut f = Template::example().elements.remove(0);
        f.text.clear();
        (f.w, f.h) = (20, 10);
        for kind in [Kind::Line, Kind::Rectangle, Kind::Ellipse] {
            f.kind = kind;
            f.rotation = 90;
            f.filled = false;
            let (_, svg) = editor_art(&f, &Row::new(), "1", 0).unwrap();
            let mask = crate::raster::ink_mask(&svg).unwrap();
            assert_eq!(mask.len(), 200);
            assert_eq!(mask[10 * 10 + 5], kind == Kind::Line);
            assert!(mask.iter().any(|dot| *dot));
            f.filled = true;
            let (_, svg) = editor_art(&f, &Row::new(), "1", 0).unwrap();
            assert!(crate::raster::ink_mask(&svg).unwrap()[105]);
        }
    }

    #[test]
    fn template_form_uses_distinct_unescaped_variables_in_layout_order() {
        let mut t = Template::example();
        t.elements[0].text = "{{名称}} {编号}-{seq}".into();
        t.elements[1].text = "{批号}/{编号}".into();
        t.elements[2].text = "{批号}".into();
        assert_eq!(variable_names(&t), ["编号", "批号"]);
    }

    #[test]
    fn rotated_barcode_keeps_anchor_and_turns_each_ink_dot() {
        let mut field = Template::example()
            .elements
            .into_iter()
            .find(|f| f.kind == Kind::Barcode)
            .unwrap();
        field.text = "1234".into();
        let row = Row::new();
        let (base, svg) = editor_art(&field, &row, "", 0).unwrap();
        let mask = crate::raster::ink_mask(&svg).unwrap();
        let (w, h) = (base.w as usize, base.h as usize);
        for angle in [90, 180, 270] {
            field.rotation = angle;
            let (turned, svg) = editor_art(&field, &row, "", 0).unwrap();
            assert_eq!((turned.x, turned.y), (base.x, base.y));
            let result = crate::raster::ink_mask(&svg).unwrap();
            for y in 0..h {
                for x in 0..w {
                    let index = match angle {
                        90 => x * h + h - 1 - y,
                        180 => (h - 1 - y) * w + w - 1 - x,
                        _ => (w - 1 - x) * h + y,
                    };
                    assert_eq!(result[index], mask[y * w + x]);
                }
            }
        }
    }

    #[test]
    fn empty_elements_leave_the_print_raster_untouched_and_literal_hints_print() {
        let mut t = Template::example();
        t.elements.truncate(1);
        let mut row = Row::new();
        row.insert("code".into(), String::new());
        let raster = |t: &Template, row: &Row| {
            let svg = render_svg(t, row, "0001").unwrap();
            crate::raster::packed_p2(&svg, &t.media).unwrap()
        };
        let before = raster(&t, &row);
        for kind in [Kind::Text, Kind::Qr, Kind::Barcode] {
            let mut f = t.elements[0].clone();
            f.kind = kind;
            f.text = "{code}".into();
            f.rotation = 90;
            t.elements.push(f);
        }
        assert_eq!(raster(&t, &row), before);
        t.elements.drain(..1);
        for (kind, value) in [
            (Kind::Text, "输入文字"),
            (Kind::Qr, "输入二维码内容"),
            (Kind::Barcode, "ABC123"),
        ] {
            let f = &mut t.elements[0];
            f.kind = kind;
            f.x = 0;
            f.y = 0;
            f.w = 90;
            f.h = 48;
            f.rotation = 0;
            f.module_size = Some(1);
            t.elements.truncate(1);
            row.insert("code".into(), value.into());
            assert!(raster(&t, &row).iter().any(|&b| b != 0));
            row.insert("code".into(), String::new());
            assert!(raster(&t, &row).iter().all(|&b| b == 0));
        }
    }
    #[test]
    fn draft_uses_the_print_art_and_keeps_drawable_parts_of_unfinished_labels() {
        let mut template = Template::example();
        let row = Row::new();
        let items = |t: &Template| {
            t.elements
                .iter()
                .enumerate()
                .map(|(i, field)| match editor_art(field, &row, "0001", i) {
                    Ok((bounds, art)) => (bounds, Some(art)),
                    Err(_) => (field.clone(), None),
                })
                .collect::<Vec<_>>()
        };
        let original = render_svg(&template, &row, "0001").unwrap();
        assert_eq!(draft_svg(&template.media, &items(&template)), original);
        let mut missing = template.elements[0].clone();
        missing.text = "{missing}".into();
        template.elements.push(missing);
        assert!(render_svg(&template, &row, "0001").is_err());
        assert_eq!(draft_svg(&template.media, &items(&template)), original);

        template.elements.truncate(1);
        template.elements[0].x = 399;
        let clipped = draft_svg(&template.media, &items(&template));
        assert!(clipped.contains("translate(399 "));
        assert!(crate::raster::packed_p2(&clipped, &template.media).is_ok());
        assert_eq!(render_svg(&template, &row, "0001").unwrap(), clipped);
        template.elements[0].x = -4;
        let partial = render_svg(&template, &row, "0001").unwrap();
        assert!(crate::raster::packed_p2(&partial, &template.media)
            .unwrap()
            .iter()
            .any(|&b| b != 0));
        let blank = draft_svg(&template.media, &[]);
        assert!(crate::raster::packed_p2(&blank, &template.media)
            .unwrap()
            .iter()
            .all(|&byte| byte == 0));
    }

    #[test]
    fn both_p2_example_layouts_can_start_a_job() {
        for compact in [false, true] {
            let template = Template::p2_example(if compact {
                Media::p2_40x30()
            } else {
                Media::p2()
            });
            preflight(&template, &[], 1, Sequence::default()).unwrap();
        }
    }

    fn parse_csv(input: &str) -> Result<Vec<Row>, String> {
        let table = crate::table::Table::from_csv(input)?;
        let columns = table.match_columns(&table.headers);
        table.mapped_rows(&table.headers, &columns, &Row::new())
    }

    #[test]
    fn csv_sequence_and_mixed_arts_at_entry_point() {
        let rows = parse_csv("\u{feff}item,code\r\n\"A, B\",AB1\r\n物料,CD2\r\n").unwrap();
        let mut t = Template::example();
        t.elements[0].text = "{item} {seq}".into();
        t.elements[1].text = "{code}-{seq}".into();
        let job = preflight(
            &t,
            &rows,
            99,
            Sequence {
                start: 7,
                step: 2,
                pad: 3,
            },
        )
        .unwrap();
        assert_eq!(job.len(), 2);
        assert!(job[0].contains("A, B 007"));
        assert!(job[1].contains("物料 009"));
        assert!(job[1].contains("<path shape-rendering='crispEdges'"));
        assert_ne!(job[0], job[1]);
    }

    #[test]
    fn later_bad_row_aborts_entire_job() {
        let rows = parse_csv("code\nABC\n中文\n").unwrap();
        let mut t = Template::example();
        t.elements[1].text = "{code}".into();
        assert!(preflight(&t, &rows, 1, Sequence::default())
            .unwrap_err()
            .contains("第 2 张"));
    }

    #[test]
    fn placeholders_do_not_reexpand_csv_or_inject_xml() {
        let rows = parse_csv("a\n<g>{seq}</g>\n").unwrap();
        assert_eq!(
            materialize("{{{a}}}", &rows[0], "0001").unwrap(),
            "{<g>{seq}</g>}"
        );
        let t = Template {
            id: uuid::Uuid::new_v4(),
            name: "test".into(),
            area: Default::default(),
            media: Media::default(),
            elements: vec![Field {
                detail_fields: Vec::new(),
                diagonal: None,
                auto_size: false,
                auto_wrap: None,
                center_anchor: false,
                breaks: Default::default(),
                rotation: 0,
                stroke_dots: 1,
                filled: false,
                id: uuid::Uuid::new_v4(),
                picture: None,
                kind: Kind::Text,
                font_size: Some(22),
                module_size: None,
                text: "{a}".into(),
                x: 0,
                y: 0,
                w: 400,
                h: 15,
            }],
        };
        let svg = render_svg(&t, &rows[0], "0001").unwrap();
        assert!(svg.contains("&lt;g&gt;{seq}&lt;/g&gt;"));
    }

    #[test]
    fn text_ink_dimensions_follow_glyphs_at_the_specified_font_size() {
        let size = 32;
        let (wide, tall) = text_dimensions("WWW", size).unwrap();
        assert!(wide > text_dimensions("iii", size).unwrap().0);
        assert!(wide < text_dimensions("WWWW", size).unwrap().0);
        assert!(tall > text_dimensions("...", size).unwrap().1);
        assert!(text_dimensions("WWW", 64).unwrap().1 > tall);

        let mut template = Template::example();
        template.elements.truncate(1);
        let item = &mut template.elements[0];
        item.text = "WWW".into();
        item.w = 1;
        let (width, height) = text_dimensions(&item.text, item.text_size()).unwrap();
        let viewport = format!("width='{width}' height='{height}'");
        let row = Row::new();
        assert!(render_editor_item(item, &row, "1")
            .unwrap()
            .contains(&viewport));
        assert!(render_svg(&template, &row, "1")
            .unwrap()
            .contains(&viewport));
        template.elements[0].w = 300;
        assert!(render_svg(&template, &row, "1")
            .unwrap()
            .contains(&viewport));
    }

    #[test]
    fn checks_overflow_and_geometry() {
        assert!(Sequence {
            start: i64::MAX,
            step: 1,
            pad: 3
        }
        .at(1)
        .is_err());
        assert_eq!(
            Sequence {
                start: -2,
                step: 1,
                pad: 3
            }
            .at(0)
            .unwrap(),
            "-002"
        );
        let mut t = Template::example();
        t.elements[0].x = i64::MAX;
        assert!(preflight(&t, &[], 1, Sequence::default()).is_err());
        let mut t = Template::example();
        t.elements[2].x = t.elements[1].x;
        t.elements[2].y = 12;
        assert!(preflight(&t, &[], 2, Sequence::default()).is_ok());
        let mut t = Template::example();
        t.elements[2].w = 40;
        // The module size, rather than a stale saved width, controls new QR fields.
        assert!(preflight(&t, &[], 1, Sequence::default()).is_ok());
    }

    #[test]
    fn code_in_space_between_letters_only_conflicts_when_ink_covers_it() {
        let mut template = Template::example();
        template.elements.remove(1);
        let text = &mut template.elements[0];
        text.x = 0;
        text.y = 0;
        text.text = "H                H".into();
        text.font_size = Some(28);
        template.elements[1].module_size = Some(1);
        template.elements[1].x = 26;
        template.elements[1].y = 0;
        let row = Row::new();
        let (text_bounds, _) = editor_art(&template.elements[0], &row, "1", 0).unwrap();
        assert!(text_bounds.w > 26 + 21);
        assert!(render_svg(&template, &row, "1").is_ok());
        let warning = |t: &Template| {
            let items = t
                .elements
                .iter()
                .enumerate()
                .map(|(i, field)| {
                    let (bounds, svg) = editor_art(field, &row, "1", i).unwrap();
                    (bounds, Some(svg))
                })
                .collect::<Vec<_>>();
            check_overlap(&items)
        };
        assert!(warning(&template).is_ok());
        template.elements[1].x = 0;
        assert!(warning(&template).unwrap_err().contains("遮挡"));
        assert!(render_svg(&template, &row, "1").is_ok());
    }

    #[test]
    fn text_boxes_can_overlap_in_output() {
        let mut t = Template::example();
        t.elements.truncate(1);
        let mut caption = t.elements[0].clone();
        caption.x += 10;
        caption.text = "A".into();
        t.elements.push(caption);
        let pages = preflight(&t, &[], 1, Sequence::default()).unwrap();
        assert!(pages[0].contains(">A</title>"));
    }

    #[test]
    fn malformed_or_oversized_csv_invalid() {
        assert!(parse_csv("a,a\n1,2\n").is_err());
        assert!(parse_csv("a,b\na\n").is_err());
        assert!(parse_csv(&format!("a\n{}", "x\n".repeat(MAX_BATCH + 1))).is_err());
    }

    #[test]
    fn p2_media_accepts_wide_elements_in_preflight_and_editor() {
        let mut template = Template {
            media: Media::p2(),
            ..Template::example()
        };
        template.elements.truncate(1);
        template.elements[0].kind = Kind::Qr;
        template.elements[0].h = 160;
        assert!(template.media.supports_p2());
        let pages = preflight(&template, &[], 1, Sequence::default()).unwrap();
        assert!(pages[0].contains("viewBox='0 0 400 384'"));
        assert!(render_editor_item(&template.elements[0], &Row::new(), "0001").is_ok());

        template.media.printable_width_dots -= 1;
        assert!(template.media.validate().is_ok());
        assert!(template.media.supports_p2());
        template.media.width_mm = 58;
        assert!(!template.media.supports_p2());
    }

    #[test]
    fn media_change_clips_existing_layout() {
        let mut template = Template::example();
        template.media = Media {
            id: uuid::Uuid::new_v4(),
            dpi: DPI,
            cut: Default::default(),
            name: "窄标签，仅导出".into(),
            width_mm: 8,
            length_mm: 24,
            printable_width_dots: 64,
            printable_length_dots: 192,
        };
        assert!(preflight(&template, &[], 1, Sequence::default()).is_ok());
        template.elements.truncate(1);
        template.elements[0].w = 180;
        let svg = &preflight(&template, &[], 1, Sequence::default()).unwrap()[0];
        assert!(svg.contains("viewBox='0 0 192 64'"));
        template.media.printable_width_dots = 65;
        assert!(template.media.validate().unwrap_err().contains("超过纸面"));
        template.media.printable_width_dots = 385;
        assert!(template.media.validate().unwrap_err().contains("1～384"));
    }
}

#[cfg(test)]
#[test]
fn blank_default_and_cleanup_at_feed_edges() {
    assert!(Template::default().elements.is_empty());
    let media = &Media::default();
    let mut field = Template::example().elements.remove(0);
    field.x = 0;
    field.y = 10;
    field.w = 2;
    field.h = 1;
    let solid="<svg xmlns='http://www.w3.org/2000/svg' width='2' height='1'><rect width='2' height='1'/></svg>";
    let inset="<svg xmlns='http://www.w3.org/2000/svg' width='2' height='1'><rect x='1' width='1' height='1'/></svg>";
    assert!(outside_media(media, &field, Some(solid), 1));
    assert!(!outside_media(media, &field, Some(inset), 1));
    field.x = 120;
    assert!(!outside_media(media, &field, Some(solid), 1));
    field.x = i64::from(media.printable_length_dots);
    assert!(outside_media(media, &field, Some(solid), 1));
}
