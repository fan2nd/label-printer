//! External SVGs are parsed independently from the editor's trusted artwork.
//! The sheet uses mm. A region may carry an independent SVG coordinate system.
use super::Error;
use crate::picture::MAX_PIXELS;
use data_url::DataUrl;
use image::{ImageDecoder, ImageFormat, ImageReader};
use resvg::{
    tiny_skia::{NonZeroRect, Pixmap, Transform},
    usvg::{self, ImageKind, Tree},
};
use roxmltree::{Document, Node};
use std::{collections::HashMap, io::Cursor, sync::Arc};

#[derive(Clone, Copy)]
pub(super) enum Viewport {
    Sheet(f64, f64),
    Region(f64, f64),
}

impl Viewport {
    fn size(self) -> (f64, f64) {
        match self {
            Self::Sheet(w, h) | Self::Region(w, h) => (w, h),
        }
    }
}

pub(super) fn render(
    svg: &str,
    viewport: Viewport,
    size_dots: (u32, u32),
) -> Result<Pixmap, Error> {
    let mut decode_budget = MAX_PIXELS;
    let tree = parse(svg, Some(viewport), 0, &mut decode_budget)?;
    let (w, h) = size_dots;
    let transform = Transform::from_scale(
        w as f32 / tree.size().width(),
        h as f32 / tree.size().height(),
    );
    let mut remaining = MAX_PIXELS;
    check_allocations(tree.root(), transform, &mut remaining)?;
    let mut layer = Pixmap::new(w, h).ok_or_else(|| invalid("不能分配 SVG 图层"))?;
    resvg::render(&tree, transform, &mut layer.as_mut());
    Ok(layer)
}

fn invalid(message: &str) -> Error {
    Error::new("INVALID_SVG", message)
}

fn unsafe_svg() -> Error {
    Error::new("UNSAFE_SVG", "SVG 含脚本、外部资源或不安全的引用")
}

fn document(svg: &str) -> Result<Document<'_>, Error> {
    // Use the same node bound as usvg, but disallow DTDs before invoking it.
    let options = roxmltree::ParsingOptions {
        nodes_limit: 1_000_000,
        ..Default::default()
    };
    Document::parse_with_options(svg, options).map_err(|e| match e {
        roxmltree::Error::DtdDetected => unsafe_svg(),
        _ => invalid("SVG 的 XML 格式无效"),
    })
}

fn dimension_error((w, h): (f64, f64)) -> Error {
    Error::new(
        "MEDIA_SIZE_MISMATCH",
        format!("SVG 尺寸须为 {w} × {h} mm，viewBox 应为 0 0 {w} {h}"),
    )
}

fn validate_size(root: Node, size: (f64, f64)) -> Result<(), Error> {
    // usvg handles the XML attributes but ignores CSS width and height.
    let style = root.attribute("style").unwrap_or_default();
    for (key, expected) in [("width", size.0), ("height", size.1)] {
        let values = style.split(';').filter_map(|rule| {
            let (name, value) = rule.split_once(':')?;
            name.trim().eq_ignore_ascii_case(key).then_some(value)
        });
        for v in root.attribute(key).into_iter().chain(values) {
            let v = v.trim().trim_end_matches("!important").trim_end();
            if v != "100%" && v.strip_suffix("mm").unwrap_or(v).parse::<f64>() != Ok(expected) {
                return Err(dimension_error(size));
            }
        }
    }
    Ok(())
}

