//! Render label text on the printer's integer dot grid. Coordinates use a common baseline.
use crate::raster::{fonts, uses_cubic, CUBIC_NATIVE_SIZE, LABEL_FONT};
use freetype::{face::LoadFlag, Face, Library, RenderMode};
use resvg::usvg::{self, fontdb};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

pub(crate) struct TextRaster {
    pub width: u32,
    pub height: u32,
    /// One bit per dot, black = 1, most significant bit first, padded per row.
    pub ink: Vec<u8>,
}

pub(crate) fn measure(text: &str, size: u32, family: Option<&str>) -> Result<(u32, u32), String> {
    Ok(layout(text, size, family, fontdb::Weight::NORMAL)?.size())
}

/// Character boundaries in the tight ink box used by the break editor.
pub(crate) fn carets(text: &str, size: u32, family: Option<&str>) -> Result<Vec<f64>, String> {
    let line = layout(text, size, family, fontdb::Weight::NORMAL)?;
    let width = f64::from(line.right - line.left);
    Ok(line
        .carets
        .into_iter()
        .map(|x| ((x - f64::from(line.left)) / width).clamp(0., 1.))
        .collect())
}

pub(crate) fn shape(text: &str, size: u32, family: Option<&str>) -> Result<TextRaster, String> {
    render(text, size, family, fontdb::Weight::NORMAL)
}

#[cfg(feature = "desktop")]
pub(crate) fn bold_sample(text: &str, size: u32, family: &str) -> Result<TextRaster, String> {
    render(text, size, Some(family), fontdb::Weight::BOLD)
}

