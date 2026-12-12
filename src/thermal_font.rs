//! Render label text on the printer's integer dot grid. Coordinates use a common baseline.
use crate::{
    bitmap_font::{Bitmap, Family},
    raster::{fonts, resolved_family, system_face, LABEL_FONT},
};
use freetype::{face::LoadFlag, Face, Library, RenderMode};
use resvg::usvg::{self, fontdb};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

pub(crate) struct TextRaster {
    pub width: u32,
    pub height: u32,
    /// One bit per dot, black = 1, most significant bit first, padded per row.
    pub ink: Vec<u8>,
    pub carets: Vec<f64>,
}

pub(crate) fn measure(text: &str, size: u32, family: Option<&str>) -> Result<(u32, u32), String> {
    Ok(layout(text, size, family)?.size())
}

pub(crate) fn shape(text: &str, size: u32, family: Option<&str>) -> Result<TextRaster, String> {
    shape_line(text, size, family, false)
}

/// The editing overlay uses the same hinted glyphs and tight bounds as the ink.
pub(crate) fn shape_line(
    text: &str,
    size: u32,
    family: Option<&str>,
    editing: bool,
) -> Result<TextRaster, String> {
    let line = layout(text, size, family)?;
    let (width, height) = line.size();
    let stride = width.div_ceil(8) as usize;
    let mut ink = vec![0; stride * height as usize];
    for (glyph, x, y, scale) in &line.glyphs {
        for &(start, end, row) in &glyph.runs {
            let left = (x + start * scale - line.left) as usize;
            let right = (x + end * scale - line.left) as usize;
            let y = (y + row * scale - line.top) as usize;
            for row in y..y + *scale as usize {
                for x in left..right {
                    ink[row * stride + x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
    }
    let carets = if editing {
        line.utf16_stops(text)
    } else {
        Vec::new()
    };
    Ok(TextRaster {
        width,
        height,
        ink,
        carets,
    })
}

struct Glyph {
    advance: i32,
    // Coordinates of horizontal black runs relative to the pen, end-exclusive.
    runs: Vec<(i32, i32, i32)>,
    bounds: Option<(i32, i32, i32, i32)>,
}

fn ft_error(e: freetype::Error) -> String {
    format!("FreeType 字体处理失败：{e}")
}

impl Glyph {
    fn load(face: &Face, index: u32, size: u32) -> Result<Self, String> {
        let ppem = match face.set_pixel_sizes(0, size) {
            Ok(()) => size,
            Err(freetype::Error::InvalidPixelSize) if face.has_fixed_sizes() => {
                // Bitmap-only system fonts can only be opened at one of their baked strikes.
                let mut closest = None;
                for index in 0..face.raw().num_fixed_sizes.into() {
                    face.select_size(index).map_err(ft_error)?;
                    let ppem = u32::from(face.size_metrics().ok_or("字体缺少字号数据")?.y_ppem);
                    if ppem > 0
                        && closest.is_none_or(|(_, best): (i32, u32)| {
                            ppem.abs_diff(size) < best.abs_diff(size)
                        })
                    {
                        closest = Some((index, ppem));
                    }
                }
                let (index, ppem) = closest.ok_or("字体缺少可用点阵字号")?;
                face.select_size(index).map_err(ft_error)?;
                ppem
            }
            Err(e) => return Err(ft_error(e)),
        };
        face.load_glyph(index, LoadFlag::TARGET_MONO | LoadFlag::COLOR)
            .map_err(ft_error)?;
        let slot = face.glyph();
        slot.render_glyph(RenderMode::Mono).map_err(ft_error)?;
        Ok(Self::from_bitmap(&Bitmap::capture(slot)?, size, ppem))
    }

    fn from_bitmap(bitmap: &Bitmap, size: u32, ppem: u32) -> Self {
        let resize = f64::from(size) / f64::from(ppem);
        let scaled = |value: i32| (f64::from(value) * resize).round() as i32;
        let mut runs = Vec::new();
        let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        let pitch = bitmap.pitch;
        let data = &bitmap.data;
        let mode = bitmap.mode;
        let width = scaled(bitmap.width);
        let height = scaled(bitmap.height);
        for y in 0..height {
            let sy = ((f64::from(y) + 0.5) / resize).floor() as i32;
            let sy = sy.min(bitmap.height - 1);
            let sy = if pitch < 0 {
                bitmap.height - 1 - sy
            } else {
                sy
            };
            let row = &data[(sy * pitch.abs()) as usize..];
            let ink = |x: i32| {
                use freetype::bitmap::PixelMode;
                let sx = (((f64::from(x) + 0.5) / resize).floor() as usize)
                    .min(bitmap.width as usize - 1);
                match mode {
                    PixelMode::Mono => row[sx / 8] & (0x80 >> (sx % 8)) != 0,
                    PixelMode::Gray => row[sx] >= 128,
                    PixelMode::Gray2 => row[sx / 4] & (0x80 >> (sx % 4 * 2)) != 0,
                    PixelMode::Gray4 => row[sx / 2] & (0x80 >> (sx % 2 * 4)) != 0,
                    PixelMode::Bgra => {
                        let p = &row[sx * 4..sx * 4 + 4];
                        // FreeType supplies premultiplied BGRA. Composite on the white paper.
                        114 * u32::from(p[0])
                            + 587 * u32::from(p[1])
                            + 299 * u32::from(p[2])
                            + 1000 * u32::from(255 - p[3])
                            < 128_000
                    }
                    _ => false,
                }
            };
            let mut x = 0;
            while x < width {
                if !ink(x) {
                    x += 1;
                    continue;
                }
                let start = x;
                x += 1;
                while x < width && ink(x) {
                    x += 1;
                }
                let start = scaled(bitmap.left) + start;
                let end = scaled(bitmap.left) + x;
                let row = y - scaled(bitmap.top);
                runs.push((start, end, row));
                l = l.min(start);
                r = r.max(end);
                t = t.min(row);
                b = row + 1;
            }
        }
        Self {
            advance: scaled(bitmap.advance),
            bounds: (!runs.is_empty()).then_some((l, t, r, b)),
            runs,
        }
    }
}

struct Line {
    glyphs: Vec<(Rc<Glyph>, i32, i32, i32)>,
    carets: Vec<f64>,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Line {
    fn new() -> Self {
        Self {
            glyphs: Vec::new(),
            carets: Vec::new(),
            left: i32::MAX,
            top: i32::MAX,
            right: i32::MIN,
            bottom: i32::MIN,
        }
    }

    fn place(&mut self, glyph: Rc<Glyph>, x: i32, y: i32, scale: i32) {
        if let Some((l, t, r, b)) = glyph.bounds {
            self.left = self.left.min(x + l * scale);
            self.right = self.right.max(x + r * scale);
            self.top = self.top.min(y + t * scale);
            self.bottom = self.bottom.max(y + b * scale);
            self.glyphs.push((glyph, x, y, scale));
        }
    }

    // Browser selectionStart/End count UTF-16 code units. All offsets inside
    // one grapheme share its start so the caret never splits a composed glyph.
    fn utf16_stops(&self, text: &str) -> Vec<f64> {
        use unicode_segmentation::UnicodeSegmentation;
        let width = f64::from(self.right - self.left);
        let mut stops = Vec::with_capacity(text.len() + 1);
        let mut scalar = 0;
        for cluster in text.graphemes(true) {
            let pen = self
                .carets
                .get(scalar)
                .copied()
                .unwrap_or(f64::from(self.right));
            let stop = ((pen - f64::from(self.left)) / width).clamp(0., 1.);
            stops.extend(std::iter::repeat_n(stop, cluster.encode_utf16().count()));
            scalar += cluster.chars().count();
        }
        stops.push(1.);
        stops
    }

    fn size(&self) -> (u32, u32) {
        (
            (self.right - self.left) as u32,
            (self.bottom - self.top) as u32,
        )
    }
}

#[derive(Hash, PartialEq, Eq)]
enum GlyphKey {
    Bitmap(Family, char, u32),
    System(fontdb::ID, u32, u32),
}

struct Engine {
    library: Library,
    db: Arc<fontdb::Database>,
    faces: HashMap<fontdb::ID, Face>,
    fallback: HashMap<char, fontdb::ID>,
    glyphs: HashMap<GlyphKey, Rc<Glyph>>,
    cached_bytes: usize,
}

impl Engine {
    fn new() -> Result<Self, String> {
        let db = fonts();
        Ok(Self {
            library: Library::init().map_err(ft_error)?,
            db,
            faces: HashMap::new(),
            fallback: HashMap::new(),
            glyphs: HashMap::new(),
            cached_bytes: 0,
        })
    }

    fn face(&mut self, id: fontdb::ID) -> Result<&Face, String> {
        if !self.faces.contains_key(&id) {
            let (source, index) = self.db.face_source(id).ok_or("找不到字形所属的字体")?;
            let face = match source {
                fontdb::Source::Binary(data) => self
                    .library
                    .new_memory_face(data.as_ref().as_ref().to_vec(), index as isize),
                fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => {
                    self.library.new_face(path, index as isize)
                }
            }
            .map_err(ft_error)?;
            self.faces.insert(id, face);
        }
        Ok(&self.faces[&id])
    }

    fn cache(&mut self, key: GlyphKey, glyph: Glyph) -> Rc<Glyph> {
        let g = Rc::new(glyph);
        // Keep per-thread caches bounded when fitting many different records.
        const CACHE_BYTES: usize = 2 * 1024 * 1024;
        let bytes = std::mem::size_of::<Glyph>()
            + g.runs.capacity() * std::mem::size_of::<(i32, i32, i32)>();
        if self.cached_bytes + bytes > CACHE_BYTES {
            self.glyphs.clear();
            self.cached_bytes = 0;
        }
        self.cached_bytes += bytes;
        self.glyphs.insert(key, g.clone());
        g
    }

    fn glyph(&mut self, id: fontdb::ID, index: u32, size: u32) -> Result<Rc<Glyph>, String> {
        let key = GlyphKey::System(id, index, size);
        if let Some(g) = self.glyphs.get(&key) {
            return Ok(g.clone());
        }
        let g = Glyph::load(self.face(id)?, index, size)?;
        Ok(self.cache(key, g))
    }

    fn bitmap(
        &mut self,
        family: Family,
        c: char,
        size: u32,
    ) -> Result<Option<(Rc<Glyph>, i32)>, String> {
        let Some((family, bitmap, ppem)) = family.resolve(size, c)? else {
            return Ok(None);
        };
        // Searching a box without a user cap can visit every exact multiple.
        // Cache just the native glyph. Multiply its metrics during measurement,
        // then expand runs only when the final size is actually painted.
        let scale = if size % ppem == 0 { size / ppem } else { 1 };
        let grid = size / scale;
        let key = GlyphKey::Bitmap(family, c, grid);
        let glyph = match self.glyphs.get(&key) {
            Some(g) => g.clone(),
            None => self.cache(key, Glyph::from_bitmap(bitmap, grid, ppem)),
        };
        Ok(Some((glyph, scale as i32)))
    }

    fn fallback_face(&mut self, c: char) -> Result<fontdb::ID, String> {
        if let Some(&id) = self.fallback.get(&c) {
            return Ok(id);
        }
        let base = system_face(&self.db, "sans-serif")
            .or_else(|| self.db.faces().next().map(|f| f.id))
            .ok_or_else(|| format!("没有可用字体显示 {c}"))?;
        let id = if self.face(base)?.get_char_index(c as usize).is_some() {
            base
        } else {
            usvg::FontResolver::default_fallback_selector()(c, &[base], &mut self.db)
                .unwrap_or(base)
        };
        self.fallback.insert(c, id);
        Ok(id)
    }

    // Keep grapheme clusters together. A missing character changes just its own
    // run, even if the substitute face also covers the surrounding characters.
    fn layout(&mut self, text: &str, size: u32, name: &str, line: &mut Line) -> Result<(), String> {
        use unicode_segmentation::UnicodeSegmentation;
        let chosen = Family::named(name);
        let manual = if name == LABEL_FONT || chosen.is_some() {
            None
        } else {
            system_face(&self.db, name)
        };
        let mut pen = 0;
        let mut span = None;
        for (at, cluster) in text.grapheme_indices(true) {
            let c = cluster.chars().next().unwrap();
            let supported = if let Some(id) = manual {
                let face = self.face(id)?;
                cluster
                    .chars()
                    .all(|c| format_control(c) || face.get_char_index(c as usize).is_some())
            } else {
                false
            };
            let ink = if !supported && cluster.len() == c.len_utf8() {
                let family = chosen.unwrap_or_else(|| Family::preferred(c));
                self.bitmap(family, c, size)?
            } else {
                None
            };
            let system = if ink.is_some() {
                None
            } else if supported {
                manual
            } else {
                Some(self.fallback_face(c)?)
            };
            if let Some((start, id)) = span {
                if Some(id) == system {
                    continue;
                }
                pen = self.shaped_run(&text[start..at], size, id, pen, line)?;
                span = None;
            }
            if let Some((g, scale)) = ink {
                line.carets.push(f64::from(pen));
                let advance = g.advance * scale;
                line.place(g, pen, 0, scale);
                pen += advance;
            } else if let Some(id) = system {
                span = Some((at, id));
            }
        }
        if let Some((start, id)) = span {
            pen = self.shaped_run(&text[start..], size, id, pen, line)?
        }
        line.carets.push(f64::from(pen));
        Ok(())
    }

    fn shaped_run(
        &mut self,
        text: &str,
        size: u32,
        id: fontdb::ID,
        origin: i32,
        line: &mut Line,
    ) -> Result<i32, String> {
        // A space can be the only supported cluster between two substitutions.
        // The SVG shaper drops inkless runs, so keep their advances here.
        if text.chars().all(char::is_whitespace) {
            let mut pen = origin;
            for c in text.chars() {
                line.carets.push(f64::from(pen));
                let index = self
                    .face(id)?
                    .get_char_index(c as usize)
                    .unwrap_or_default();
                pen += self.glyph(id, index, size)?.advance;
            }
            return Ok(pen);
        }
        let text = crate::core::xml_text(text);
        let source = format!("<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'><text font-size='{size}' xml:space='preserve'>{text}</text></svg>");
        let mut opts = usvg::Options {
            fontdb: self.db.clone(),
            ..Default::default()
        };
        // The font has already been matched by ID. Passing display names through
        // CSS would lose names containing punctuation or standalone numbers.
        opts.font_resolver.select_font = Box::new(move |_, _| Some(id));
        opts.font_resolver.select_fallback = Box::new(|_, _, _| None);
        let tree = usvg::Tree::from_str(&source, &opts).map_err(|_| "文字排版失败。")?;
        let Some(usvg::Node::Text(shaped)) = tree.root().children().first() else {
            return Err("文字没有可显示字形".into());
        };
        let mut anchors = Vec::new();
        let mut count = 0;
        let mut end = origin;
        for g in shaped
            .layouted()
            .iter()
            .flat_map(|span| &span.positioned_glyphs)
        {
            let pos = g.transform();
            let (x, y) = (origin + pos.tx.round() as i32, pos.ty.round() as i32);
            let glyph = self.glyph(g.font, u32::from(g.id.0), size)?;
            if !g.text.is_empty() {
                anchors.push((count, x));
                count += g.text.chars().count();
            }
            end = x + glyph.advance;
            line.place(glyph, x, y, 1);
        }
        anchors.push((count, end));
        for pair in anchors.windows(2) {
            let ((a, x), (b, y)) = (pair[0], pair[1]);
            for index in a..b {
                line.carets
                    .push(f64::from(x) + f64::from(y - x) * (index - a) as f64 / (b - a) as f64);
            }
        }
        Ok(end)
    }
}

fn layout(text: &str, size: u32, family: Option<&str>) -> Result<Line, String> {
    if text
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
    {
        return Err("文字只支持单行可打印字符。".into());
    }
    if size == 0 {
        return Err("字号须大于零".into());
    }
    let mut line = Line::new();
    thread_local! {
        static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
    }
    ENGINE.with_borrow_mut(|slot| -> Result<(), String> {
        if slot.is_none() {
            *slot = Some(Engine::new()?);
        }
        slot.as_mut()
            .unwrap()
            .layout(text, size, resolved_family(family), &mut line)
    })?;
    if line.glyphs.is_empty() {
        if text.trim().is_empty() {
            return Err("文字没有可显示字形，请检查内容和系统字体。".into());
        }
        // At very small sizes an open counter or a punctuation mark may leave no black dots.
        // Keep the actual empty bitmap representable in PNG and automatic sizing.
        line.left = 0;
        line.top = 0;
        line.right = 1;
        line.bottom = 1;
    }
    if let Some(first) = line.carets.first_mut() {
        *first = f64::from(line.left);
    }
    if let Some(last) = line.carets.last_mut() {
        *last = f64::from(line.right);
    }
    Ok(line)
}

fn format_control(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn black(raster: &TextRaster, x: u32, y: u32) -> bool {
        let stride = raster.width.div_ceil(8) as usize;
        raster.ink[y as usize * stride + x as usize / 8] & (0x80 >> (x % 8)) != 0
    }

    #[test]
    fn mixed_line_uses_the_chosen_strikes_and_one_baseline() {
        use crate::bitmap_font::{TERMINUS_NAME, WQY_NAME};
        let text = "稳压，A08Ωμ±°";
        for size in [12, 14, 16, 24, 28, 32] {
            let mixed = layout(text, size, None).unwrap();
            assert_eq!(mixed.glyphs.len(), text.chars().count());
            for ((g, _, y, _), c) in mixed.glyphs.iter().zip(text.chars()) {
                let family = if "稳压，".contains(c) {
                    WQY_NAME
                } else {
                    TERMINUS_NAME
                };
                let single = layout(&c.to_string(), size, Some(family)).unwrap();
                assert!(Rc::ptr_eq(g, &single.glyphs[0].0), "{c} at {size}");
                assert_eq!(*y, 0);
            }
        }
        let a = shape("0O1Il", 16, Some(TERMINUS_NAME)).unwrap();
        let b = shape("0O1Il", 16, Some(WQY_NAME)).unwrap();
        assert_ne!(a.ink, b.ink);
        let han = shape("稳压芯片", 16, Some(TERMINUS_NAME)).unwrap();
        assert_eq!(han.ink, shape("稳压芯片", 16, Some(WQY_NAME)).unwrap().ink);
        assert_eq!(Family::Terminus.resolve(24, 'A').unwrap().unwrap().2, 24);
        assert_eq!(Family::Wqy.resolve(24, '稳').unwrap().unwrap().2, 12);
    }

    #[test]
    fn missing_han_does_not_replace_manual_latin_runs() {
        let mut engine = Engine::new().unwrap();
        let mut tested = 0;
        for name in crate::raster::font_families() {
            let Some(id) = system_face(&engine.db, name) else {
                continue;
            };
            let face = engine.face(id).unwrap();
            let Some(a) = face.get_char_index('A' as usize) else {
                continue;
            };
            if face.get_char_index('稳' as usize).is_some()
                || face.get_char_index(' ' as usize).is_none()
            {
                continue;
            }
            let latin = engine.glyph(id, a, 16).unwrap();
            let (han, _) = engine.bitmap(Family::Wqy, '稳', 16).unwrap().unwrap();
            let mut line = Line::new();
            engine.layout("A稳 稳A", 16, name, &mut line).unwrap();
            assert_eq!(line.glyphs.len(), 4, "{name}");
            for (index, expected) in [&latin, &han, &han, &latin].iter().enumerate() {
                assert!(
                    Rc::ptr_eq(&line.glyphs[index].0, expected),
                    "{name} at {index}"
                );
            }
            assert!(line.glyphs[2].1 - line.glyphs[1].1 > han.advance, "{name}");
            assert_eq!(line.carets.len(), 6, "{name}");
            tested += 1;
            if tested == 2 {
                break;
            }
        }
    }

    #[test]
    fn three_equal_strokes_are_replicated_on_the_native_dot_grid() {
        let normal = shape("三", 12, None).unwrap();
        let doubled = shape("三", 24, None).unwrap();
        let middle = normal.width / 2;
        let stroke_rows: Vec<_> = (0..normal.height)
            .filter(|&y| black(&normal, middle, y))
            .collect();
        assert_eq!(stroke_rows.len(), 3);
        assert!(stroke_rows.windows(2).all(|rows| rows[1] > rows[0] + 1));
        assert_eq!(
            (doubled.width, doubled.height),
            (2 * normal.width, 2 * normal.height)
        );
        for y in 0..doubled.height {
            for x in 0..doubled.width {
                assert_eq!(black(&doubled, x, y), black(&normal, x / 2, y / 2));
            }
        }
    }

    #[test]
    fn browser_carets_do_not_split_supplementary_or_combining_characters() {
        let mut line = Line::new();
        line.left = 0;
        line.right = 40;
        line.carets = vec![0., 10., 20., 25., 30., 40.];
        assert_eq!(
            line.utf16_stops("A𠮷e\u{301}Z"),
            [0., 0.25, 0.25, 0.5, 0.5, 0.75, 1.]
        );
    }

    #[test]
    fn part_number_carets_follow_hinted_advances_and_measure_matches_the_packed_ink() {
        let text = "IMIM";
        let line = shape_line(text, 12, None, true).unwrap();
        let stops = &line.carets;
        assert_eq!(stops.len(), text.len() + 1);
        let points: Vec<_> = stops
            .iter()
            .map(|&t| (t * f64::from(line.width)).round() as i32)
            .collect();
        assert_eq!(points[2] - points[1], 6);
        assert_eq!(points[3] - points[2], 6);
        let missing = shape_line(text, 12, Some("nonexistent-font-a9e35fdf"), true).unwrap();
        assert_eq!(missing.ink, line.ink);
        assert_eq!(&missing.carets, stops);
        for size in [1, 8, 12, 16, 20, 24] {
            let line = shape("· SSD 100 Ω", size, None).unwrap();
            assert_eq!(
                measure("· SSD 100 Ω", size, None).unwrap(),
                (line.width, line.height)
            );
            assert_eq!(
                line.ink.len(),
                (line.width.div_ceil(8) * line.height) as usize
            );
        }
        assert!(shape("·", 1, None)
            .unwrap()
            .ink
            .iter()
            .all(|&byte| byte == 0));
    }
}