fn normalize(svg: &str, root: Node, viewport: Viewport) -> Result<Option<String>, Error> {
    let (w, h) = viewport.size();
    let start = root.range().start;
    // Locate the end of the qualified name, including any namespace prefix.
    let end = svg[start..]
        .find(|c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>'))
        .ok_or_else(|| invalid("缺少 SVG 根元素"))?
        + start;
    let Some(value) = root.attribute("viewBox") else {
        validate_size(root, (w, h))?;
        let mut xml = svg.to_owned();
        xml.insert_str(end, &format!(" viewBox='0 0 {w} {h}'"));
        return Ok(Some(xml));
    };
    let mut values = svgtypes::NumberListParser::from(value);
    let mut bounds = [0.; 4];
    for n in &mut bounds {
        *n = values
            .next()
            .and_then(Result::ok)
            .ok_or_else(|| invalid("SVG viewBox 须包含四个数值"))?;
    }
    let [x, y, width, height] = bounds.map(|v| v as f32);
    if values.next().is_some() || NonZeroRect::from_xywh(x, y, width, height).is_none() {
        return Err(invalid("SVG viewBox 须包含四个有限数值，宽高须为正数"));
    }
    if matches!(viewport, Viewport::Sheet(..)) {
        if bounds != [0., 0., w, h] {
            return Err(dimension_error((w, h)));
        }
        validate_size(root, (w, h))?;
        return Ok(None);
    }

    // Only the region determines physical size. Let usvg apply xMidYMid meet
    // to the original viewBox, including its origin and nested transforms.
    let mut xml = svg.to_owned();
    for attr in root.attributes().rev() {
        if attr.namespace().is_none()
            && matches!(attr.name(), "width" | "height" | "preserveAspectRatio")
        {
            xml.replace_range(attr.range(), "");
        }
    }
    xml.insert_str(end, &format!(" width='{w}' height='{h}'"));
    Ok(Some(xml))
}

fn parse(
    svg: &str,
    viewport: Option<Viewport>,
    depth: usize,
    decode_budget: &mut u64,
) -> Result<Tree, Error> {
    // Embedded SVG documents recurse outside usvg's XML nesting counter.
    if depth > 16 {
        return Err(invalid("内嵌 SVG 层级过深"));
    }
    let doc = document(svg)?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg"
        || !matches!(
            root.tag_name().namespace(),
            None | Some("http://www.w3.org/2000/svg")
        )
    {
        return Err(invalid("根元素必须为 SVG"));
    }
    // Check the original attributes before normalizing the region viewport.
    let images = preflight(&doc, depth, decode_budget)?;
    let normalized = viewport
        .map(|v| normalize(svg, root, v))
        .transpose()?
        .flatten();
    let doc = match normalized.as_deref() {
        Some(xml) => document(xml)?,
        None => doc,
    };

    // Resolve only resources that passed the same preflight as the document.
    // usvg's default string resolver opens arbitrary filesystem paths.
    let options = usvg::Options {
        dpi: 25.4,
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _| None),
            resolve_data: Box::new(|_, bytes, _| images.get(&bytes).cloned()),
        },
        ..Default::default()
    };
    let tree = Tree::from_xmltree(&doc, &options).map_err(|_| invalid("SVG 结构或尺寸无效"))?;
    if let Some((w, h)) = viewport.map(Viewport::size) {
        // Check the renderer resolved this viewport too. usvg uses f32 here.
        let close = |a: f32, b: f64| (a - b as f32).abs() <= 4. * f32::EPSILON * a;
        if !close(tree.size().width(), w) || !close(tree.size().height(), h) {
            return Err(dimension_error((w, h)));
        }
    }
    Ok(tree)
}

// Validate even unused definitions and hidden layers before handing off to usvg.
fn preflight(
    doc: &Document,
    depth: usize,
    decode_budget: &mut u64,
) -> Result<HashMap<Arc<Vec<u8>>, ImageKind>, Error> {
    let mut images = HashMap::new();
    for node in doc.descendants() {
        if node.is_pi() {
            return Err(unsafe_svg());
        }
        if !node.is_element() {
            continue;
        }
        let tag = node.tag_name().name().to_ascii_lowercase();
        match tag.as_str() {
            "script" | "foreignobject" | "iframe" | "object" | "embed" | "set" | "animate"
            | "animatecolor" | "animatetransform" | "animatemotion" => return Err(unsafe_svg()),
            "text" | "tspan" | "textpath" | "tref" => {
                return Err(Error::new("TEXT_NOT_OUTLINED", "请先将 SVG 文字转为路径"))
            }
            "style" => {
                let css: String = node
                    .children()
                    .filter(Node::is_text)
                    .filter_map(|n| n.text())
                    .collect();
                check_css(&css)?;
            }
            _ => {}
        }
        for attr in node.attributes() {
            let name = attr.name().to_ascii_lowercase();
            let value = attr.value().trim();
            match name.as_str() {
                "href" if value.starts_with('#') => {}
                "href" if matches!(tag.as_str(), "image" | "feimage") => {
                    let url = DataUrl::process(value).map_err(|_| unsafe_svg())?;
                    let (bytes, _) = url
                        .decode_to_vec()
                        .map_err(|_| invalid("SVG 内嵌图片数据无效"))?;
                    let bytes = Arc::new(bytes);
                    let kind =
                        embedded_image(url.mime_type(), bytes.clone(), depth, decode_budget)?;
                    images.insert(bytes, kind);
                }
                "href" | "base" | "src" => return Err(unsafe_svg()),
                key if key.starts_with("on") => return Err(unsafe_svg()),
                "d" | "points" => {}
                _ => check_css(value)?,
            }
        }
    }
    Ok(images)
}

