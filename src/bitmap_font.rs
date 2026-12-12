//! Native printer-dot fonts. Each strike is decoded once, shared by all preview and print workers.
use flate2::read::GzDecoder;
use freetype::{bitmap::PixelMode, face::LoadFlag, Library};
use std::{collections::HashMap, io::Read, sync::OnceLock};

include!(concat!(env!("OUT_DIR"), "/bitmap_fonts.rs"));

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Family {
    Wqy,
    Terminus,
}

pub(crate) const WQY_NAME: &str = "WenQuanYi Bitmap Song";
pub(crate) const TERMINUS_NAME: &str = "Terminus";

type Strike = HashMap<char, Bitmap>;
type Cache = OnceLock<Result<Strike, String>>;
static CHINESE: [Cache; WQY.len()] = [const { Cache::new() }; WQY.len()];
static LATIN: [Cache; TERMINUS.len()] = [const { Cache::new() }; TERMINUS.len()];

impl Family {
    pub fn named(name: &str) -> Option<Self> {
        match name {
            WQY_NAME | "WQY" | "文泉驿点阵宋体" => Some(Self::Wqy),
            TERMINUS_NAME => Some(Self::Terminus),
            _ => None,
        }
    }

    pub fn preferred(c: char) -> Self {
        if c.is_ascii()
            || matches!(c, '\u{00a0}'..='\u{02af}' | '\u{0370}'..='\u{03ff}' | '\u{0400}'..='\u{04ff}' | '−' | 'Ω' | '‰' | '≤' | '≥')
        {
            Self::Terminus
        } else {
            Self::Wqy
        }
    }

    fn other(self) -> Self {
        match self {
            Self::Wqy => Self::Terminus,
            Self::Terminus => Self::Wqy,
        }
    }

    fn strikes(self) -> &'static [(u32, &'static [u8])] {
        match self {
            Self::Wqy => WQY,
            Self::Terminus => TERMINUS,
        }
    }

    pub fn exact(self, size: u32) -> bool {
        self.strikes().iter().any(|(native, _)| size % native == 0)
    }

    fn index(self, size: u32) -> usize {
        let sizes = self.strikes();
        // Prefer a native strike, then the largest exact divisor. For a manual
        // in-between size use the nearest grid and quantize only once.
        sizes
            .iter()
            .rposition(|(n, _)| size % n == 0)
            .unwrap_or_else(|| {
                sizes
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, (n, _))| n.abs_diff(size))
                    .unwrap()
                    .0
            })
    }

    /// Return the same face and grid to the size search and the renderer.
    pub fn resolve(
        self,
        size: u32,
        c: char,
    ) -> Result<Option<(Self, &'static Bitmap, u32)>, String> {
        if independent_glyph(c) {
            for family in [self, self.other()] {
                if let Some((bitmap, ppem)) = family.lookup(size, c)? {
                    return Ok(Some((family, bitmap, ppem)));
                }
            }
        }
        Ok(None)
    }

    fn lookup(self, size: u32, c: char) -> Result<Option<(&'static Bitmap, u32)>, String> {
        let index = self.index(size);
        let (ppem, bytes) = self.strikes()[index];
        let slot = match self {
            Self::Wqy => &CHINESE[index],
            Self::Terminus => &LATIN[index],
        };
        let strike = slot
            .get_or_init(|| decode(bytes, ppem))
            .as_ref()
            .map_err(Clone::clone)?;
        Ok(strike.get(&c).map(|b| (b, ppem)))
    }
}

pub(super) struct Bitmap {
    pub width: i32,
    pub height: i32,
    pub left: i32,
    pub top: i32,
    pub advance: i32,
    pub pitch: i32,
    pub data: Box<[u8]>,
    pub mode: PixelMode,
}

impl Bitmap {
    pub fn capture(slot: &freetype::GlyphSlot) -> Result<Self, String> {
        let b = slot.bitmap();
        Ok(Self {
            width: b.width(),
            height: b.rows(),
            left: slot.bitmap_left(),
            top: slot.bitmap_top(),
            advance: (slot.advance().x / 64) as i32,
            pitch: b.pitch(),
            data: b.buffer().into(),
            mode: b.pixel_mode().map_err(|e| format!("读取字形失败：{e}"))?,
        })
    }
}

fn decode(bytes: &[u8], ppem: u32) -> Result<Strike, String> {
    let mut bdf = Vec::new();
    GzDecoder::new(bytes)
        .read_to_end(&mut bdf)
        .map_err(|e| format!("解压内置字模失败：{e}"))?;
    let error = |e| format!("加载 {ppem} 点字模失败：{e}");
    let library = Library::init().map_err(error)?;
    let face = library.new_memory_face(bdf, 0).map_err(error)?;
    face.select_size(0).map_err(error)?;
    let mut strike = HashMap::with_capacity(face.num_glyphs() as usize);
    for (code, id) in face.chars() {
        let Some(c) = char::from_u32(code as u32) else {
            continue;
        };
        face.load_glyph(id.get(), LoadFlag::TARGET_MONO)
            .map_err(error)?;
        let slot = face.glyph();
        strike.insert(c, Bitmap::capture(slot)?);
    }
    Ok(strike)
}

// Contextual scripts and multi-codepoint graphemes go through the system shaper.
fn independent_glyph(c: char) -> bool {
    c.is_ascii()
        || matches!(c,
        '\u{00a0}'..='\u{02af}' | '\u{0370}'..='\u{04ff}' |
        '\u{2000}'..='\u{27bf}' | '\u{3000}'..='\u{3098}' |
        '\u{309b}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' |
        '\u{ff01}'..='\u{ff60}')
}
