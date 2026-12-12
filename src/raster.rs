use crate::core::{Media, P2_HEAD_DOTS};
use base64::{engine::general_purpose::STANDARD, Engine};
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{fontdb, Options, Tree},
};
use std::sync::{Arc, OnceLock};

pub const LABEL_FONT: &str = "WQY + Terminus";

/// Legacy names are accepted only for reading templates and filtering installed fonts.
pub(crate) fn is_retired_family(name: &str) -> bool {
    let name = name.trim();
    name.eq_ignore_ascii_case("Cubic 11")
        || name.eq_ignore_ascii_case("Cubic11")
        || matches!(
            name,
            "俐方體11號" | "俐方體11号" | "俐方体11号" | "俐方体11號"
        )
}

pub(crate) fn system_face(db: &fontdb::Database, name: &str) -> Option<fontdb::ID> {
    let family = match name {
        "sans-serif" => fontdb::Family::SansSerif,
        "serif" => fontdb::Family::Serif,
        "monospace" => fontdb::Family::Monospace,
        "cursive" => fontdb::Family::Cursive,
        "fantasy" => fontdb::Family::Fantasy,
        _ => fontdb::Family::Name(name),
    };
    db.query(&fontdb::Query {
        families: &[family],
        ..Default::default()
    })
}

pub(crate) fn resolved_family(family: Option<&str>) -> &str {
    let Some(name) = family else {
        return LABEL_FONT;
    };
    if name == LABEL_FONT || is_retired_family(name) {
        return LABEL_FONT;
    }
    if crate::bitmap_font::Family::named(name).is_some() || system_face(&fonts(), name).is_some() {
        return name;
    }
    LABEL_FONT
}

pub(crate) fn fonts() -> Arc<fontdb::Database> {
    static FONTS: OnceLock<Arc<fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            let retired = db
                .faces()
                .filter(|face| face.families.iter().any(|(n, _)| is_retired_family(n)))
                .map(|face| face.id)
                .collect::<Vec<_>>();
            for id in retired {
                db.remove_face(id)
            }
            // Prefer fonts with Chinese glyphs. USVG can resolve additional faces
            // from the same system font database when a glyph is missing.
            let family = [
                "Microsoft YaHei",
                "PingFang SC",
                "Noto Sans CJK SC",
                "WenQuanYi Zen Hei",
                "Arial",
                "DejaVu Sans",
            ]
            .into_iter()
            .find(|name| {
                db.faces()
                    .any(|f| f.families.iter().any(|(n, _)| n == name))
            })
            .or_else(|| {
                db.faces()
                    .next()
                    .and_then(|f| f.families.first())
                    .map(|(s, _)| s.as_str())
            })
            .map(str::to_owned);
            if let Some(family) = family {
                db.set_sans_serif_family(family);
            }
            Arc::new(db)
        })
        .clone()
}

pub(crate) fn font_families() -> &'static [String] {
    static FAMILIES: OnceLock<Vec<String>> = OnceLock::new();
    FAMILIES.get_or_init(|| {
        let db = fonts();
        let mut names: Vec<_> = db
            .faces()
            .filter_map(|f| f.families.first())
            .map(|(name, _)| name)
            .filter(|name| !name.starts_with('.'))
            .cloned()
            .collect();
        names.sort();
        names.dedup();
        use crate::bitmap_font::{Family, TERMINUS_NAME, WQY_NAME};
        names.retain(|name| Family::named(name).is_none() && name != LABEL_FONT);
        names.splice(0..0, [WQY_NAME.into(), TERMINUS_NAME.into()]);
        names
    })
}

pub(crate) fn ink_mask(svg: &str) -> Result<Vec<bool>, String> {
    let options = Options {
        fontdb: fonts(),
        ..Options::default()
    };
    let tree = Tree::from_str(svg, &options).map_err(|_| "无法解析元素图像。")?;
    let size = tree.size().to_int_size();
    let mut pix = Pixmap::new(size.width(), size.height()).ok_or("无法分配元素图像。")?;
    pix.fill(resvg::tiny_skia::Color::WHITE);
    resvg::render(&tree, Transform::identity(), &mut pix.as_mut());
    Ok(pix
        .data()
        .chunks_exact(4)
        .map(|p| 299 * u32::from(p[0]) + 587 * u32::from(p[1]) + 114 * u32::from(p[2]) < 128_000)
        .collect())
}