fn check_css(value: &str) -> Result<(), Error> {
    let mut lower = value.to_ascii_lowercase();
    if lower.contains("/*") {
        let mut src = lower.as_str();
        let mut clean = String::with_capacity(src.len());
        while let Some((before, comment)) = src.split_once("/*") {
            clean.push_str(before);
            src = comment.split_once("*/").ok_or_else(unsafe_svg)?.1;
        }
        clean.push_str(src);
        lower = clean;
    }
    if lower.contains('\\')
        || lower.contains("@import")
        || lower.contains("javascript:")
        || lower.contains("expression(")
    {
        return Err(unsafe_svg());
    }
    let mut tail = lower.as_str();
    while let Some((_, rest)) = tail.split_once("url") {
        tail = rest.trim_start();
        if let Some(rest) = tail.strip_prefix('(') {
            let (target, next) = rest.split_once(')').ok_or_else(unsafe_svg)?;
            if !target.trim().trim_matches(['"', '\'']).starts_with('#') {
                return Err(unsafe_svg());
            }
            tail = next;
        }
    }
    Ok(())
}

fn embedded_image(
    mime: &data_url::mime::Mime,
    bytes: Arc<Vec<u8>>,
    depth: usize,
    decode_budget: &mut u64,
) -> Result<ImageKind, Error> {
    if mime.matches("image", "svg+xml") {
        let svg = std::str::from_utf8(&bytes).map_err(|_| invalid("内嵌 SVG 不是 UTF-8"))?;
        return parse(svg, None, depth + 1, decode_budget).map(ImageKind::SVG);
    }
    if mime.type_ != "image" {
        return Err(unsafe_svg());
    }
    let bad_image = || invalid("SVG 内嵌图片损坏或格式不匹配");
    let format = image::guess_format(&bytes).map_err(|_| bad_image())?;
    if !(mime.matches("image", "jpg") && format == ImageFormat::Jpeg)
        && format.to_mime_type() != format!("{}/{}", mime.type_, mime.subtype)
    {
        return Err(bad_image());
    }
    let decoder = ImageReader::with_format(Cursor::new(bytes.as_slice()), format)
        .into_decoder()
        .map_err(|_| bad_image())?;
    let (w, h) = decoder.dimensions();
    *decode_budget = decode_budget
        .checked_sub(u64::from(w) * u64::from(h))
        .ok_or_else(|| invalid("SVG 内嵌图片合计超过 2400 万像素"))?;
    // resvg otherwise silently drops a damaged bitmap and prints a partial label.
    let decoded = image::DynamicImage::from_decoder(decoder).map_err(|_| bad_image())?;
    Ok(match format {
        ImageFormat::Png => ImageKind::PNG(bytes),
        ImageFormat::Jpeg => ImageKind::JPEG(bytes),
        ImageFormat::Gif => ImageKind::GIF(bytes),
        ImageFormat::WebP => ImageKind::WEBP(bytes),
        ImageFormat::Bmp => {
            let mut png = Cursor::new(Vec::new());
            decoded
                .write_to(&mut png, ImageFormat::Png)
                .map_err(|_| bad_image())?;
            ImageKind::PNG(Arc::new(png.into_inner()))
        }
        _ => return Err(bad_image()),
    })
}

