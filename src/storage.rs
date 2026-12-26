use crate::core::{validate_template, Field, Media, Template};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

fn data_root(exe: &Path) -> Result<PathBuf, String> {
    let mut dir = exe.parent().ok_or("无法确定程序所在目录。")?;
    #[cfg(target_os = "macos")]
    if dir.ends_with("Contents/MacOS") {
        if let Some(bundle) = dir.ancestors().nth(2) {
            if bundle.extension().is_some_and(|ext| ext == "app") {
                dir = bundle.parent().ok_or("无法确定应用所在目录。")?;
            }
        }
    }
    Ok(dir.join("data"))
}

pub(crate) fn path(file: &str) -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("无法定位程序：{e}"))?;
    Ok(data_root(&exe)?.join(file))
}

pub(crate) fn load<T: DeserializeOwned + Default>(file: &str) -> Result<T, String> {
    match fs::read(path(file)?) {
        Ok(data) => {
            serde_json::from_slice(&data).map_err(|_| "本机数据无法读取，请勿覆盖原文件。".into())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(_) => Err("无法读取本机数据。".into()),
    }
}
pub(crate) fn save<T: Serialize + ?Sized>(file: &str, value: &T) -> Result<(), String> {
    let target = path(file)?;
    let dir = target.parent().ok_or("无法确定数据目录。")?;
    fs::create_dir_all(dir).map_err(|_| "无法创建用户数据目录。")?;
    let bytes = serde_json::to_vec_pretty(value).map_err(|_| "无法编码本机数据。")?;
    atomic_write(&target, &bytes)
}
#[cfg(feature = "desktop")]
fn view_file(model: crate::stock::Model, stock: uuid::Uuid) -> String {
    format!("views/{}/{stock}.json", model.name())
}

#[cfg(feature = "desktop")]
pub fn saved_view(model: crate::stock::Model, stock: uuid::Uuid) -> Result<Option<u8>, String> {
    let turns: Option<u8> = load(&view_file(model, stock))?;
    if turns.is_some_and(|v| v >= 4) {
        return Err("保存的标签方向无效。".into());
    }
    Ok(turns)
}

#[cfg(feature = "desktop")]
pub fn save_view(model: crate::stock::Model, stock: uuid::Uuid, turns: u8) -> Result<(), String> {
    save(&view_file(model, stock), &turns)
}

pub fn available_name(base: &str, templates: &[Template]) -> String {
    let exists = |name: &str| templates.iter().any(|template| template.name == name);
    if !exists(base) {
        return base.into();
    }
    let mut number = 2;
    loop {
        let candidate = format!("{base} {number}");
        if !exists(&candidate) {
            return candidate;
        }
        number += 1;
    }
}

pub fn templates() -> Result<Vec<Template>, String> {
    let mut items: Vec<Template> = load("templates.json")?;
    let migrate = items.iter().any(|t| t.id.is_nil() || t.media.id.is_nil());
    for item in &mut items {
        ensure_template_ids(item);
    }
    if migrate {
        save("templates.json", &items)?;
    }
    Ok(items)
}
pub fn recent_templates() -> Result<Vec<String>, String> {
    load("recent-templates.json")
}

pub fn record_template(name: &str) -> Result<Vec<String>, String> {
    let mut names = recent_templates()?;
    names.retain(|n| n != name);
    names.insert(0, name.to_owned());
    names.truncate(4);
    save("recent-templates.json", &names)?;
    Ok(names)
}
pub fn media() -> Result<Vec<Media>, String> {
    let mut items: Vec<Media> = load("media.json")?;
    if items.iter().any(|m| m.id.is_nil()) {
        for m in &mut items {
            resolve_media_id(m);
        }
        save("media.json", &items)?;
    }
    Ok(items)
}

pub fn save_templates(value: &[Template]) -> Result<(), String> {
    let _ = templates()?; // avoid overwriting an unreadable/corrupt library
    save("templates.json", value)
}
// The public exchange format is deliberately independent of the local library
// files. In particular, version 1 must include media; it cannot silently apply
// the local library's legacy default for a missing media object.
const TEMPLATE_FORMAT: &str = "label-printer-template";
const TEMPLATE_VERSION: u32 = 2;
const MAX_PORTABLE_BYTES: u64 = 24 * 1024 * 1024;

#[derive(Serialize)]
struct ExportTemplate<'a> {
    format: &'static str,
    version: u32,
    template: &'a Template,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportTemplate {
    format: String,
    version: u32,
    template: ImportPayload,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportPayload {
    #[serde(default)]
    area: crate::area::PrintArea,
    #[serde(default)]
    id: uuid::Uuid,
    name: String,
    media: Media,
    elements: Vec<Field>,
}

fn resolve_media_id(media: &mut Media) {
    if media.id.is_nil() {
        media.id = crate::core::builtin_media()
            .iter()
            .find(|(_, stock, _)| {
                stock.name == media.name
                    && stock.width_mm == media.width_mm
                    && stock.length_mm == media.length_mm
            })
            .map(|(_, stock, _)| stock.id)
            .unwrap_or_else(uuid::Uuid::new_v4);
    }
}

fn ensure_template_ids(template: &mut Template) {
    if template.id.is_nil() {
        template.id = uuid::Uuid::new_v4();
    }
    resolve_media_id(&mut template.media);
    let elements = &mut template.elements;
    let mut seen = std::collections::HashSet::new();
    for field in elements {
        while !seen.insert(field.id) {
            field.id = uuid::Uuid::new_v4();
        }
    }
}

fn validate_portable(template: &Template) -> Result<(), String> {
    if crate::retired::removed_stock(&template.media.id.to_string(), &template.media.name) {
        return Err("该模板所属机型已移除。".into());
    }
    for (name, label) in [
        (&template.name, "模板名称"),
        (&template.media.name, "规格名称"),
    ] {
        if name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
            return Err(format!("{label}不能为空、超过 256 字节或包含控制字符。"));
        }
    }
    validate_template(template)
}