/// A movable editor layer contains all ink, before paper and output-window clipping.
#[cfg(feature = "desktop")]
pub(crate) fn ink_preview((w, h): (u32, u32), mask: &[bool]) -> Result<String, String> {
    if mask.len() != w as usize * h as usize {
        return Err("元素点阵与尺寸不符。".into());
    }
    let stride = w.div_ceil(8) as usize;
    let mut bytes = vec![0; stride * h as usize];
    for (row, packed) in mask
        .chunks_exact(w as usize)
        .zip(bytes.chunks_exact_mut(stride))
    {
        for (x, &black) in row.iter().enumerate() {
            if black {
                packed[x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    crate::picture::ink_png(w, h, &bytes)
}

/// Physical samples use head coordinates: the first feed row is at the top.
fn sample_page(model: crate::stock::Model, m: &Media, art: &str) -> Result<Vec<u8>, String> {
    let (feed, across) = m.canvas_size();
    let head = model.head_dots().unwrap();
    if across > head {
        return Err("标签超过打印头宽度".into());
    }
    let svg=format!("<svg xmlns='http://www.w3.org/2000/svg' width='{feed}' height='{across}'><rect width='100%' height='100%' fill='white'/><g transform='translate(0 {across}) rotate(-90)'>{art}</g></svg>");
    pack_rotated(&svg, m, head, 0, &Default::default())
}

pub fn range_label(model: crate::stock::Model, m: &Media) -> Result<Vec<u8>, String> {
    use std::fmt::Write;
    let (h, w) = m.canvas_size();
    let step = crate::stock::dots_at(1, m.dpi);
    let mut art = String::new();
    // Each ruler advances one row per stair. Main ticks grow inward only.
    for (span, depth, transform) in [
        (w, h, String::new()),
        (w, h, format!("translate(0 {h}) scale(1 -1)")),
        (h, w, "matrix(0 1 1 0 0 0)".into()),
        (h, w, format!("matrix(0 1 -1 0 {w} 0)")),
    ] {
        let mid = span / 2;
        let length = (depth.saturating_sub(48) / 2).max(depth / 4).min(10 * step);
        write!(art, "<g transform='{transform}'>").unwrap();
        for d in 0..length {
            let x = mid + 2 + 2 * (d % step);
            let tick = if d % step < 2 {
                17
            } else if d % step == step / 2 {
                10
            } else {
                3
            };
            write!(
                art,
                "<path d='M{x} {d}h4v1h-4Z M{mid} {d}h-{tick}v1h{tick}Z'/>"
            )
            .unwrap();
        }
        art.push_str("</g>");
    }
    let x = w / 2;
    write!(art, "<path d='M{} 3l7 9h-5v8h-4v-8h-5Z'/>", x + 28).unwrap();
    let title = if w >= 200 {
        format!("{model:?}  {} × {} mm", m.width_mm, m.length_mm)
    } else {
        format!("{model:?}")
    };
    let label = crate::thermal_font::shape(&title, 12, Some(LABEL_FONT))?;
    if label.width <= w.saturating_sub(2 * (w.saturating_sub(48) / 2).min(10 * step))
        && label.height <= h
    {
        let image = crate::picture::monochrome_image(label.width, label.height, &label.ink)?;
        write!(
            art,
            "<g transform='translate({} {})'>{image}</g>",
            (w - label.width) / 2,
            (h - label.height) / 2
        )
        .unwrap();
    }
    sample_page(model, m, &art)
}

pub fn head_preview(page: &[u8], m: &Media, model: crate::stock::Model) -> Result<String, String> {
    let (feed, across) = m.canvas_size();
    let head = model.head_dots().unwrap();
    let stride = across.div_ceil(8) as usize;
    let offset = (head - across) as usize / 2;
    let mut bits = vec![0xff; stride * feed as usize];
    for (y, row) in page.chunks_exact(head.div_ceil(8) as usize).enumerate() {
        for x in 0..across as usize {
            let dot = offset + x;
            if row[dot / 8] & (0x80 >> (dot % 8)) != 0 {
                bits[y * stride + x / 8] &= !(0x80 >> (x % 8));
            }
        }
    }
    grayscale_png(across, feed, png::BitDepth::One, &bits)
}

pub fn packed_p2(svg: &str, media: &Media) -> Result<Vec<u8>, String> {
    if !media.supports_p2() {
        return Err("P2 纸宽最多 57 mm，有效打印宽度最多 384 点，请检查标签规格。".into());
    }
    pack_rotated(svg, media, P2_HEAD_DOTS, 0, media.effective_cut())
}

/// Unsupported stock is still editable in its native printable-dot coordinates.
pub(crate) fn stock_preview_png(svg: &str, media: &Media) -> Result<String, String> {
    media.validate()?;
    let across = media.printable_width_dots;
    let packed = pack_rotated(svg, media, across, 0, media.effective_cut())?;
    preview_png(&packed, media, across)
}

pub(crate) fn pack_rotated(
    svg: &str,
    media: &Media,
    head_dots: u32,
    skip_feed_dots: usize,
    cut: &crate::stock::Cut,
) -> Result<Vec<u8>, String> {
    media.validate()?;
    let (along, across) = media.canvas_size();
    let opts = Options {
        fontdb: fonts(),
        ..Default::default()
    };
    let tree = Tree::from_str(svg, &opts).map_err(|_| "标签无法生成打印图像。")?;
    let size = tree.size();
    if size.width() != along as f32 || size.height() != across as f32 {
        return Err(format!(
            "打印图像须为 {along} × {across} 点，请检查标签规格。"
        ));
    }
    let mut pix = Pixmap::new(along, across).ok_or("无法分配打印缓冲区。")?;
    resvg::render(&tree, Transform::identity(), &mut pix.as_mut());
    let along = along as usize;
    let across = across as usize;
    let head_dots = head_dots as usize;
    let stride = head_dots.div_ceil(8);
    // The roll guides center the stock on the P2 head. Pad each row on both sides.
    let left_margin = (head_dots - across) / 2;
    let mut rotated = vec![0; along * stride];
    let px = pix.data();
    for source_y in 0..across {
        let x = left_margin + across - 1 - source_y;
        for source_x in skip_feed_dots..along {
            let i = 4 * (source_y * along + source_x);
            let dark =
                299 * u32::from(px[i]) + 587 * u32::from(px[i + 1]) + 114 * u32::from(px[i + 2]);
            if px[i + 3] > 32
                && dark < 128_000
                && cut.inside_die(
                    (source_x - skip_feed_dots) as u32,
                    source_y as u32,
                    along as u32,
                    across as u32,
                )
            {
                rotated[(source_x - skip_feed_dots) * stride + x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    Ok(rotated)
}

/// Rotate the transmitted head rows back to canvas orientation. Hardware feed
/// corrections are already in the bytes and must stay visible in the preview.
pub fn preview_png(packed: &[u8], media: &Media, head_dots: u32) -> Result<String, String> {
    media.validate()?;
    let (along, across) = media.canvas_size();
    let head_stride = head_dots.div_ceil(8);
    if across > head_dots || packed.len() as u64 != u64::from(head_stride) * u64::from(along) {
        return Err("打印点阵与标签规格不匹配，无法预览。".into());
    }
    let left_margin = (head_dots - across) / 2;
    let cut = media.effective_cut();
    let shaped = cut.radius_dots > 0 || !cut.regions_dots.is_empty();
    let bits = if shaped { 2 } else { 1 };
    let png_stride = (along * bits).div_ceil(8) as usize;
    // In 1-bit grayscale PNG, a set bit is white; on the head, it is black.
    let mut pixels = vec![0xff; png_stride * across as usize];
    for (y, png_row) in pixels.chunks_exact_mut(png_stride).enumerate() {
        let head_x = (left_margin + across - 1) as usize - y;
        let head_bit = 0x80 >> (head_x % 8);
        for (x, head_row) in packed.chunks_exact(head_stride as usize).enumerate() {
            let black = head_row[head_x / 8] & head_bit != 0;
            if shaped {
                let value = if black {
                    0
                } else if !cut.inside_die(x as u32, y as u32, along, across) {
                    2
                } else {
                    3
                };
                png_row[x / 4] &= !((3 - value) << (6 - 2 * (x % 4)));
            } else if black {
                png_row[x / 8] &= !(0x80 >> (x % 8));
            }
        }
    }

    let depth = if shaped {
        png::BitDepth::Two
    } else {
        png::BitDepth::One
    };
    grayscale_png(along, across, depth, &pixels)
}

/// Queue previews are stored in paper coordinates, including those from older releases.
pub(crate) fn reading_preview(
    url: String,
    model: crate::stock::Model,
) -> Result<(String, &'static str), String> {
    use image::GenericImageView;
    let bytes = STANDARD
        .decode(
            url.strip_prefix("data:image/png;base64,")
                .ok_or("缺少点阵图像")?,
        )
        .map_err(|e| e.to_string())?;
    let img = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    let turns = model.reading_turns(img.dimensions());
    let arrow = crate::stock::feed_arrow(turns);
    if turns == 0 {
        return Ok((url, arrow));
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.rotate90()
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok((
        format!(
            "data:image/png;base64,{}",
            STANDARD.encode(out.into_inner())
        ),
        arrow,
    ))
}

pub(crate) fn grayscale_png(
    width: u32,
    height: u32,
    depth: png::BitDepth,
    pixels: &[u8],
) -> Result<String, String> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(depth);
        let mut writer = encoder.write_header().map_err(|_| "无法生成点阵预览。")?;
        writer
            .write_image_data(pixels)
            .map_err(|_| "无法生成点阵预览。")?;
        writer.finish().map_err(|_| "无法生成点阵预览。")?;
    }
    Ok(format!("data:image/png;base64,{}", STANDARD.encode(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn p2_packs_full_width_and_both_feed_edges() {
        let svg = r#"<svg xmlns='http://www.w3.org/2000/svg' width='400' height='384'>
            <rect x='0' y='383' width='1' height='1'/>
            <rect x='1' y='375' width='1' height='1'/>
            <rect x='399' y='0' width='1' height='1'/>
        </svg>"#;
        let page = packed_p2(svg, &Media::p2()).unwrap();
        assert_eq!(page.len(), 400 * 48);
        assert_eq!(page[0], 0x80);
        assert_eq!(page[48 + 1], 0x80);
        assert_eq!(page[399 * 48 + 47], 0x01);
        assert_eq!(page.into_iter().map(u8::count_ones).sum::<u32>(), 3);
        assert!(packed_p2(
            "<svg xmlns='http://www.w3.org/2000/svg' width='200' height='96'/>",
            &Media::p2()
        )
        .is_err());
    }

    #[test]
    fn p2_centers_40x30_stock_and_preserves_feed_length() {
        let media = Media::p2_40x30();
        let svg = r#"<svg xmlns='http://www.w3.org/2000/svg' width='240' height='320'>
            <rect x='0' y='319' width='1' height='1'/>
            <rect x='239' y='0' width='1' height='1'/>
        </svg>"#;
        let page = packed_p2(svg, &media).unwrap();
        assert_eq!(page.len(), 240 * 48);
        assert_eq!(page[4], 0x80);
        assert_eq!(page[239 * 48 + 43], 1);
        assert_eq!(page.into_iter().map(u8::count_ones).sum::<u32>(), 2);
        assert!(packed_p2(svg, &Media::p2()).is_err());
        assert!(packed_p2(
            svg,
            &Media {
                width_mm: 39,
                ..media
            }
        )
        .is_err());
    }

    fn preview_dots(url: &str, size: (u32, u32)) -> Vec<(u32, u32)> {
        let bytes = STANDARD
            .decode(url.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        let mut reader = png::Decoder::new(bytes.as_slice()).read_info().unwrap();
        let mut data = vec![0; reader.output_buffer_size()];
        let frame = reader.next_frame(&mut data).unwrap();
        assert_eq!((frame.width, frame.height), size);
        assert_eq!(frame.color_type, png::ColorType::Grayscale);
        let bits = frame.bit_depth as u32;
        assert!(matches!(bits, 1 | 2));
        let mut ink = Vec::new();
        for y in 0..frame.height {
            for x in 0..frame.width {
                let bit = x * bits;
                let byte = data[y as usize * frame.line_size + (bit / 8) as usize];
                if (byte >> (8 - bits - bit % 8)) & ((1 << bits) - 1) == 0 {
                    ink.push((x, y));
                }
            }
        }
        ink
    }

    #[test]
    fn calibration_feed_rows_and_head_bits_match_the_upright_preview() {
        for (model, m, _) in crate::core::builtin_media() {
            let (h, w) = m.canvas_size();
            let page = range_label(*model, m).unwrap();
            let head = model.head_dots().unwrap();
            assert_eq!(page.len(), (h * head / 8) as usize);
            let dots = preview_dots(&head_preview(&page, m, *model).unwrap(), (w, h));
            let mut expected = vec![];
            for y in 0..h {
                for bit in 0..head {
                    if page[((y * head + bit) / 8) as usize] & (128 >> (bit % 8)) != 0 {
                        expected.push((bit - (head - w) / 2, y));
                    }
                }
            }
            assert_eq!(dots, expected);
            for d in 0..8 {
                let shift = 2 + 2 * d;
                for xy in [
                    (w / 2 + shift, d),
                    (w / 2 + shift, h - 1 - d),
                    (d, h / 2 + shift),
                    (w - 1 - d, h / 2 + shift),
                ] {
                    assert!(dots.contains(&xy), "{model:?} {xy:?}");
                }
            }
        }
    }

    #[test]
    fn p2_preview_crops_centered_stock_and_preserves_partial_bytes() {
        let mut media = Media::p2_40x30();
        media.printable_length_dots = 17;
        media.printable_width_dots = 11;
        // 11 centered dots occupy head positions 186 through 196 (inclusive).
        let mut packed = vec![0; 17 * 48];
        packed[186 / 8] |= 0x80 >> (186 % 8);
        packed[16 * 48 + 196 / 8] |= 0x80 >> (196 % 8);
        packed[8 * 48 + 185 / 8] |= 0x80 >> (185 % 8); // outside the crop
        let url = preview_png(&packed, &media, P2_HEAD_DOTS).unwrap();
        assert_eq!(preview_dots(&url, (17, 11)), [(16, 0), (0, 10)]);
        assert!(preview_png(&packed[1..], &media, P2_HEAD_DOTS).is_err());
        assert!(preview_png(&[], &media, 8).is_err());
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn unsupported_but_valid_stock_displays_at_its_own_dot_coordinates() {
        use crate::device::Model;
        let mut media = Media::default();
        media.cut = Default::default();
        media.width_mm = 60;
        media.printable_length_dots = 15;
        media.printable_width_dots = 11;
        let svg = r#"<svg xmlns='http://www.w3.org/2000/svg' width='15' height='11'><rect x='0' y='0' width='1' height='1'/><rect x='14' y='10' width='1' height='1'/></svg>"#;
        for model in [Model::P0, Model::P2] {
            assert!(!model.supports(&media));
            assert!(model.rasterize(svg, &media).is_err());
            assert_eq!(
                preview_dots(&model.preview_png(svg, &media).unwrap(), (15, 11)),
                [(0, 0), (14, 10)]
            );
        }
    }

    #[test]
    fn different_media_and_invalid_xml_block_raster() {
        assert!(packed_p2("<svg>", &Media::default()).is_err());
        assert!(packed_p2(
            "<svg xmlns='http://www.w3.org/2000/svg' width='399' height='96'/>",
            &Media::default()
        )
        .is_err());
    }
}

#[cfg(test)]
#[test]
fn die_cut_rejects_gap_and_rounded_corners() {
    let cut = crate::stock::Cut {
        rounded: Some(true),
        combined: Some(true),
        radius_dots: 4,
        regions_dots: vec![[0, 0, 12, 12], [16, 0, 12, 12]],
        ..Default::default()
    };
    assert!(cut.validate(28, 12).is_ok());
    assert!(!cut.inside_die(0, 0, 28, 12));
    assert!(!cut.inside_die(14, 6, 28, 12));
    assert!(cut.inside_die(22, 6, 28, 12));
}