fn render(
    text: &str,
    size: u32,
    family: Option<&str>,
    weight: fontdb::Weight,
) -> Result<TextRaster, String> {
    let line = layout(text, size, family, weight)?;
    // Cubic 11 ships one weight. Only its calibration specimen extends ink by one head dot.
    let extra_dot = u32::from(weight == fontdb::Weight::BOLD && uses_cubic(family));
    let (width, height) = line.size();
    let width = width + extra_dot;
    let stride = width.div_ceil(8) as usize;
    let mut ink = vec![0; stride * height as usize];
    for (glyph, x, y) in &line.glyphs {
        let scale = line.scale;
        for &(start, end, row) in &glyph.runs {
            let left = ((x + start - line.left) * scale) as usize;
            let right = ((x + end - line.left) * scale) as usize;
            let top = ((y + row - line.top) * scale) as usize;
            for y in top..top + scale as usize {
                for x in left..right + extra_dot as usize {
                    ink[y * stride + x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
    }
    Ok(TextRaster { width, height, ink })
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
        let resize = f64::from(size) / f64::from(ppem);
        let scaled = |value: i32| (f64::from(value) * resize).round() as i32;
        face.load_glyph(index, LoadFlag::TARGET_MONO | LoadFlag::COLOR)
            .map_err(ft_error)?;
        let slot = face.glyph();
        slot.render_glyph(RenderMode::Mono).map_err(ft_error)?;
        let bitmap = slot.bitmap();
        let mut runs = Vec::new();
        let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        let pitch = bitmap.pitch();
        let data = bitmap.buffer();
        let mode = bitmap.pixel_mode().map_err(ft_error)?;
        let width = scaled(bitmap.width());
        let height = scaled(bitmap.rows());
        for y in 0..height {
            let sy = ((f64::from(y) + 0.5) / resize).floor() as i32;
            let sy = sy.min(bitmap.rows() - 1);
            let sy = if pitch < 0 {
                bitmap.rows() - 1 - sy
            } else {
                sy
            };
            let row = &data[(sy * pitch.abs()) as usize..];
            let ink = |x: i32| {
                use freetype::bitmap::PixelMode;
                let sx = (((f64::from(x) + 0.5) / resize).floor() as usize)
                    .min(bitmap.width() as usize - 1);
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
                let start = scaled(slot.bitmap_left()) + start;
                let end = scaled(slot.bitmap_left()) + x;
                let row = y - scaled(slot.bitmap_top());
                runs.push((start, end, row));
                l = l.min(start);
                r = r.max(end);
                t = t.min(row);
                b = row + 1;
            }
        }
        Ok(Self {
            advance: scaled((slot.advance().x / 64) as i32),
            bounds: (!runs.is_empty()).then_some((l, t, r, b)),
            runs,
        })
    }
}

struct Line {
    glyphs: Vec<(Rc<Glyph>, i32, i32)>,
    carets: Vec<f64>,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    scale: i32,
}

impl Line {
    fn new(scale: u32) -> Self {
        Self {
            glyphs: Vec::new(),
            carets: Vec::new(),
            left: i32::MAX,
            top: i32::MAX,
            right: i32::MIN,
            bottom: i32::MIN,
            scale: scale as i32,
        }
    }

    fn place(&mut self, glyph: Rc<Glyph>, x: i32, y: i32) {
        if let Some((l, t, r, b)) = glyph.bounds {
            self.left = self.left.min(x + l);
            self.right = self.right.max(x + r);
            self.top = self.top.min(y + t);
            self.bottom = self.bottom.max(y + b);
            self.glyphs.push((glyph, x, y));
        }
    }

    fn size(&self) -> (u32, u32) {
        (
            ((self.right - self.left) * self.scale) as u32,
            ((self.bottom - self.top) * self.scale) as u32,
        )
    }
}

struct Engine {
    library: Library,
    db: Arc<fontdb::Database>,
    cubic: fontdb::ID,
    faces: HashMap<fontdb::ID, Face>,
    fallback: HashMap<char, (fontdb::ID, u32)>,
    glyphs: HashMap<(fontdb::ID, u32, u32), Rc<Glyph>>,
    cached_bytes: usize,
}

impl Engine {
    fn new() -> Result<Self, String> {
        let db = fonts();
        let cubic = db
            .query(&fontdb::Query {
                families: &[fontdb::Family::Name(LABEL_FONT)],
                ..Default::default()
            })
            .ok_or("找不到内置俐方体")?;
        Ok(Self {
            library: Library::init().map_err(ft_error)?,
            db,
            cubic,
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

    fn glyph(&mut self, id: fontdb::ID, index: u32, size: u32) -> Result<Rc<Glyph>, String> {
        let key = (id, index, size);
        if let Some(g) = self.glyphs.get(&key) {
            return Ok(g.clone());
        }
        let g = Rc::new(Glyph::load(self.face(id)?, index, size)?);
        // Jobs and auto-fitting share this per-thread cache. Old jobs must not retain arbitrarily many glyphs.
        const CACHE_BYTES: usize = 2 * 1024 * 1024;
        let bytes = std::mem::size_of::<Glyph>()
            + g.runs.capacity() * std::mem::size_of::<(i32, i32, i32)>();
        if self.cached_bytes + bytes > CACHE_BYTES {
            self.glyphs.clear();
            self.cached_bytes = 0;
        }
        self.cached_bytes += bytes;
        self.glyphs.insert(key, g.clone());
        Ok(g)
    }

    fn cubic_glyph(&mut self, c: char) -> Result<(fontdb::ID, u32), String> {
        let cubic = self.cubic;
        if let Some(index) = self.face(cubic)?.get_char_index(c as usize) {
            return Ok((cubic, index));
        }
        if let Some(&hit) = self.fallback.get(&c) {
            return Ok(hit);
        }
        let select = usvg::FontResolver::default_fallback_selector();
        let id = select(c, &[cubic], &mut self.db).unwrap_or(cubic);
        let index = self.face(id)?.get_char_index(c as usize).unwrap_or(0);
        self.fallback.insert(c, (id, index));
        Ok((id, index))
    }

    fn cubic_spans(&mut self, text: &str) -> Result<String, String> {
        use unicode_segmentation::UnicodeSegmentation;
        let mut spans: Vec<(fontdb::ID, String)> = Vec::new();
        for cluster in text.graphemes(true) {
            let mut font = self.cubic;
            // Format controls affect the whole cluster but have no independent printing face.
            for c in cluster.chars().filter(|c| !matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')) {
                let (id, _) = self.cubic_glyph(c)?;
                if id != self.cubic { font=id; break; }
            }
            if spans.last().is_none_or(|(id, _)| *id != font) {
                spans.push((font, String::new()));
            }
            spans.last_mut().unwrap().1.push_str(cluster);
        }
        // Explicit, adjacent font spans keep complex shaping in the same text chunk.
        // usvg's implicit fallback would otherwise replace the full line when one glyph is missing.
        let mut xml = String::new();
        for (id, run) in spans {
            let face = self.db.face(id).ok_or("找不到补字字体")?;
            let name = crate::core::xml_text(&format!("{:?}", face.families[0].0));
            let run = crate::core::xml_text(&run);
            xml.push_str(&format!("<tspan font-family='{name}'>{run}</tspan>"));
        }
        Ok(xml)
    }

    // Cubic's label alphabet has independent glyphs and supplies its own proportional advances.
    fn simple_line(&mut self, text: &str, size: u32, line: &mut Line) -> Result<(), String> {
        let mut x = 0;
        for c in text.chars() {
            line.carets.push(f64::from(x));
            let (face, index) = self.cubic_glyph(c)?;
            let glyph = self.glyph(face, index, size)?;
            let advance = glyph.advance;
            line.place(glyph, x, 0);
            x += advance;
        }
        line.carets.push(f64::from(x));
        Ok(())
    }

    // Keep contextual shaping, marks, ligatures and bidi ordering from the document shaper.
    fn shaped_line(
        &mut self,
        text: &str,
        size: u32,
        family: &str,
        weight: fontdb::Weight,
        line: &mut Line,
    ) -> Result<(), String> {
        let explicit_spans = family == LABEL_FONT;
        let text = if explicit_spans {
            self.cubic_spans(text)?
        } else {
            crate::core::xml_text(text)
        };
        let family = if matches!(
            family,
            "sans-serif" | "serif" | "monospace" | "cursive" | "fantasy"
        ) {
            family.to_string()
        } else {
            crate::core::xml_text(&format!("{family:?}"))
        };
        let weight = weight.0;
        let source = format!("<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'><text font-family='{family}, {LABEL_FONT}, sans-serif' font-size='{size}' font-weight='{weight}' xml:space='preserve'>{text}</text></svg>");
        let mut opts = usvg::Options {
            fontdb: self.db.clone(),
            ..Default::default()
        };
        if explicit_spans {
            opts.font_resolver.select_fallback = Box::new(|_, _, _| None);
        }
        let tree = usvg::Tree::from_str(&source, &opts).map_err(|_| "文字排版失败。")?;
        let Some(usvg::Node::Text(shaped)) = tree.root().children().first() else {
            return Err("文字没有可显示字形".into());
        };
        let mut anchors = Vec::new();
        let mut count = 0;
        let mut end = 0;
        for g in shaped
            .layouted()
            .iter()
            .flat_map(|span| &span.positioned_glyphs)
        {
            let pos = g.transform();
            let (x, y) = (pos.tx.round() as i32, pos.ty.round() as i32);
            let glyph = self.glyph(g.font, u32::from(g.id.0), size)?;
            if !g.text.is_empty() {
                anchors.push((count, x));
                count += g.text.chars().count();
            }
            end = x + glyph.advance;
            line.place(glyph, x, y);
        }
        anchors.push((count, end));
        for pair in anchors.windows(2) {
            let ((a, x), (b, y)) = (pair[0], pair[1]);
            for index in a..b {
                line.carets
                    .push(f64::from(x) + f64::from(y - x) * (index - a) as f64 / (b - a) as f64);
            }
        }
        line.carets.push(f64::from(end));
        Ok(())
    }
}

fn layout(
    text: &str,
    size: u32,
    family: Option<&str>,
    weight: fontdb::Weight,
) -> Result<Line, String> {
    if text
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
    {
        return Err("文字只支持单行可打印字符。".into());
    }
    if size == 0 {
        return Err("字号须大于零".into());
    }
    let cubic = uses_cubic(family);
    let scale = if cubic && size % CUBIC_NATIVE_SIZE == 0 {
        size / CUBIC_NATIVE_SIZE
    } else {
        1
    };
    let target = size / scale;
    let mut line = Line::new(scale);
    thread_local! {
        static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
    }
    ENGINE.with_borrow_mut(|slot| -> Result<(), String> {
        if slot.is_none() {
            *slot = Some(Engine::new()?);
        }
        let engine = slot.as_mut().unwrap();
        if cubic && text.chars().all(independent_glyph) {
            engine.simple_line(text, target, &mut line)
        } else {
            let name = if cubic {
                LABEL_FONT
            } else {
                family.unwrap_or(LABEL_FONT)
            };
            engine.shaped_line(text, target, name, weight, &mut line)
        }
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

// Western label text and standalone CJK characters use Cubic's integral hinted advances.
// Combining marks, joiners, and scripts needing contextual shaping use the full shaper.
fn independent_glyph(c: char) -> bool {
    c.is_ascii()
        || matches!(c,
        '\u{00a0}'..='\u{02af}' | '\u{0370}'..='\u{03ff}' |
        '\u{2100}'..='\u{27bf}' | '\u{3000}'..='\u{3098}' |
        '\u{309b}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' |
        '\u{ff01}'..='\u{ff60}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn black(raster: &TextRaster, x: u32, y: u32) -> bool {
        let stride = raster.width.div_ceil(8) as usize;
        raster.ink[y as usize * stride + x as usize / 8] & (0x80 >> (x % 8)) != 0
    }

    #[test]
    fn three_equal_strokes_are_replicated_on_the_native_dot_grid() {
        let normal = shape("三", CUBIC_NATIVE_SIZE, None).unwrap();
        let doubled = shape("三", 2 * CUBIC_NATIVE_SIZE, Some("俐方体11号")).unwrap();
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
    fn part_number_carets_follow_hinted_advances_and_measure_matches_the_packed_ink() {
        let text = "IMIM";
        let line = shape(text, 12, None).unwrap();
        let stops = carets(text, 12, None).unwrap();
        assert_eq!(stops.len(), text.len() + 1);
        let points: Vec<_> = stops
            .iter()
            .map(|&t| (t * f64::from(line.width)).round() as i32)
            .collect();
        assert_eq!(points[2] - points[1], 10); // M and I have different native advances.
        assert_eq!(points[3] - points[2], 4);
        let missing = shape(text, 12, Some("nonexistent-font-a9e35fdf")).unwrap();
        assert_eq!(missing.ink, line.ink);
        assert_eq!(
            carets(text, 12, Some("nonexistent-font-a9e35fdf")).unwrap(),
            stops
        );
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

    #[test]
    fn a_missing_symbol_does_not_replace_neighboring_cubic_glyphs() {
        let mut engine = Engine::new().unwrap();
        let cubic = engine.cubic;
        assert!(engine
            .face(cubic)
            .unwrap()
            .get_char_index('♞' as usize)
            .is_none());
        let mut line = Line::new(1);
        engine.simple_line("M♞M", 12, &mut line).unwrap();
        let (id, index) = engine.fallback[&'♞'];
        let m = engine
            .face(cubic)
            .unwrap()
            .get_char_index('M' as usize)
            .unwrap();
        let expected = engine.glyph(cubic, m, 12).unwrap();
        let symbol = engine.glyph(id, index, 12).unwrap();
        assert!(Rc::ptr_eq(&line.glyphs[0].0, &expected));
        assert!(Rc::ptr_eq(&line.glyphs[1].0, &symbol));
        assert!(Rc::ptr_eq(&line.glyphs[2].0, &expected));
        let mut complex = Line::new(1);
        engine
            .shaped_line(
                "M♞e\u{301}",
                12,
                LABEL_FONT,
                fontdb::Weight::NORMAL,
                &mut complex,
            )
            .unwrap();
        assert!(Rc::ptr_eq(&complex.glyphs[0].0, &expected));
        if id != cubic {
            assert_eq!(
                engine.face(id).unwrap().get_char_index('♞' as usize),
                Some(index)
            );
        }
    }
}