pub(crate) fn atomic_write(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|_| "无法创建临时文件。")?;
    tmp.write_all(bytes)
        .and_then(|_| tmp.as_file_mut().sync_all())
        .map_err(|_| "无法写入文件。")?;
    tmp.persist(target).map_err(|_| "无法保存目标文件。")?;
    Ok(())
}

pub fn export_template(path: &Path, template: &Template) -> Result<(), String> {
    validate_portable(template)?;
    let envelope = ExportTemplate {
        format: TEMPLATE_FORMAT,
        version: TEMPLATE_VERSION,
        template,
    };
    let data = serde_json::to_vec_pretty(&envelope).map_err(|_| "无法编码模板文件。")?;
    if data.len() as u64 > MAX_PORTABLE_BYTES {
        return Err("模板文件不能超过 24 MiB。".into());
    }
    atomic_write(path, &data)
}

pub fn import_template(path: &Path) -> Result<Template, String> {
    let file = fs::File::open(path).map_err(|_| "无法打开模板文件。")?;
    if !file.metadata().map_err(|_| "无法读取模板文件。")?.is_file() {
        return Err("请选择普通模板文件。".into());
    }
    let mut data = Vec::new();
    file.take(MAX_PORTABLE_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|_| "无法读取模板文件。")?;
    if data.len() as u64 > MAX_PORTABLE_BYTES {
        return Err("模板文件不能超过 24 MiB。".into());
    }
    // Read only the header first so unsupported future formats get a meaningful
    // error even if their payload schema differs from v1.
    #[derive(Deserialize)]
    struct Header {
        format: String,
        version: u32,
    }
    let header: Header = serde_json::from_slice(&data).map_err(|_| "无效的模板文件。")?;
    if header.format != TEMPLATE_FORMAT && header.format != "n1-label-studio-template" {
        return Err("文件不是标签模板。".into());
    }
    if !(1..=TEMPLATE_VERSION).contains(&header.version) {
        return Err(format!("不支持模板版本 {}。", header.version));
    }
    let parsed: ImportTemplate =
        serde_json::from_slice(&data).map_err(|_| "模板内容不完整或无效。")?;
    debug_assert_eq!(parsed.format, header.format);
    debug_assert_eq!(parsed.version, header.version);
    let mut template = Template {
        area: parsed.template.area,
        id: parsed.template.id,
        name: parsed.template.name,
        media: parsed.template.media,
        elements: parsed.template.elements,
    };
    ensure_template_ids(&mut template);
    validate_portable(&template)?;
    Ok(template)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[cfg(target_os = "macos")]
    #[test]
    fn gui_bundle_and_cli_share_data() {
        let dir = Path::new("/Volumes/Labels");
        let expected = dir.join("data");
        for exe in [
            "LabelPrinter",
            "LabelPrinter.app/Contents/MacOS/LabelPrinter",
        ] {
            assert_eq!(data_root(&dir.join(exe)).unwrap(), expected);
        }
    }

    #[test]
    fn catalog_ids_are_unique_and_copies_keep_their_stock() {
        let mut ids = std::collections::HashSet::new();
        for (_, media, _) in crate::core::builtin_media() {
            assert!(ids.insert(media.id));
            let original = Template {
                media: media.clone(),
                ..Template::example()
            };
            let copy = original.duplicate();
            assert_eq!(copy.media, original.media);
            assert_eq!(copy.elements.len(), original.elements.len());
            for t in [original, copy] {
                assert!(ids.insert(t.id));
                for f in t.elements {
                    assert!(ids.insert(f.id));
                }
            }
        }
        assert!(!ids.contains(&uuid::Uuid::nil()));
    }

    #[cfg(feature = "desktop")]
    #[test]
    fn user_text_fits_each_record_with_optional_details_and_print_area() {
        use crate::core::{render_svg, Artwork, Row, MIN_FONT_SIZE};
        use crate::device::Model;
        let head = Model::P0.head_dots().unwrap();
        let stride = head.div_ceil(8) as usize;
        for area in ["full", "left=18"] {
            let mut t = crate::area::fitted_p0_template(area.parse().unwrap());
            t.elements[0].detail_fields = vec!["系列".into(), "类别".into()];
            t.elements[0].font_size = Some(44);
            let field = &t.elements[0];
            let region = field.w as usize;
            let long = "LongIdentifier".repeat(10);
            for (name, series, kind, detail) in [
                ("A27", "", "", ""),
                ("24 MHz", "ABC", "XTAL", "ABC·XTAL"),
                ("LOT-3245", "S1", "", "S1"),
                (long.as_str(), "", "B", "B"),
            ] {
                let row = Row::from([
                    ("名称".into(), name.into()),
                    ("系列".into(), series.into()),
                    ("类别".into(), kind.into()),
                ]);
                let art = Artwork::new(field, &row, "0001", 0).unwrap();
                let heading = art.lines.iter().find(|line| line.heading);
                assert_eq!(heading.map(|line| line.text.as_str()).unwrap_or(""), detail);
                let svg = render_svg(&t, &row, "0001").unwrap();
                assert!(svg.contains(name));
                let pixels = Model::P0.rasterize(&svg, &t.media).unwrap();
                if name == long {
                    let body = art.lines.iter().find(|line| !line.heading).unwrap();
                    assert_eq!(body.size, MIN_FONT_SIZE);
                    assert!(art.bounds.w > field.w);
                } else {
                    assert!(!crate::core::outside_media(
                        &t.media,
                        &art.bounds,
                        Some(&art.image),
                        0
                    ));
                    assert!(pixels[region * stride..].iter().all(|v| *v == 0));
                    let mut columns = pixels
                        .chunks_exact(stride)
                        .enumerate()
                        .filter(|(_, col)| col.iter().any(|b| *b != 0))
                        .map(|(x, _)| x);
                    let left = columns.next().unwrap();
                    let right = columns.next_back().unwrap();
                    assert!(
                        left.abs_diff(region - 1 - right) <= 3,
                        "{name}: {left}..{right}"
                    );
                }
                assert_eq!(
                    Model::P0.preview_png(&svg, &t.media).unwrap(),
                    crate::raster::preview_png(&pixels, &t.media, head).unwrap()
                );
            }
        }
    }

    #[test]
    fn portable_roundtrip_preserves_media_and_unresolved_variables() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("模板.json");
        let mut t = Template::example();
        t.media.name = "自定义标签".into();
        t.media.length_mm = 60;
        t.media.printable_length_dots = 480;
        t.elements[0].text = "批次 {批号} / {seq}".into();
        t.elements[0].auto_size = true;
        t.elements[0].auto_wrap = Some(false);
        t.elements[1].center_anchor = true;
        export_template(&file, &t).unwrap();
        // Ensure updates replace the file and retain both media + placeholders.
        t.name = "第二版".into();
        export_template(&file, &t).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved["version"], TEMPLATE_VERSION);
        assert_eq!(saved.as_object().unwrap().len(), 3);
        assert_eq!(import_template(&file).unwrap(), t);
    }

    #[test]
    fn old_fonts_are_ignored_without_rewriting_the_source() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("old.json");
        let template = Template::example();
        for family in [
            "Cubic 11",
            "俐方體11號",
            "WQY + Terminus",
            "WenQuanYi Bitmap Song",
            "Terminus",
            "JetBrains Mono",
        ] {
            let mut input = json!({
                "format": TEMPLATE_FORMAT, "version": TEMPLATE_VERSION, "template": template
            });
            input["template"]["elements"][0]["font_family"] = json!(family);
            let original = input.to_string();
            fs::write(&file, &original).unwrap();
            let migrated = import_template(&file).unwrap();
            assert_eq!(migrated, template);
            assert_eq!(fs::read_to_string(&file).unwrap(), original);
            let saved = serde_json::to_value(&migrated).unwrap();
            assert!(saved["elements"][0].get("font_family").is_none());
            assert_eq!(serde_json::from_value::<Template>(saved).unwrap(), template);
        }
    }

    #[test]
    fn imports_v1_templates_with_legacy_element_boxes() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("old.json");
        let mut legacy = serde_json::to_value(Template::example()).unwrap();
        for field in legacy["elements"].as_array_mut().unwrap() {
            field.as_object_mut().unwrap().remove("id");
            field.as_object_mut().unwrap().remove("font_size");
            field.as_object_mut().unwrap().remove("module_size");
        }
        fs::write(
            &file,
            json!({"format": TEMPLATE_FORMAT, "version": 1, "template":legacy}).to_string(),
        )
        .unwrap();
        let template = import_template(&file).unwrap();
        assert_eq!(template.elements[2].module_size, None);
        crate::core::render_svg(&template, &Default::default(), "0001").unwrap();
    }

    #[test]
    fn rejects_malformed_unknown_missing_media_and_oversize() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("bad.json");
        fs::write(&file, "{ broken").unwrap();
        assert!(import_template(&file).is_err());

        fs::write(
            &file,
            json!({"format": TEMPLATE_FORMAT, "version": 25}).to_string(),
        )
        .unwrap();
        assert!(import_template(&file).unwrap_err().contains("25"));

        let mut legacy = serde_json::to_value(Template::example()).unwrap();
        legacy.as_object_mut().unwrap().remove("media");
        let envelope = json!({"format": TEMPLATE_FORMAT, "version": 1, "template": legacy});
        fs::write(&file, envelope.to_string()).unwrap();
        assert!(import_template(&file).unwrap_err().contains("不完整"));

        fs::write(&file, vec![b' '; MAX_PORTABLE_BYTES as usize + 1]).unwrap();
        assert!(import_template(&file).unwrap_err().contains("24 MiB"));
    }

    #[test]
    fn unfinished_layouts_roundtrip_and_render() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("draft.json");
        let mut overlapping = Template::example();
        overlapping.elements[1].y = overlapping.elements[0].y;
        let mut outside = Template::example();
        outside.elements[0].x = outside.media.printable_length_dots.into();
        let empty = Template {
            elements: Vec::new(),
            ..Template::example()
        };
        for draft in [empty, overlapping, outside] {
            export_template(&file, &draft).unwrap();
            assert_eq!(import_template(&file).unwrap(), draft);
            assert!(crate::core::render_svg(&draft, &Default::default(), "0001").is_ok());
        }
    }

    #[test]
    fn invalid_geometry_never_replaces_existing_export() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("existing.json");
        let good = Template::example();
        export_template(&file, &good).unwrap();
        let mut bad = good.clone();
        bad.elements[1].w = 0;
        assert!(export_template(&file, &bad).is_err());
        assert_eq!(import_template(&file).unwrap(), good);
        bad.elements[1].w = 1;
        bad.elements[1].x = i64::MAX;
        let envelope = json!({"format": TEMPLATE_FORMAT, "version": 1, "template": bad});
        fs::write(&file, envelope.to_string()).unwrap();
        assert!(import_template(&file).is_err());
    }
}
