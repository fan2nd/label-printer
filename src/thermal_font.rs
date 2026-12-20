//! Render label text on the printer's integer dot grid. Coordinates use a common baseline.
use freetype::{face::LoadFlag, Face, Library, RenderMode};
use harfrust::{Feature, FontRef, ShapeOptions, ShaperData, Tag, UnicodeBuffer};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

const FONT: &[u8] = include_bytes!("../assets/fonts/SourceHanSansSC-Regular.otf");

pub(crate) struct TextRaster {
    pub width: u32,
    pub height: u32,
    /// One bit per dot, black = 1, most significant bit first, padded per row.
    pub ink: Vec<u8>,
    pub carets: Vec<f64>,
}

pub(crate) fn measure(text: &str, size: u32) -> Result<(u32, u32), String> {
    Ok(layout(text, size)?.size())
}

pub(crate) fn shape(text: &str, size: u32) -> Result<TextRaster, String> {
    shape_line(text, size, false)
}

/// The editing overlay uses the same hinted glyphs and tight bounds as the ink.
pub(crate) fn shape_line(text: &str, size: u32, editing: bool) -> Result<TextRaster, String> {
    let line = layout(text, size)?;
    let (width, height) = line.size();
    let stride = width.div_ceil(8) as usize;
    let mut ink = vec![0; stride * height as usize];
    for (glyph, x, y) in &line.glyphs {
        for &(start, end, row) in &glyph.runs {
            let left = (x + start - line.left) as usize;
            let right = (x + end - line.left) as usize;
            let row = (y + row - line.top) as usize;
            for x in left..right {
                ink[row * stride + x / 8] |= 0x80 >> (x % 8);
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
    // Coordinates of horizontal black runs relative to the pen, end-exclusive.
    runs: Vec<(i32, i32, i32)>,
    bounds: Option<(i32, i32, i32, i32)>,
}

fn ft_error(e: freetype::Error) -> String {
    format!("FreeType 字体处理失败：{e}")
}

impl Glyph {
    fn load(face: &Face<&[u8]>, index: u32, size: u32) -> Result<Self, String> {
        face.set_pixel_sizes(0, size).map_err(ft_error)?;
        face.load_glyph(index, LoadFlag::TARGET_MONO)
            .map_err(ft_error)?;
        let slot = face.glyph();
        slot.render_glyph(RenderMode::Mono).map_err(ft_error)?;
        let bitmap = slot.bitmap();
        let data = bitmap.buffer();
        let mut runs = Vec::new();
        let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for y in 0..bitmap.rows() {
            let row = &data[(y * bitmap.pitch()) as usize..];
            let black = |x: i32| row[x as usize / 8] & (0x80 >> (x % 8)) != 0;
            let mut x = 0;
            while x < bitmap.width() {
                if !black(x) {
                    x += 1;
                    continue;
                }
                let start = slot.bitmap_left() + x;
                while x < bitmap.width() && black(x) {
                    x += 1;
                }
                let end = slot.bitmap_left() + x;
                let row = y - slot.bitmap_top();
                runs.push((start, end, row));
                l = l.min(start);
                r = r.max(end);
                t = t.min(row);
                b = row + 1;
            }
        }
        Ok(Self {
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

    fn place(&mut self, glyph: Rc<Glyph>, x: i32, y: i32) {
        if let Some((l, t, r, b)) = glyph.bounds {
            self.left = self.left.min(x + l);
            self.right = self.right.max(x + r);
            self.top = self.top.min(y + t);
            self.bottom = self.bottom.max(y + b);
            self.glyphs.push((glyph, x, y));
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

struct Engine {
    face: Face<&'static [u8]>,
    font: FontRef<'static>,
    data: ShaperData,
    glyphs: HashMap<(u32, u32), Rc<Glyph>>,
    cached_bytes: usize,
}

impl Engine {
    fn new() -> Result<Self, String> {
        let font = FontRef::from_index(FONT, 0).map_err(|e| format!("无法读取思源黑体：{e}"))?;
        let face = Library::init()
            .map_err(ft_error)?
            .new_memory_face2(FONT, 0)
            .map_err(ft_error)?;
        Ok(Self {
            face,
            data: ShaperData::new(&font),
            font,
            glyphs: HashMap::new(),
            cached_bytes: 0,
        })
    }

    fn cache(&mut self, key: (u32, u32), glyph: Glyph) -> Rc<Glyph> {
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

    fn glyph(&mut self, index: u32, size: u32) -> Result<Rc<Glyph>, String> {
        let key = (index, size);
        if let Some(g) = self.glyphs.get(&key) {
            return Ok(g.clone());
        }
        let g = Glyph::load(&self.face, index, size)?;
        Ok(self.cache(key, g))
    }

    fn layout(&mut self, text: &str, size: u32, line: &mut Line) -> Result<(), String> {
        let mut features = vec![
            Feature::new(Tag::new(b"liga"), 0, ..),
            Feature::new(Tag::new(b"kern"), 0, ..),
        ];
        // Only ASCII uses half-width alternates. Applying hwid globally would
        // also narrow full-width digits and Chinese punctuation.
        let mut offset = 0;
        for run in text
            .as_bytes()
            .chunk_by(|a, b| a.is_ascii() == b.is_ascii())
        {
            let end = offset + run.len();
            if run[0].is_ascii() {
                features.push(Feature {
                    tag: Tag::new(b"hwid"),
                    value: 1,
                    start: offset as u32,
                    end: end as u32,
                });
            }
            offset = end;
        }
        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        let shaper = self.data.shaper(&self.font).build();
        let units = f64::from(shaper.units_per_em());
        let shaped = shaper.shape(buffer, ShapeOptions::new().features(&features));
        // Round absolute positions, so two half-width characters at an odd
        // pixel size still advance by exactly one ideograph.
        let dots = |value: i64| (value as f64 * f64::from(size) / units).round() as i32;
        let mut pen = 0i64;
        let mut chars = text.char_indices().peekable();
        for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            let at = info.cluster as usize;
            if info.glyph_id == 0 {
                let c = text[at..].chars().next().unwrap();
                return Err(format!(
                    "思源黑体缺少字符「{c}」(U+{:04X})，请更换该字符。",
                    c as u32
                ));
            }
            while chars.next_if(|(byte, _)| *byte <= at).is_some() {
                line.carets.push(f64::from(dots(pen)));
            }
            let glyph = self.glyph(info.glyph_id, size)?;
            line.place(
                glyph,
                dots(pen + i64::from(pos.x_offset)),
                -dots(i64::from(pos.y_offset)),
            );
            pen += i64::from(pos.x_advance);
        }
        line.carets
            .extend(std::iter::repeat_n(f64::from(dots(pen)), chars.count() + 1));
        Ok(())
    }
}

fn layout(text: &str, size: u32) -> Result<Line, String> {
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
        slot.as_mut().unwrap().layout(text, size, &mut line)
    })?;
    if line.glyphs.is_empty() {
        if text.trim().is_empty() {
            return Err("文字没有可显示字形，请检查文字内容。".into());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_ascii_has_half_width_advances_without_ligatures() {
        let ascii: String = (' '..='~').collect();
        for text in [ascii.as_str(), "ffi AV Wi 0O1Il", "TLV75533PDBVR"] {
            for size in [16, 23, 32] {
                let mixed = layout(&format!("中{text}，Ａ１中"), size).unwrap();
                let stops = &mixed.carets;
                assert_eq!(stops.len(), text.len() + 6);
                for i in 0..=text.len() {
                    let expected = (i as u32 * size).div_ceil(2);
                    assert_eq!(
                        stops[1 + i] - stops[1],
                        f64::from(expected),
                        "{text} at {i}"
                    );
                }
                for pair in stops[text.len() + 1..].windows(2).take(3) {
                    assert_eq!(pair[1] - pair[0], f64::from(size));
                }
            }
        }
    }

    #[test]
    fn missing_character_reports_the_problem_and_next_label_renders() {
        let error = shape("电阻🦀", 32).err().unwrap();
        assert!(error.contains("🦀") && error.contains("U+1F980"));
        let text = "稳压 3.3V · 10 kΩ ±1% 25°C 2µF 3μA ℃";
        for size in [16, 23, 32] {
            let line = shape(text, size).unwrap();
            assert!(line.ink.iter().any(|&byte| byte != 0));
            assert_eq!(measure(text, size).unwrap(), (line.width, line.height));
            assert_eq!(
                line.ink.len(),
                (line.width.div_ceil(8) * line.height) as usize
            );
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
}