// Pattern tiles use their transformed dimensions, unlike the clipped page.
// Account for repeated raster references (e.g. <use>) before drawing as well.
fn check_allocations(
    group: &usvg::Group,
    transform: Transform,
    remaining: &mut u64,
) -> Result<(), Error> {
    fn reserve(w: f32, h: f32, remaining: &mut u64) -> Result<(), Error> {
        let area = f64::from(w.round()) * f64::from(h.round());
        if !area.is_finite() || area as u64 > *remaining {
            return Err(invalid("SVG 图片与图案超过 2400 万像素"));
        }
        *remaining -= area as u64;
        Ok(())
    }
    for node in group.children() {
        match node {
            usvg::Node::Group(g) => {
                check_allocations(g, transform.pre_concat(g.transform()), remaining)?
            }
            usvg::Node::Image(img) if !matches!(img.kind(), ImageKind::SVG(_)) => {
                reserve(img.size().width(), img.size().height(), remaining)?;
            }
            usvg::Node::Path(path) => {
                for paint in [
                    path.fill().map(|p| p.paint()),
                    path.stroke().map(|p| p.paint()),
                ] {
                    if let Some(usvg::Paint::Pattern(tile)) = paint {
                        let (x, y) = transform.pre_concat(tile.transform()).get_scale();
                        reserve(tile.rect().width() * x, tile.rect().height() * y, remaining)?;
                        check_allocations(tile.root(), Transform::from_scale(x, y), remaining)?;
                    }
                }
                continue;
            }
            _ => {}
        }
        let mut result = Ok(());
        let transform = match node {
            usvg::Node::Group(g) => transform.pre_concat(g.transform()),
            _ => transform,
        };
        node.subroots(|root| {
            if result.is_ok() {
                result = check_allocations(root, transform, remaining);
            }
        });
        result?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};

    fn page(source: &str) -> Result<Pixmap, Error> {
        render(source, Viewport::Sheet(30., 12.), (240, 96))
    }

    #[test]
    fn preserves_physical_position_with_or_without_viewbox() {
        for dimensions in ["", "width='30mm' height='12mm'", "viewBox='0,0,30,12'"] {
            let svg = format!(
                r##"<?xml version="1.0"?>
                <v:svg xmlns:v="http://www.w3.org/2000/svg" {dimensions}>
                  <v:defs><v:rect id="a" width="1mm" height="2"/></v:defs>
                  <v:use href="#a" x="28" y="9"/>
                </v:svg>"##
            );
            let layer = page(&svg).unwrap();
            let dot = |x, y| layer.pixel(x, y).unwrap().alpha();
            assert_eq!(dot(0, 0), 0);
            assert_eq!(dot(224, 72), 255);
            assert_eq!(dot(231, 87), 255);
            assert_eq!(dot(232, 88), 0);
        }
    }

    #[test]
    fn region_uses_its_own_viewbox_and_centres_both_axes_without_stretching() {
        for (size, bounds) in [((128, 80), (24, 0, 104, 80)), ((80, 128), (0, 24, 80, 104))] {
            let view = Viewport::Region(size.0 as f64 / 8., size.1 as f64 / 8.);
            let layer = render(
                "<svg width='240px' height='20' preserveAspectRatio='none' viewBox='-20 10 100 100'><rect x='-20' y='10' width='100' height='100'/></svg>",
                view, size
            ).unwrap();
            let (left, top, right, bottom) = bounds;
            for y in 0..size.1 {
                for x in 0..size.0 {
                    assert_eq!(
                        layer.pixel(x, y).unwrap().alpha() != 0,
                        (left..right).contains(&x) && (top..bottom).contains(&y),
                        "{x} {y}"
                    );
                }
            }
        }
    }

    #[test]
    fn region_and_whole_sheet_use_distinct_viewbox_rules() {
        let svg = "<svg viewBox='0 0 160 100'><rect x='10' y='20' width='120' height='30'/></svg>";
        let target = Viewport::Region(16., 10.);
        let dots = (128, 80);
        let local = render(svg, target, dots).unwrap();
        let mm = render(
            "<svg viewBox='0 0 16 10'><rect x='1' y='2' width='12' height='3'/></svg>",
            target,
            dots,
        )
        .unwrap();
        assert_eq!(local.data(), mm.data());
        assert_eq!(
            render(svg, Viewport::Sheet(16., 10.), dots)
                .unwrap_err()
                .code,
            "MEDIA_SIZE_MISMATCH"
        );
        for value in [
            "0 0 0 1",
            "0 0 -5 2",
            "0 0 1e90 4",
            "0 0 1",
            "0 0 1 2 3",
            "NaN 0 1 1",
        ] {
            let input = format!("<svg viewBox='{value}'/>");
            assert_eq!(
                render(&input, target, dots).unwrap_err().code,
                "INVALID_SVG",
                "{value}"
            );
        }
        assert_eq!(
            render("<svg viewBox='0 0 80 50'><script/></svg>", target, dots)
                .unwrap_err()
                .code,
            "UNSAFE_SVG"
        );
    }

    #[test]
    fn checks_physical_dimensions_before_dot_rounding() {
        for dimensions in [
            "viewBox='0 0 30.01 12'",
            "viewBox='1 0 30 12'",
            "width='12' height='30'",
            "width='29mm' viewBox='0 0 30 12'",
            "viewBox='0 0 30 12' style='height:9mm'",
        ] {
            let err = page(&format!("<svg {dimensions}/>")).unwrap_err();
            assert_eq!(err.code, "MEDIA_SIZE_MISMATCH", "{dimensions}");
        }
        for svg in ["<svg viewBox='invalid'/>", "<div/>", "<svg>"] {
            assert_eq!(page(svg).unwrap_err().code, "INVALID_SVG");
        }
    }

    #[test]
    fn image_and_internal_paint_server_share_a_layer() {
        let uri = crate::picture::ink_png(1, 1, &[128]).unwrap();
        let svg = format!(
            r##"<svg xmlns:xlink="http://www.w3.org/1999/xlink">
            <defs><linearGradient id="g"><stop stop-color="black"/></linearGradient></defs>
            <rect x="15" width="15" height="12" fill="url(#g)"/>
            <image width="8" height="8" xlink:href="{uri}"/>
        </svg>"##
        );
        let p = page(&svg).unwrap();
        assert_eq!(p.pixel(30, 30).unwrap().alpha(), 255);
        assert_eq!(p.pixel(89, 30).unwrap().alpha(), 0);
        assert_eq!(p.pixel(190, 30).unwrap().alpha(), 255);
    }

    #[test]
    fn rejects_unsafe_content_even_when_hidden_or_namespaced() {
        for xml in [
            r#"<!DOCTYPE svg [<!ENTITY text "hello">]><svg/>"#,
            "<?xml-stylesheet href='file:///x'?><svg/>",
            "<svg onLoad='run()'/>",
            "<svg><foreignObject/></svg>",
            "<svg><image href='/tmp/a.png'/></svg>",
            "<svg><script/></svg>",
            "<svg><rect fill='url/**/(https://example.com)'/></svg>",
            "<svg><use href='file.svg#x'/></svg>",
            "<svg><style>@import 'x';</style></svg>",
            "<svg><rect style='fill: URL(https://example.com)'/></svg>",
            "<svg xmlns:q='http://www.w3.org/1999/xlink'><defs><image q:href='http://example.com'/></defs></svg>",
        ] {
            assert_eq!(page(xml).unwrap_err().code,"UNSAFE_SVG","{xml}");
        }
        for (source, code) in [
            ("<svg><script/></svg>", "UNSAFE_SVG"),
            ("<svg><text>x</text></svg>", "TEXT_NOT_OUTLINED"),
        ] {
            let nested = format!(
                "<svg><defs><image href='data:image/svg+xml;base64,{}'/></defs></svg>",
                STANDARD.encode(source)
            );
            assert_eq!(page(source).unwrap_err().code, code);
            assert_eq!(page(&nested).unwrap_err().code, code);
        }
    }

    #[test]
    fn rejects_oversized_pattern_before_allocating_raster() {
        let svg = "<svg><defs><pattern id='p' patternUnits='userSpaceOnUse' width='1000' height='1000'>
            <rect width='1' height='1'/></pattern></defs><rect width='1' height='1' fill='url(#p)'/></svg>";
        assert_eq!(page(svg).unwrap_err().code, "INVALID_SVG");
    }
}
