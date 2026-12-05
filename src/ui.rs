pub(crate) mod layout_controls;
mod safety;
use crate::core::{self, Field, Kind, Media, Sequence, Template};
use crate::{
    device::{Device, Model},
    editor::{self, Gesture},
    print_job::{PrintJob, PrintScope},
    storage,
    table::Table,
    workbook::{open_workbook, Workbook},
};
use dioxus::prelude::*;
use layout_controls::{AreaPicker, BreakEditor};
use std::sync::Arc;
use tokio::sync::Mutex;

#[component]
pub(crate) fn FontPicker(
    family: String,
    disabled: bool,
    #[props(default)] system_sans: bool,
    on_change: EventHandler<String>,
) -> Element {
    use crate::raster::{font_families, fonts, is_cubic_family, LABEL_FONT};

    let families = font_families();
    let default = is_cubic_family(&family);
    let selected = if default { LABEL_FONT } else { &family };
    let generic = system_sans && family == "sans-serif";
    rsx! {
        select {
            disabled,
            value: "{selected}",
            onchange: move |event| on_change.call(event.value()),
            option { value: LABEL_FONT, selected: default, "俐方体（默认）" }
            if system_sans {
                option { value: "sans-serif", selected: generic, "系统无衬线" }
            }
            if !default && !generic && families.binary_search(&family).is_err() {
                {
                    let available = fonts().faces().any(|face| face.families.iter().any(|(name, _)| name == &family));
                    let label = if available { family.clone() } else { format!("{family}（本机缺失）") };
                    rsx! {option {value: "{family}", selected: true, "{label}"}}
                }
            }
            for name in families.iter().filter(|n| !is_cubic_family(n) && !(system_sans && n.as_str() == "sans-serif")) {
                option { key: "{name}", value: "{name}", selected: *name == family, "{name}" }
            }
        }
    }
}

type RecordBreaks = std::collections::BTreeMap<(uuid::Uuid, usize, uuid::Uuid, String), Vec<usize>>;

fn record_template(mut template: Template, index: usize, overrides: &RecordBreaks) -> Template {
    for f in &mut template.elements {
        for ((_, _, _, value), points) in overrides.iter().filter(|((id, n, element, _), _)| {
            *id == template.id && *n == index && *element == f.id
        }) {
            f.breaks.insert(value.clone(), points.clone());
        }
    }
    template
}

struct DataFile {
    name: String,
    sheets: Vec<String>,
    sheet: String,
    book: Option<Arc<std::sync::Mutex<Workbook>>>,
    table: Result<Arc<Table>, String>,
}

impl DataFile {
    fn open(path: &std::path::Path) -> Result<Self, String> {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
        {
            if path.metadata().map_err(|_| "无法读取 CSV 文件。")?.len() > 2 * 1024 * 1024 {
                return Err("CSV 文件不得超过 2 MB。".into());
            }
            let text =
                std::fs::read_to_string(path).map_err(|_| "无法读取 CSV，请使用 UTF-8 编码。")?;
            return Ok(Self {
                name,
                sheets: vec![],
                sheet: String::new(),
                book: None,
                table: Ok(Arc::new(Table::from_csv(&text)?)),
            });
        }
        let mut book = open_workbook(path)?;
        let sheets = book.sheet_names().to_vec();
        let sheet = sheets[0].clone();
        let table = book.table(&sheet).map(Arc::new);
        if sheets.len() == 1 {
            table.as_ref().map_err(Clone::clone)?;
        }
        Ok(Self {
            name,
            sheets,
            sheet,
            book: Some(Arc::new(std::sync::Mutex::new(book))),
            table,
        })
    }
}

#[derive(Clone)]
enum FieldBinding {
    Column(usize),
    Fixed(String),
}

pub(crate) type Connection = Arc<Mutex<Device>>;
const UI_CSS: &str = include_str!("../assets/ui.css");
#[derive(Clone, Copy, PartialEq)]
struct CanvasDrag {
    pointer: i32,
    index: usize,
    id: uuid::Uuid,
    mode: Gesture,
    start: (f64, f64),
    dots_per_pixel: (f64, f64),
    turns: u8,
    delta: (i32, i32),
}

// Convert a screen-space motion back to the stock's X/Y axes.
fn stock_delta(turns: u8, dx: f64, dy: f64) -> (f64, f64) {
    match turns {
        1 => (dy, -dx),
        2 => (-dx, -dy),
        3 => (-dy, dx),
        _ => (dx, dy),
    }
}

impl CanvasDrag {
    fn delta_at(self, event: &PointerEvent) -> (i32, i32) {
        let point = event.client_coordinates();
        let (dx, dy) = stock_delta(self.turns, point.x - self.start.0, point.y - self.start.1);
        (
            (dx * self.dots_per_pixel.0).round() as i32,
            (dy * self.dots_per_pixel.1).round() as i32,
        )
    }
}

type CanvasItems = Memo<Vec<(Field, Option<String>)>>;

// Start from the visible geometry so an edit to a legacy template keeps its anchor.
fn edit_item(
    mut template: Signal<Template>,
    items: CanvasItems,
    index: usize,
    edit: impl FnOnce(&mut Field),
) {
    let Some(mut item) = items.read().get(index).map(|(item, _)| item.clone()) else {
        return;
    };
    edit(&mut item);
    if let Some(stored) = template.write().elements.get_mut(index) {
        *stored = item;
    }
}

fn edit_position(
    template: Signal<Template>,
    items: CanvasItems,
    index: usize,
    mode: Gesture,
    dx: i32,
    dy: i32,
) {
    if dx == 0 && dy == 0 {
        return;
    }
    edit_item(template, items, index, |item| {
        *item = editor::transform(item, mode, dx, dy);
    });
}

fn content_hint(kind: Kind) -> &'static str {
    match kind {
        Kind::Qr => "输入二维码内容",
        Kind::Barcode => "ABC123",
        Kind::Text => "输入文字",
        _ => "",
    }
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => "文字",
        Kind::Image => "图片",
        Kind::Qr => "二维码",
        Kind::Barcode => "Code 128",
        Kind::Line => "直线",
        Kind::Rectangle => "矩形",
        Kind::Ellipse => "椭圆",
    }
}

#[component]
pub fn App() -> Element {
    let mut template = use_signal(Template::default);
    let mut library = use_signal(|| storage::templates().unwrap_or_default());
    let mut values = use_signal(core::Row::new);
    let variables = use_memo(move || core::variable_names(&template.read()));
    let mut recent = use_signal(|| storage::recent_templates().unwrap_or_default());
    let mut selected_model = use_signal(Model::default);
    let recent_tiles = use_memo(move || {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let library = library.read();
        recent
            .read()
            .iter()
            .filter_map(|name| {
                let i = library.iter().position(|t| &t.name == name)?;
                let t = &library[i];
                if t.media.id != template.read().media.id || !selected_model().offers(&t.media) {
                    return None;
                }
                let sample = core::variable_names(t)
                    .into_iter()
                    .map(|k| (k, "1".into()))
                    .collect();
                let thumb = core::render_svg(t, &sample, "0001")
                    .ok()
                    .map(|svg| format!("data:image/svg+xml;base64,{}", STANDARD.encode(svg)));
                Some((i, name.clone(), t.media.width_mm, t.media.length_mm, thumb))
            })
            .collect::<Vec<_>>()
    });
    let media_library = use_signal(|| storage::media().unwrap_or_default());
    let mut csv_text = use_signal(String::new);
    let mut data_file = use_signal(|| None::<DataFile>);
    let mut bindings = use_signal(std::collections::BTreeMap::<String, FieldBinding>::new);
    let data_table = use_memo(move || {
        if let Some(file) = data_file.read().as_ref() {
            return file.table.clone().map(Some);
        }
        let text = csv_text.read();
        if text.trim().is_empty() {
            Ok(None)
        } else {
            Table::from_csv(&text).map(|table| Some(Arc::new(table)))
        }
    });
    let automatic = use_memo(move || match &*data_table.read() {
        Ok(Some(table)) => table.match_columns(&variables.read()),
        _ => Vec::new(),
    });
    let mut count = use_signal(|| 1usize);
    let mut start = use_signal(|| 1i64);
    let mut step = use_signal(|| 1i64);
    let mut pad = use_signal(|| 4usize);
    let stock_key = use_memo(move || (selected_model(), template.read().media.id));
    let mut view_revision = use_signal(|| 0usize);
    let saved_view = use_memo(move || {
        view_revision.read();
        let (model, stock) = stock_key();
        storage::saved_view(model, stock)
    });
    let mut page = use_signal(|| 0usize);
    let mut field = use_signal(|| 0usize);
    let mut record_breaks = use_signal(RecordBreaks::new);
    let mut editing_breaks =
        use_signal(|| None::<(uuid::Uuid, usize, uuid::Uuid, String, Option<Vec<usize>>)>);
    let mut canvas_pixels = use_signal(|| (0.0, 0.0));
    let mut drag = use_signal(|| None::<CanvasDrag>);
    let mut notice = use_signal(|| {
        match storage::templates()
            .and_then(|_| storage::media())
            .map(|_| ())
        {
            Ok(()) => (String::new(), false),
            Err(e) => (e, true),
        }
    });
    use_effect(move || {
        if let Err(e) = saved_view() {
            notice.set((e, true));
        }
    });
    let mut busy = use_signal(|| false);
    let mut device_panel = use_signal(|| false);
    let mut compact_pane = use_signal(|| "画布");
    let mut inspector_tab = use_signal(|| "规格");
    let mut usb_mode = use_signal(|| false);
    let mut target_alias = use_signal(String::new);
    use_future(move || async move {
        if let Err(e) = crate::service::ensure() {
            notice.set((e, true))
        }
    });

    let mut focus_content = use_signal(|| None::<uuid::Uuid>);
    let mut select_item = move |i: usize| {
        field.set(i);
        inspector_tab.set("属性");
        compact_pane.set("面板");
    };
    let mut dragged_layer = use_signal(|| None::<(i32, uuid::Uuid)>);
    let mut move_layer = move |from: usize, to: usize| {
        if !busy() && from != to {
            let mut draft = template.write();
            field.set(editor::move_layer(&mut draft.elements, from, to, field()));
        }
    };
    let mut remove_element = move |i: usize| {
        if busy() || i >= template.read().elements.len() {
            return;
        }
        template.write().elements.remove(i);
        if template.read().elements.is_empty() && inspector_tab() == "属性" {
            inspector_tab.set("规格");
        }
        let selected = field();
        if i <= selected {
            field.set(selected.saturating_sub(1));
        }
    };
    let mut connection = use_signal(|| None::<Connection>);
    let mut copies = use_signal(|| "1".to_owned());
    let mut manual = use_signal(|| None::<Arc<crate::service::manual::Draft>>);
    let mut active_job = use_signal(|| None::<String>);
    let mut range_label = use_signal(|| None::<crate::raster::RangeLabel>);
    let mut p2_density = use_signal(|| crate::p2::DEFAULT_DENSITY);
    let quality_open = use_signal(|| false);
    let mut quality_open = quality_open;
    let mut device_key = use_signal(String::new);
    let mut connect_open = use_signal(|| false);
    let mut printing = use_signal(|| false);
    let mut stop_requested = use_signal(|| false);

    let mut bluetooth_loss = use_signal(|| None::<String>);
    use_resource(move || {
        let session = connection.read().clone();
        async move {
            let Some(session) = session else { return };
            let monitor = session.lock().await.take_disconnect_monitor();
            let Some(monitor) = monitor else { return };
            monitor.await;
            if !connection
                .peek()
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &session))
            {
                return;
            }

            connection.set(None);
            range_label.set(None);
            if manual.peek().is_some() || active_job.peek().is_some() {
                return;
            }
            device_panel.set(true);
            if *printing.peek() {
                // The print task reports the loss together with its confirmed page count.
                stop_requested.set(true);
            } else {
                let model = selected_model.peek().name();
                bluetooth_loss.set(Some(format!(
                    "{model} 已离线。服务会继续查找 USB 和蓝牙连接。"
                )));
                if !notice.peek().1 {
                    notice.set((String::new(), false));
                }
            }
        }
    });

    let batch_rows = use_memo(move || {
        let data = data_table.read();
        if let Some(table) = data.as_ref().map_err(Clone::clone)? {
            let fields = variables.read();
            let mut columns = automatic();
            let choices = bindings.read();
            let mut fixed = core::Row::new();
            for (field, column) in fields.iter().zip(&mut columns) {
                if column.is_none() {
                    match choices.get(field) {
                        Some(FieldBinding::Column(index)) => *column = Some(*index),
                        Some(FieldBinding::Fixed(value)) => {
                            fixed.insert(field.clone(), value.clone());
                        }
                        None if template
                            .read()
                            .elements
                            .iter()
                            .any(|f| f.detail_fields.contains(field)) =>
                        {
                            fixed.insert(field.clone(), String::new());
                        }
                        None => {}
                    }
                }
            }
            return table.mapped_rows(&fields, &columns, &fixed);
        }
        let n = count();
        if !(1..=core::MAX_BATCH).contains(&n) {
            return Err(format!("记录数须为 1～{} 条。", core::MAX_BATCH));
        }
        let row = values.read();
        if row.is_empty() {
            Ok(vec![])
        } else {
            Ok(vec![row.clone(); n])
        }
    });
    let records = use_memo(move || {
        let rows = batch_rows.read();
        let rows = rows.as_ref().map_err(Clone::clone)?;
        let n = if rows.is_empty() { count() } else { rows.len() };
        if (1..=core::MAX_BATCH).contains(&n) {
            Ok(n)
        } else {
            Err(format!("记录数须为 1～{} 条。", core::MAX_BATCH))
        }
    });
    let using_table = data_file.read().is_some() || !csv_text.read().trim().is_empty();
    let table_record_count = data_table
        .read()
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .map_or(0, |t| t.rows.len());
    let label_count = records().unwrap_or(0);
    let current_page = page().min(label_count.saturating_sub(1));
    let number = current_page + 1;
    let effective_template = use_memo(move || {
        record_template(
            template(),
            page().min(records().unwrap_or(0).saturating_sub(1)),
            &record_breaks.read(),
        )
    });
    let preview = use_memo(move || {
        let n = records()?;
        let index = page().min(n - 1);
        let rows = batch_rows.read();
        let empty = core::Row::new();
        let row = rows
            .as_ref()
            .map_err(Clone::clone)?
            .get(index)
            .unwrap_or(&empty);
        let seq = Sequence {
            start: start(),
            step: step(),
            pad: pad(),
        };
        seq.at(index)
            .and_then(|serial| core::render_svg(&effective_template.read(), row, &serial))
            .map_err(|e| format!("第 {} 张：{e}", index + 1))
    });
    let validation = preview.read().as_ref().err().cloned();
    let invalid_page = validation.is_some();
    let is_busy = busy();
    let linked = connection.read().is_some();
    let model = selected_model();
    let model_name = model.name();

    let delivery = if model == Model::P0 {
        "已完成"
    } else if model != Model::P2 {
        "打印机已确认"
    } else {
        "已发送"
    };
    let (msg, error) = notice();
    let lost_link = bluetooth_loss();
    let show_link_error = lost_link.is_some();
    let error_message = lost_link.or_else(|| error.then(|| msg.clone()));

    let save_name = template.read().name.clone();
    let media = template.read().media.clone();
    let Media {
        width_mm,
        length_mm,
        printable_width_dots,
        printable_length_dots,
        ..
    } = media.clone();
    let w = printable_length_dots.clamp(1, core::MAX_MEDIA_LENGTH_DOTS);
    let h = printable_width_dots.clamp(1, core::MAX_MEDIA_WIDTH_DOTS);
    let turns = saved_view().ok().flatten().unwrap_or_else(|| {
        if w == h {
            model.reading_turns((w, h))
        } else {
            u8::from(h > w)
        }
    });
    let mut margin_revision = use_signal(|| 0u64);
    let saved_margins = use_memo(move || {
        margin_revision.read();
        let (model, id) = stock_key();
        safety::load(model, id)
    });
    use_effect(move || {
        if let Err(e) = saved_margins() {
            notice.set((e, true))
        }
    });
    let mut editing_margins = use_signal(|| None::<safety::Margins>);
    let margins = editing_margins().unwrap_or_else(|| saved_margins().unwrap_or_default());
    let safe_edges = margins.dots(&media);
    let insert_insets =
        safety::rotate(safe_edges, turns).map(|n| u32::try_from(n).unwrap_or(u32::MAX));
    let rotate_view = move |_| {
        let (model, stock) = stock_key();
        match storage::save_view(model, stock, (turns + 1) % 4) {
            Ok(()) => view_revision += 1,
            Err(e) => notice.set((e, true)),
        }
    };
    let arrow = crate::stock::feed_arrow(turns);
    let angle = u16::from(turns) * 90;
    let (view_w, view_h) = if turns % 2 == 1 { (h, w) } else { (w, h) };
    let view_ratio = f64::from(view_w) / f64::from(view_h);
    let canvas_items = use_memo(move || {
        let idx = page().min(records().unwrap_or(0).saturating_sub(1));
        let rows = batch_rows.read();
        let empty = core::Row::new();
        let row = rows
            .as_ref()
            .ok()
            .and_then(|rs| rs.get(idx))
            .unwrap_or(&empty);
        let serial = Sequence {
            start: start(),
            step: step(),
            pad: pad(),
        }
        .at(idx)
        .unwrap_or_else(|_| "{seq}".into());
        effective_template
            .read()
            .elements
            .iter()
            .enumerate()
            .map(|(i, f)| match core::editor_art(f, row, &serial, i) {
                Ok((mut effective, svg)) => {
                    effective.text.clone_from(&f.text);
                    (effective, Some(svg))
                }
                Err(_) => (f.clone(), None),
            })
            .collect::<Vec<_>>()
    });
    let dot_preview = use_memo(move || {
        let draft = template.read();
        let model = selected_model();
        match &*preview.read() {
            Ok(svg) => model.preview_in_area(svg, &draft.media, draft.area),
            Err(_) => {
                let svg = core::draft_svg(&draft.media, &canvas_items.read());
                model.preview_in_area(&svg, &draft.media, draft.area)
            }
        }
    });
    let feed_shift = 0;
    let outside = use_memo(move || {
        let draft = template.read();
        let media = &draft.media;
        let shift = 0;
        canvas_items
            .read()
            .iter()
            .filter(|(item, art)| core::outside_media(media, item, art.as_deref(), shift))
            .map(|(item, _)| item.id)
            .collect::<std::collections::HashSet<_>>()
    });
    let overlap = use_memo(move || core::check_overlap(&canvas_items.read()).err());
    let chosen = canvas_items
        .read()
        .get(field())
        .map(|(item, _)| item.clone());
    let ink_bounds = use_memo(move || {
        canvas_items
            .read()
            .iter()
            .map(|(f, art)| art.as_deref().and_then(|s| safety::Ink::measure(f, s)))
            .collect::<Vec<_>>()
    });
    let mut warnings = std::collections::BTreeMap::new();
    let mut hot = [false; 4];
    let mut selected_crosses_area = false;
    let mut warn_selected = None;
    let area = template.read().area;
    let clip = area
        .paper_rect(&media, model)
        .ok()
        .filter(|_| !area.is_full());
    for (i, ((item, _), ink)) in canvas_items
        .read()
        .iter()
        .zip(ink_bounds.read().iter())
        .enumerate()
    {
        let mut ink = *ink;
        let mut pos = item.clone();
        if let Some(d) = drag().filter(|d| d.id == item.id) {
            pos = editor::transform(item, d.mode, d.delta.0, d.delta.1);
            if d.mode == Gesture::Resize {
                let row = batch_rows
                    .read()
                    .as_ref()
                    .ok()
                    .and_then(|rs| rs.get(page()))
                    .cloned()
                    .unwrap_or_default();
                let seq = Sequence {
                    start: start(),
                    step: step(),
                    pad: pad(),
                }
                .at(page())
                .unwrap_or_default();
                ink = core::editor_art(&pos, &row, &seq, i)
                    .ok()
                    .and_then(|(f, s)| safety::Ink::measure(&f, &s));
            }
        }
        let Some(ink) = ink else { continue };
        if i == field() {
            if let Some(rect) = clip {
                selected_crosses_area = ink
                    .excess(
                        &pos,
                        [
                            rect.x.into(),
                            (w - rect.x - rect.w).into(),
                            rect.y.into(),
                            (h - rect.y - rect.h).into(),
                        ],
                        (w, h),
                    )
                    .iter()
                    .any(|v| *v > 0);
            }
        }
        let overflow = ink.excess(&pos, safe_edges, (w, h));
        if overflow.iter().all(|v| *v == 0) {
            continue;
        }
        for (edge, d) in hot.iter_mut().zip(overflow) {
            *edge |= d > 0
        }
        let details = safety::rotate(overflow, turns)
            .into_iter()
            .zip(["左", "右", "上", "下"])
            .filter(|(n, _)| *n > 0)
            .map(|(dots, side)| {
                format!(
                    "{side}侧 {:.2} mm",
                    dots as f64 * 25.4 / f64::from(media.dpi)
                )
            })
            .collect::<Vec<_>>()
            .join("、");
        let msg = format!("{}超出安全边界（{}）", kind_name(item.kind), details);
        if i == field() {
            warn_selected = Some(msg.clone())
        }
        warnings.insert(item.id, msg);
    }
    let warn_count = warnings.len();
    let warn_text = warn_selected.or_else(|| {
        warnings
            .values()
            .next()
            .filter(|_| warn_count == 1)
            .cloned()
    });
    let guide_style = format!(
        "left:{}%;right:{}%;top:{}%;bottom:{}%;",
        100. * safe_edges[0] as f64 / f64::from(w),
        100. * safe_edges[1] as f64 / f64::from(w),
        100. * safe_edges[2] as f64 / f64::from(h),
        100. * safe_edges[3] as f64 / f64::from(h)
    );
    let remove_corner = chosen.as_ref().map(|item| {
        let left = (item.x as f64 - f64::from(feed_shift)) / f64::from(w);
        let (width, height) = item.footprint();
        let right = left + f64::from(width) / f64::from(w);
        let top = item.y as f64 / f64::from(h);
        let bottom = top + f64::from(height) / f64::from(h);
        let (x, y) = match turns {
            1 => (1.0 - top, left),
            2 => (1.0 - left, 1.0 - bottom),
            3 => (bottom, 1.0 - right),
            _ => (right, top),
        };
        (100.0 * x, 100.0 * y)
    });
    let physical_caption = format!(
        "纸宽 {width_mm} × 走纸长 {length_mm} mm · {} dpi",
        media.dpi
    );
    let cut = media.effective_cut();
    // A schematic 1.5 mm corner is used only for the preview of unmeasured stock.
    let radius = match (cut.rounded, cut.regions_dots.is_empty(), cut.radius_dots) {
        (Some(true), true, 0) => 12,
        (Some(true), true, r) => r,
        _ => 0,
    };
    let paper_outline = format!(
        "border-radius:{}% / {}%",
        100.0 * f64::from(radius) / f64::from(w),
        100.0 * f64::from(radius) / f64::from(h)
    );

    let layout_name = match cut.combined {
        Some(true) => "组合标签 · ",
        Some(false) => "单张标签 · ",
        None => "",
    };
    let corner_name = match cut.rounded {
        Some(true) => "圆角 · ",
        Some(false) => "直角 · ",
        None => "",
    };
    let supported_media = model.offers(&media);
    let media_choices = use_memo(move || {
        core::builtin_media()
            .iter()
            .map(|(_, m, _)| m.clone())
            .chain(media_library.read().iter().cloned())
            .filter(|m| selected_model().offers(m))
            .collect::<Vec<_>>()
    });
    let media_selector = media_choices
        .read()
        .iter()
        .position(|m| m.id == media.id)
        .map(|i| i.to_string())
        .unwrap_or_default();
    let template_selector = library
        .read()
        .iter()
        .position(|t| t.id == template.read().id)
        .map(|i| i.to_string())
        .unwrap_or_default();

    let mut select_device_media = move |model: Model, loaded: Option<&str>| {
        selected_model.set(model);
        if model.offers(&template.peek().media) {
            return;
        }
        if let Some(stock) = core::builtin_media()
            .iter()
            .map(|(_, m, _)| m)
            .chain(media_library.read().iter())
            .find(|m| model.offers(m) && loaded == Some(m.id.to_string().as_str()))
            .cloned()
            .or_else(|| {
                (loaded.is_none() && template.peek().elements.is_empty())
                    .then(|| Media::for_model(model))
            })
        {
            template.write().media = stock;
            page.set(0);
        } else {
            inspector_tab.set("规格");
            compact_pane.set("面板");
        }
    };
    let mut offline_edit = use_signal(|| false);
    let mut auto_bound = use_signal(|| false);
    let mut bind_machine = move |m: crate::service::db::Machine| {
        if *device_key.peek() != m.id {
            p2_density.set(crate::p2::DEFAULT_DENSITY);
        }
        select_device_media(m.model, m.media.as_deref());
        usb_mode.set(m.usb);
        device_key.set(m.id.clone());
        target_alias.set(m.alias.clone());
        connection.set(Some(Arc::new(Mutex::new(Model::client(m)))));
    };
    use_future(move || async move {
        loop {
            if !*offline_edit.peek()
                && !*busy.peek()
                && !*printing.peek()
                && manual.peek().is_none()
            {
                if let Ok(machines) =
                    crate::service::db::open().and_then(|c| crate::service::db::machines(&c))
                {
                    let mut online = machines.into_iter().filter(|m| m.online);
                    match (online.next(), online.next()) {
                        (Some(m), None) if !m.ambiguous => {
                            if *device_key.peek() != m.id || connection.peek().is_none() {
                                bind_machine(m);
                                auto_bound.set(true);
                            }
                        }
                        (Some(_), Some(_)) if *auto_bound.peek() => {
                            connection.set(None);
                            device_key.set(String::new());
                            auto_bound.set(false);
                        }
                        _ => {}
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        }
    });
    let part_thumbnails = use_memo(move || {
        storage::presets()
            .iter()
            .filter(|p| {
                p.template
                    .elements
                    .iter()
                    .any(|f| !f.detail_fields.is_empty())
            })
            .filter_map(|p| {
                let svg = core::render_svg(&p.template, &p.values, "0001").ok()?;
                let png = Model::P0
                    .preview_in_area(&svg, &p.template.media, p.template.area)
                    .ok()?;
                Some((p.template.id, png))
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    });
    let mut load_template = move |item: Template| {
        editing_breaks.set(None);
        record_breaks.write().clear();
        let is_parts = |t: &Template| t.elements.iter().any(|f| !f.detail_fields.is_empty());
        if is_parts(&item) && is_parts(&template.peek()) {
            template.set(item);
            field.set(0);
            return;
        }
        if !core::variable_names(&item).is_empty() {
            inspector_tab.set("数据");
        }
        bindings.write().clear();
        values.set(core::Row::new());
        template.set(item);
        field.set(0);
        page.set(0);
    };
    let mut open_template = move |index: usize| {
        let Some(saved) = library.read().get(index).cloned() else {
            return;
        };
        match storage::record_template(&saved.name) {
            Ok(names) => recent.set(names),
            Err(e) => notice.set((e, true)),
        }
        load_template(saved);
    };
    let copy_count = copies.read().parse::<usize>().unwrap_or(0);
    let total =
        PrintJob::new(PrintScope::Batch, label_count, copy_count).map_or(0, |job| job.len());
    let batch_valid = total > 0;
    let can_print = supported_media && !is_busy && !printing() && label_count > 0;
    let mut start_breaks = move |i: usize| {
        let doc = effective_template();
        let Some(f) = doc.elements.get(i) else { return };
        if f.detail_fields.is_empty() {
            select_item(i);
            return;
        }
        let row = batch_rows()
            .ok()
            .and_then(|rows| rows.get(current_page).cloned())
            .unwrap_or_default();
        let seq = Sequence {
            start: start(),
            step: step(),
            pad: pad(),
        }
        .at(current_page)
        .unwrap_or_default();
        let Ok(value) = core::materialize(&f.text, &row, &seq) else {
            return;
        };
        if value.chars().count() < 2 {
            select_item(i);
            return;
        }
        if editing_breaks
            .peek()
            .as_ref()
            .is_some_and(|(id, n, fid, v, _)| {
                *id == doc.id && *n == current_page && *fid == f.id && *v == value
            })
        {
            return;
        }
        let key = (doc.id, current_page, f.id, value.clone());
        let previous = record_breaks.read().get(&key).cloned();
        editing_breaks.set(Some((doc.id, current_page, f.id, value, previous)));
        compact_pane.set("画布");
    };
    let mut dispatching = use_signal(|| false);
    let mut print_status = use_signal(String::new);
    let mut options_menu = use_signal(|| false);
    let mut review = use_signal(|| None::<(String, usize)>);
    let mut reviewing = use_signal(|| false);
    let mut submitted = move |id: String| {
        active_job.set(Some(id.clone()));
        printing.set(true);
        stop_requested.set(false);
        review.set(None);
        print_status.set("已排队".into());
        spawn(async move {
            loop {
                match crate::service::manual::progress(&id) {
                    Ok((phase, done, total, reason)) => {
                        let state = match phase.as_str() {
                            "ready" | "queued" => "已排队",
                            "sending" => "发送中",
                            "uncertain" => "待核对",
                            "held" => "等待处理",
                            _ => "已结束",
                        };
                        print_status.set(format!("{state} · {done}/{total} 张  {reason}"));
                        if phase == "uncertain" {
                            review.set(Some((id.clone(), done + 1)));
                        }
                        if !matches!(phase.as_str(), "ready" | "queued" | "sending") {
                            break;
                        }
                    }
                    Err(e) => {
                        print_status.set(format!("读取打印结果失败：{e}"));
                        break;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            }
            active_job.set(None);
            printing.set(false);
        });
    };
    let mut resolve_sheet = move |action: &str| {
        if let Some((id, page)) = review() {
            match crate::service::db::open()
                .and_then(|mut c| crate::service::db::resume_page(&mut c, &id, action, Some(page)))
            {
                Ok(()) => {
                    reviewing.set(false);
                    submitted(id);
                }
                Err(e) => notice.set((e, true)),
            }
        }
    };
    let mut reprint_sheet = resolve_sheet;
    let mut open_manual = move |scope: PrintScope, options: bool| {
        if *dispatching.peek() || *printing.peek() {
            return;
        }
        options_menu.set(false);
        let Some(job) = PrintJob::new(scope, label_count, copy_count) else {
            return;
        };
        let rows = match batch_rows() {
            Ok(r) => r,
            Err(e) => {
                notice.set((e, true));
                return;
            }
        };
        let seq = Sequence {
            start: start(),
            step: step(),
            pad: pad(),
        };
        let indices = match scope {
            PrintScope::Current(i) => i..i + 1,
            PrintScope::Batch => 0..label_count,
        };
        let mut record_inputs = Vec::new();
        let mut records = Vec::new();
        for i in indices {
            let t = record_template(template(), i, &record_breaks.read());
            let row = rows.get(i).cloned().unwrap_or_default();
            let serial = match seq.at(i) {
                Ok(s) => s,
                Err(e) => {
                    notice.set((e, true));
                    return;
                }
            };
            match core::render_svg(&t, &row, &serial) {
                Ok(svg) => records.push(svg),
                Err(e) => {
                    notice.set((format!("第 {} 张：{e}", i + 1), true));
                    return;
                }
            }
            record_inputs.push((t, row, serial));
        }
        let draft = Arc::new(crate::service::manual::Draft {
            model,
            media: template.peek().media.clone(),
            area: template.peek().area,
            title: template.peek().name.clone(),
            records,
            record_inputs,
            copies: job.copies,
            proof: matches!(scope, PrintScope::Current(_)),
            turns,
        });
        if options {
            manual.set(Some(draft));
            return;
        }
        dispatching.set(true);
        let copy = draft.clone();
        let density = p2_density();
        spawn(async move {
            match tokio::task::spawn_blocking(move || {
                crate::service::manual::try_direct(&copy, density)
            })
            .await
            {
                Ok(Ok(Some(id))) => submitted(id),
                Ok(Ok(None)) => manual.set(Some(draft)),
                Ok(Err(e)) => notice.set((e, true)),
                Err(e) => notice.set((e.to_string(), true)),
            }
            dispatching.set(false);
        });
    };
    let mut open_batch = open_manual;
    let mut open_options = open_manual;
    let mut batch_options = open_manual;
    let mut start_drag = move |event: PointerEvent, index: usize, mode: Gesture| {
        use dioxus::html::input_data::MouseButton;
        event.stop_propagation();
        if busy()
            || drag.peek().is_some()
            || !event.is_primary()
            || event.trigger_button() != Some(MouseButton::Primary)
        {
            return;
        }
        let (width, height) = *canvas_pixels.peek();
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let point = event.client_coordinates();
        field.set(index);
        inspector_tab.set("属性");
        drag.set(Some(CanvasDrag {
            pointer: event.pointer_id(),
            index,
            id: template.read().elements[index].id,
            mode,
            start: (point.x, point.y),
            turns,
            dots_per_pixel: (f64::from(w) / width, f64::from(h) / height),
            delta: (0, 0),
        }));
    };
    let project_name = env!("CARGO_PKG_NAME");
    rsx! {
        style { "{UI_CSS}" }
        div { class: "app",
            onpointermove:move |event| {
                let active = *drag.peek();
                if let Some(mut active) = active.filter(|d| d.pointer == event.pointer_id()) {
                    let delta = active.delta_at(&event);
                    if active.delta != delta { active.delta = delta; drag.set(Some(active)); }
                }
            },
            onpointerup:move |event| {
                let active = *drag.peek();
                if let Some(active) = active.filter(|d| d.pointer == event.pointer_id()) {
                    drag.set(None);
                    if !busy() && template.read().elements.get(active.index).is_some_and(|f|f.id == active.id) {
                        let (dx,dy) = active.delta_at(&event);
                        if dx==0 && dy==0 && active.mode==Gesture::Move {start_breaks(active.index);} else {edit_position(template,canvas_items,active.index,active.mode,dx,dy);}
                    }
                }
            },
            onpointercancel:move |event| { if drag.peek().is_some_and(|d| d.pointer == event.pointer_id()) { drag.set(None); } },
            if let Some(active) = drag() {
                div { class:"drag-surface", "aria-hidden":"true",
                    style:if active.mode == Gesture::Resize { "cursor:nwse-resize" } else { "cursor:grabbing" },
                    onpointerleave:move |event| { if event.pointer_id() == active.pointer { drag.set(None); } }
                }
            }
            if connect_open(){crate::service::panel::ConnectDevices{on_close:move |_|connect_open.set(false)}}
            if device_panel(){
                crate::service::panel::Center {open:device_panel,notice,on_connect:move |_|connect_open.set(true),
                    on_target:move |m:crate::service::db::Machine|{
                        offline_edit.set(false);auto_bound.set(false);bind_machine(m);device_panel.set(false);
                    },
                    on_offline:move |model|{offline_edit.set(true);auto_bound.set(false);connection.set(None);device_key.set(String::new());select_device_media(model,None);device_panel.set(false)}
                }
            }else if quality_open(){
                crate::quality::panel::QualityPanel {media:media.clone(),device:device_key(),connection,open:quality_open,notice,busy}
            } else {
            header { class: "bar device-header",
                div { class: "brand", h1 { "{project_name}" } span { class: "muted", "{physical_caption}" } if linked {span {class:"active-device", span {class:"device-dot connected"} "{target_alias}"}} }
                div { class:"actions job-actions",
                    if model == Model::P2 {
                        label { class:"printer-density", "打印浓度", select { disabled:is_busy, value:"{p2_density}", onchange:move |e| {
                            if let Ok(level) = e.value().parse::<u8>() {
                                p2_density.set(level);
                            }
                        }, for level in 1..=15 { option {value:"{level}", "{level}"} } } }
                    }

                }
                crate::service::panel::HeaderActions{destination:"打印中心",disabled:is_busy,on_connect:move |_|connect_open.set(true),on_switch:move |_|device_panel.set(true)}
                if !error && !msg.is_empty() {
                    span { class:"toolbar-notice muted", role:"status", "{msg}" }
                }
            }
            main { class: "workspace", "data-pane":compact_pane(),
                nav {class:"compact-panes","aria-label":"工作区视图",
                    for pane in ["画布","组件","面板"] {
                        button {type:"button","aria-pressed":compact_pane()==pane,onclick:move |_|compact_pane.set(pane),"{pane}"}
                    }
                    if compact_pane()=="面板" {
                        if let Ok(src)=&*dot_preview.read(){
                            svg{class:"compact-paper-preview",view_box:"0 0 {view_w} {view_h}",role:"img","aria-label":"本张打印预览",
                                g{transform:"translate({f64::from(view_w)/2.} {f64::from(view_h)/2.}) rotate({angle}) translate({-f64::from(w)/2.} {-f64::from(h)/2.})",
                                    image{href:"{src}",width:"{w}",height:"{h}"}
                                    if editing_margins().is_some() || warn_count>0{
                                        rect{x:"{safe_edges[0]}",y:"{safe_edges[2]}",width:"{(i64::from(w)-safe_edges[0]).saturating_sub(safe_edges[1]).max(0)}",height:"{(i64::from(h)-safe_edges[2]).saturating_sub(safe_edges[3]).max(0)}",fill:"none",stroke:"#865000",stroke_dasharray:"2 2",vector_effect:"non-scaling-stroke"}
                                    }
                                }
                            }
                        }
                    }
                }

                aside { class:"palette",
                    h2 { "插入组件" }
                    div {class:"palette-grid",
                                for (kind,text,w,h,label,icon) in [(Kind::Text,"",136,24,"文字","M3 5h13M9.5 5v14M14 11h7m-3.5 0v8"),(Kind::Qr,"",86,86,"二维码","M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h3v3h4v4h-7z"),(Kind::Barcode,"",190,40,"条形码","M3 4v16m3-16v16m4-16v16m2-16v16m4-16v16m4-16v16"),(Kind::Text,"{seq}",48,24,"序号","M7 3L5 21M16 3l-2 18M3 9h18M2 15h18"),(Kind::Line,"",80,2,"直线","M4 20L20 4"),(Kind::Rectangle,"",80,40,"矩形","M3 5h18v14H3z"),(Kind::Ellipse,"",48,48,"椭圆","M21 12a9 7 0 1 1-18 0 9 7 0 1 1 18 0z")] {
                                    button { r#type: "button", disabled: is_busy, onclick: move |_| {
                                        let m = template.read().media.clone();
                                        let (across, down) = (view_w,view_h);
                                        let i = template.read().elements.len();
                                        if i >= core::MAX_FIELDS { notice.set((format!("每个模板最多放置 {} 个元素。", core::MAX_FIELDS), true)); return; }
                                        let w = w.min(across).max(1);
                                        let h = h.min(down).max(1);
                                        let offset = 4 + 8 * (i as u32 % 8);
                                        let mut item=Field {detail_fields:Vec::new(), breaks: Default::default(), rotation:0,stroke_dots:1,filled:false,id:uuid::Uuid::new_v4(), picture:None, kind, text: text.into(), x:0, y:0, w, h, font_family:None,font_size:(kind == Kind::Text).then_some(crate::raster::CUBIC_NATIVE_SIZE), module_size:matches!(kind, Kind::Barcode | Kind::Qr).then_some(2)};
                                        if text.is_empty() && matches!(kind,Kind::Text|Kind::Qr|Kind::Barcode){focus_content.set(Some(item.id));}
                                        editor::insert_in_view(&mut item,m.canvas_size(),turns,offset,0,insert_insets);template.write().elements.push(item);
                                        select_item(i);
                                    }, svg {view_box:"0 0 24 24","aria-hidden":"true",path { d:icon }} span {"{label}"} }
                                }
                                button { r#type:"button", disabled:is_busy, onclick:move |_| {
                                    if busy() {return;}
                                    if template.read().elements.len() >= core::MAX_FIELDS {
                                        notice.set((format!("每个模板最多放置 {} 个元素。", core::MAX_FIELDS),true));return;
                                    }
                                    busy.set(true);
                                    let stock=template.read().media.clone();
                                    spawn(async move {
                                        if let Some(file)=rfd::AsyncFileDialog::new().add_filter("图片", &["png","jpg","jpeg","bmp"]).pick_file().await {
                                            let path=file.path().to_owned();
                                            match tokio::task::spawn_blocking(move ||crate::picture::import(&path,(view_w,view_h))).await {
                                                Ok(Ok(mut item))=>{let index=template.read().elements.len();editor::insert_in_view(&mut item,stock.canvas_size(),turns,4+8*(index as u32%8),0,insert_insets);template.write().elements.push(item); select_item(index);}
                                                Ok(Err(reason))=>notice.set((reason,true)),
                                                Err(_)=>notice.set(("读取图片失败。".into(),true)),
                                            }
                                        }
                                        busy.set(false);
                                    });
                                }, svg {view_box:"0 0 24 24","aria-hidden":"true",path {d:"M3 4h18v16H3z M3 16l6-6 5 5 3-3 4 4 M15 8h1"}} span {"图片"} }
                    }
                    if !template.read().elements.is_empty() {
                        div {class:"section-row layer-heading",
                            h2 { "画布元素" }
                            if template.read().elements.len() > 1 {
                                div {class:"actions", role:"group", "aria-label":"元素层级",
                                    button {r#type:"button", title:"上移一层", "aria-label":"上移一层",
                                        disabled:is_busy || field() + 1 >= template.read().elements.len(),
                                        onclick:move |_| move_layer(field(),field()+1), "↑"}
                                    button {r#type:"button", title:"下移一层", "aria-label":"下移一层",
                                        disabled:is_busy || field()==0,
                                        onclick:move |_| move_layer(field(),field()-1), "↓"}
                                }
                            }
                        }
                        ol {class:"elements", "aria-label":"画布元素，最前层在上",
                            "data-reordering":dragged_layer.read().is_some(),
                            onpointerleave:move |_| dragged_layer.set(None),
                            onpointercancel:move |_| dragged_layer.set(None),
                            onpointerup:move |_| dragged_layer.set(None),
                            for (i, object) in template.read().elements.iter().enumerate().rev() {
                                {
                                    let id = object.id;
                                    let kind = kind_name(object.kind);
                                    let content = object.text.trim();
                                    let name = if content.is_empty() { kind } else { content };
                                    rsx! {
                                        li { key:"{id}", class:"element-entry",
                                            onpointerup:move |event| {
                                                let source = *dragged_layer.peek();
                                                if let Some((_,id))=source.filter(|(pointer,_)| *pointer == event.pointer_id()) {
                                                    let from=template.peek().elements.iter().position(|f| f.id==id);
                                                    if let Some(from)=from { move_layer(from,i); }
                                                }
                                            },
                                            button { class:"element-select", r#type:"button", disabled:is_busy, "aria-pressed":field() == i,
                                                title:"{name}", onclick:move |_| select_item(i),
                                                onpointerdown:move |event| {
                                                    if event.is_primary() && event.trigger_button() == Some(dioxus::html::input_data::MouseButton::Primary) {
                                                        dragged_layer.set(Some((event.pointer_id(),id)));
                                                    }
                                                },
                                                if !content.is_empty() { span {class:"layer-kind","{kind}"} }
                                                span {class:"layer-name","{name}"}
                                                if let Some(msg)=warnings.get(&id){span{class:"safety-warning",title:"{msg}","aria-label":"{msg}","⚠"}}
                                            }
                                            button { class:"element-remove danger", r#type:"button", disabled:is_busy,
                                                "aria-label":"删除{name}", title:"删除元素",
                                                onclick:move |_| remove_element(i), "×"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !outside.read().is_empty() {
                                button { r#type:"button", class:"danger", disabled:is_busy || outside.read().is_empty(),
                                    onclick:move |_| {
                                        if busy() {return;}
                                        let ids=outside();
                                        let mut draft=template.write();
                                        let selected=draft.elements.get(field()).map(|item|item.id);
                                        draft.elements.retain(|item|!ids.contains(&item.id));
                                        let next=selected.and_then(|id| draft.elements.iter().position(|item|item.id == id))
                                            .unwrap_or_else(||field().min(draft.elements.len().saturating_sub(1)));
                                        field.set(next);
                                        if draft.elements.is_empty() && inspector_tab()=="属性" {inspector_tab.set("规格");}
                                    }, "删除越界元素"
                                }
                    }
                }
                section { class: "editor", "aria-label": "标签设计",
                    div { class: "section-row",
                        h2 { class:"document-title", "{save_name}" }

                        div { class:"actions",
                            button { r#type:"button", title:"顺时针旋转编辑视图 90°", onclick:rotate_view, "出纸 {arrow} · 旋转" }
                    if printing() {
                        button { r#type:"button", disabled:stop_requested(), onclick:move |_| {if let Some(id)=active_job(){match crate::service::manual::stop(&id){Ok(())=>stop_requested.set(true),Err(e)=>notice.set((e,true))}}else{stop_requested.set(true)}},
                            if stop_requested() { "正在停止…" } else { "停止后续打印" }
                        }
                    } else {
                            button { class:"primary", disabled:!can_print || invalid_page || dispatching(), onclick:move |_|open_manual(PrintScope::Current(current_page),false), "打印这张" }
                            if total>1 {button { disabled:!can_print || invalid_page || dispatching(), onclick:move |_|open_batch(PrintScope::Batch,false), "打印全部 {total} 张" }}
                            button { disabled:!can_print || invalid_page || dispatching(), onclick:move |_|{if total>1 {options_menu.toggle()} else {open_options(PrintScope::Current(current_page),true)}}, "打印选项" }
                        }
                        }
                        if options_menu(){div{class:"actions",button{onclick:move |_|open_options(PrintScope::Current(current_page),true),"这张的打印选项"} button{onclick:move |_|batch_options(PrintScope::Batch,true),"全部的打印选项"}}}
                        if dispatching() {span{role:"status","正在准备打印…"}}
                        else if !print_status.read().is_empty(){span{class:"print-result",role:"status","{print_status}"}}
                        if review.read().is_some() {
                            if reviewing(){div{class:"actions",button{onclick:move |_|resolve_sheet("printed"),"已出纸，继续"}button{onclick:move |_|reprint_sheet("reprint"),"补打本张并继续"}button{onclick:move |_|reviewing.set(false),"取消"}}}
                            else {button{onclick:move |_|reviewing.set(true),"核对本张"}}
                        }
                    }
                    div { class:"preview-layout",
                        div { class: "preview",
                            div { class:"dot-viewport",
                                div { class:"label-sheet",
                                    style:"--sheet-ratio:{view_ratio};aspect-ratio:{view_w}/{view_h}",
                                    div { id:"label-canvas", class:"label-canvas", style:"{paper_outline};position:absolute;left:50%;top:50%;width:{100.0*f64::from(w)/f64::from(view_w)}%;height:{100.0*f64::from(h)/f64::from(view_h)}%;transform:translate(-50%,-50%) rotate({angle}deg)", "aria-label":"标签画布",
                                        "data-w":"{w}", "data-h":"{h}", "data-disabled":"{is_busy}",
                                        onresize:move |event| {
                                            if let Ok(size) = event.get_content_box_size() {
                                                canvas_pixels.set((size.width,size.height));
                                            }
                                        },
                                        if let Ok(src) = &*dot_preview.read() {
                                            img { class:"dot-print", src:"{src}", draggable:false, alt:"标签打印效果" }
                                        }
                                        if editing_margins().is_some() || drag().is_some() || warn_count>0 {
                                            div{class:"safety-guide",style:"{guide_style}","aria-hidden":"true","data-left":hot[0],"data-right":hot[1],"data-top":hot[2],"data-bottom":hot[3]}
                                        }
                                        if template.read().area != crate::area::PrintArea::Full {
                                            if let Ok(rect)=template.read().area.paper_rect(&media,model) {
                                                div {class:"print-area-guide","aria-hidden":"true",style:"left:{100.0*f64::from(rect.x)/f64::from(w)}%;top:{100.0*f64::from(rect.y)/f64::from(h)}%;width:{100.0*f64::from(rect.w)/f64::from(w)}%;height:{100.0*f64::from(rect.h)/f64::from(h)}%"}
                                            }
                                        }
                                        for (i,(item,valid,empty)) in canvas_items.read().iter().map(|(item, art)| {
                                            let bounds = match drag().filter(|d| d.id == item.id) {
                                                Some(d) => editor::transform(item, d.mode, d.delta.0, d.delta.1),
                                                None => item.clone(),
                                            };
                                            (bounds, art.is_some(), art.as_deref()==Some(""))
                                        }).enumerate() {
                                            button {
                                                key:"{item.id}", r#type:"button", class:"canvas-element",
                                                "aria-label":"画布元素 {kind_name(item.kind)} {item.text}",
                                                "aria-pressed":field() == i, "data-invalid":!valid,
                                                disabled:is_busy,
                                                "data-kind": match item.kind { Kind::Qr=>"qr", Kind::Image=>"image", _=>"other" }, "data-module":item.module_size.unwrap_or(0),
                                                "data-index":"{i}", "data-x":"{item.x}", "data-y":"{item.y}", "data-w":"{item.w}", "data-h":"{item.h}",
                                                style:"left:{100.0 * (item.x as f64 - f64::from(feed_shift)) / f64::from(w)}%;top:{100.0 * item.y as f64 / f64::from(h)}%;width:{100.0 * f64::from(item.footprint().0.max(1)) / f64::from(w)}%;height:{100.0 * f64::from(item.footprint().1.max(1)) / f64::from(h)}%",
                                                onpointerdown:move |event| start_drag(event,i,Gesture::Move),
                                                onclick:move |_| {field.set(i);inspector_tab.set("属性");start_breaks(i);},
                                                onkeydown:move |event| {
                                                    let unit: i32=if event.modifiers().shift() {10} else {1};
                                                    let (sx,sy)=match event.key() {Key::ArrowLeft=>(-unit,0),Key::ArrowRight=>(unit,0),Key::ArrowUp=>(0,-unit),Key::ArrowDown=>(0,unit),_=>return};
                                                    let (dx,dy)=stock_delta(turns,f64::from(sx),f64::from(sy));
                                                    let (mut dx,mut dy)=(dx as i32,dy as i32);
                                                    let mode = if event.modifiers().alt() {
                                                        if item.kind == Kind::Text { return; }
                                                        let columns = i32::try_from((item.w / item.module_size.unwrap_or(1).max(1)).max(1)).unwrap_or(i32::MAX);
                                                        if item.kind == Kind::Qr || (item.kind == Kind::Barcode && !item.swaps_axes()) { dx = dx.saturating_mul(columns); }
                                                        if item.kind == Kind::Qr || (item.kind == Kind::Barcode && item.swaps_axes()) { dy = dy.saturating_mul(columns); }
                                                        Gesture::Resize
                                                    } else { Gesture::Move };
                                                    event.prevent_default();
                                                    field.set(i);
                                                    edit_position(template,canvas_items,i,mode,dx,dy);
                                                },
                                                if empty && matches!(item.kind,Kind::Barcode|Kind::Qr){
                                                    svg{class:"empty-code",view_box:"0 0 24 24", preserve_aspect_ratio:"none","aria-hidden":"true",
                                                        g{transform:"rotate({item.rotation} 12 12)",
                                                            if item.kind==Kind::Qr {
                                                                path{d:"M3 3h5v5H3z M11 3h3v3h-3z M16 4h5v4h-5z M4 11h3v4H4z M9 9h5v5H9z M17 11h3v3h-3z M3 18h5v3H3z M11 16h3v5h-3z M16 17h5v4h-5z"}
                                                            } else {path{d:"M2 3h2v18H2z M6 3h1v18H6z M9 3h3v18H9z M14 3h2v18h-2z M18 3h1v18h-1z M21 3h1v18h-1z"}}
                                                        }
                                                    }
                                                }
                                                if empty {
                                                    span{class:"canvas-content-hint","aria-hidden":"true",
                                                        style:"--hint-turn:{item.rotation}deg",span{"{content_hint(item.kind)}"}}
                                                }
                                                if field() == i && item.kind != Kind::Text {
                                                    span { class:"resize-handle", onpointerdown:move |event| start_drag(event,i,Gesture::Resize), title:if item.kind==Kind::Line {"拖动调整长度"}else{"拖动缩放"},style:if item.kind!=Kind::Line {""}else if (item.rotation+angle)%180==0 {"cursor:ew-resize"}else{"cursor:ns-resize"}, "aria-hidden":"true" }
                                                }
                                            }
                                        }
                                        if let Some((tid,idx,fid,value,_))=editing_breaks().filter(|(id,n,_,_,_)|*id==template.read().id && *n==current_page) {
                                            {let doc=effective_template();let row=batch_rows().ok().and_then(|r|r.get(idx).cloned()).unwrap_or_default();
                                             let seq=Sequence{start:start(),step:step(),pad:pad()}.at(idx).unwrap_or_default();
                                             let data=doc.elements.iter().find(|f|f.id==fid).and_then(|f|{
                                                let mut lines=core::part_lines(f,&row,&seq).ok()?;
                                                lines.retain(|l|!l.heading);
                                                for line in &mut lines{line.rect[0]-=i64::from(feed_shift);}
                                                Some((lines,f.rotation,crate::breaks::allowed(&f.breaks,&value)))
                                             });
                                             if let Some((lines,rotation,points))=data{
                                                let key=(tid,idx,fid,value.clone());
                                                rsx!{svg{class:"canvas-breaks",view_box:"0 0 {w} {h}",preserve_aspect_ratio:"none",
                                                    layout_controls::DotGaps{value,lines,rotation,points:points.clone(),on_toggle:move |i|{record_breaks.write().insert(key.clone(),layout_controls::toggle_point(points.clone(),i));}}
                                                }}
                                             } else {rsx!{}}
                                            }
                                        }
                                    }
                                    if let (Some(item), Some((x,y))) = (&chosen, remove_corner) {
                                        button { class:"element-remove canvas-remove danger", hidden:drag().is_some(), r#type:"button", disabled:is_busy,
                                            style:"--corner-x:{x}%;--corner-y:{y}%",
                                            "aria-label":"删除选中的{kind_name(item.kind)}", title:"删除元素",
                                            onclick:move |_| remove_element(field()), "×"
                                        }
                                    }
                                }
                            }
                        }
                        div { class:"preview-controls", role:"group", "aria-label":"翻页和打印张数",
                            div { class: "pager",
                                button { r#type: "button", disabled: current_page == 0 || is_busy, onclick: move |_| page.set(current_page.saturating_sub(1)), "上一张" }
                                if label_count > 0 { span { "{number} / {label_count}" } } else { span { "0 / 0" } }
                                button { r#type: "button", disabled: current_page + 1 >= label_count || is_busy, onclick: move |_| page.set(current_page + 1), "下一张" }
                            }
                            div { class:"print-summary",
                                label { "每条份数", input { r#type:"number", min:1, max:core::MAX_BATCH, disabled:is_busy, value:"{copies}", oninput:move |e| copies.set(e.value()) } }
                                if label_count > 0 {
                                    if batch_valid {
                                        p { class:"muted", "{label_count} 条 × {copy_count} 份，共 {total} 张" }
                                    } else {
                                        p { class:"error inline", "请调整每条份数，单批总量须为 1～500 张。" }
                                    }
                                }
                            }
                        }
                    }
                    if !supported_media {
                        p { class: "muted", "待选规格 · 当前显示原稿" }
                    }
                    if using_table && canvas_items.read().iter().any(|(_,art)| art.as_ref().is_some_and(|a|a.contains("data-small-line='0-true'") || a.contains("data-small-line='1-true'"))) {
                        p {class:"muted","本页打印字号偏小"}
                    }
                    if template.read().elements.is_empty() {
                        p { class:"muted", "从组件栏选择要插入的内容。" }
                    } else if let Some(reason) = validation.or_else(|| dot_preview.read().as_ref().err().cloned()) {
                        p { class: "error inline", "{reason}" }
                    }
                    if let Some((tid,idx,fid,value,previous))=editing_breaks().filter(|(id,n,_,_,_)|*id==template.read().id && *n==current_page) {
                        {let context=effective_template();let row=batch_rows().ok().and_then(|r|r.get(idx).cloned()).unwrap_or_default();
                         let serial=Sequence{start:start(),step:step(),pad:pad()}.at(idx).unwrap_or_default();
                         if let Some(f)=context.elements.iter().find(|f|f.id==fid && core::materialize(&f.text,&row,&serial).ok().as_ref()==Some(&value)) {
                             let key=(tid,idx,fid,value.clone());let reset_key=key.clone();
                             let summary=core::part_lines(f,&row,&serial).map(|mut lines|{lines.retain(|l|!l.heading);format!("第 {} / {} 条 · {}",idx+1,label_count,layout_controls::line_summary(&lines))}).unwrap_or_default();
                             let points=crate::breaks::allowed(&f.breaks,&value);
                             rsx!{BreakEditor{key:"{fid}:{idx}:{value}", value:value.clone(),current:points,summary,
                                 on_change:move|v|{record_breaks.write().insert(key.clone(),v);},
                                 on_cancel:move |_|{if let Some(v)=&previous{record_breaks.write().insert(reset_key.clone(),v.clone());}else{record_breaks.write().remove(&reset_key);}editing_breaks.set(None);},
                                 on_done:move |_|editing_breaks.set(None)}}
                         }else{rsx!{}}
                        }
                    }
                    if !outside.read().is_empty() { p {class:"muted", "有 {outside.read().len()} 个元素超出可打印区域，实物可能印不全。"} }
                    if selected_crosses_area {p {class:"muted",role:"status","所选元素超出打印范围，范围外留白。"}} else if warn_count>0 {p{class:"safety-warning",role:"status",if warn_count>1 {"{warn_count} 个元素超出安全边界"} if let Some(msg)=&warn_text {if warn_count>1 {" · "} "{msg}"}}}
                    if let Some(reason)=overlap() {p {class:"muted", "{reason}"}}
                }
                aside { class: "inspector",
                    nav { class:"inspector-nav","aria-label":"工作台面板",
                        for tab in ["规格","模板","数据","属性"] {
                            button { r#type:"button",disabled:tab=="属性" && chosen.is_none(),"aria-pressed":inspector_tab()==tab,onclick:move |_| inspector_tab.set(tab),"{tab}" }
                        }
                    }
                    if inspector_tab()=="属性" {
                        if let Some(object) = chosen {
                            h2 { "{kind_name(object.kind)}属性" }
                            if let Some(picture) = &object.picture {
                                div { class:"image-settings",
                                    label { "黑白阈值 {picture.threshold}", input { r#type:"range", min:0,max:255,value:"{picture.threshold}",disabled:is_busy,
                                        oninput:move |e| if let Ok(value)=e.value().parse::<u8>() {
                                            edit_item(template,canvas_items,field(),|f| if let Some(p)=&mut f.picture {p.threshold=value;});
                                        }
                                    } }
                                    label { input { r#type:"checkbox", checked:picture.dither,disabled:is_busy,onchange:move |e| {
                                        edit_item(template,canvas_items,field(),|f| if let Some(p)=&mut f.picture {p.dither=e.checked();});
                                    } } "抖动" }
                                    label { input { r#type:"checkbox", checked:picture.invert,disabled:is_busy,onchange:move |e| {
                                        edit_item(template,canvas_items,field(),|f| if let Some(p)=&mut f.picture {p.invert=e.checked();});
                                    } } "反色" }
                                }
                            } else if matches!(object.kind,Kind::Rectangle | Kind::Ellipse) {
                                div { class:"image-settings",
                                    label { input {r#type:"checkbox",checked:object.filled,disabled:is_busy,onchange:move |e|
                                        edit_item(template,canvas_items,field(),|item| item.filled=e.checked()) } "实心" }
                                    if !object.filled {
                                        label { "边线 / 点",input {r#type:"number",min:1,value:"{object.stroke_dots}",disabled:is_busy,oninput:move |e| {
                                            if let Ok(n @ 1..) = e.value().parse() {edit_item(template,canvas_items,field(),|item|item.stroke_dots=n);}
                                        } } }
                                    }
                                }
                            } else if object.kind != Kind::Line {
                                label { key:"{object.id}",class:"element-content", "内容", input { placeholder:content_hint(object.kind),onmounted:move |e| async move {
                                    if *focus_content.peek()==Some(object.id){focus_content.set(None);let _=e.set_focus(true).await;}
                                },disabled: is_busy, value: "{object.text}", oninput: move |e| {
                                    edit_item(template,canvas_items,field(),|item| item.text = e.value());
                                } } }
                            }
                            div { class:"coords numeric",
                                for (name, value, horizontal) in [("X", object.x, true), ("Y", object.y, false)] {
                                    label { "{name} / 点", input { r#type:"number", disabled:is_busy, value:"{value}", oninput:move |e| {
                                        if let Ok(v) = e.value().parse() {
                                            edit_item(template,canvas_items,field(),|item| if horizontal { item.x = v; } else { item.y = v; });
                                        }
                                    } } }
                                }
                                label { "元素旋转", select { disabled:is_busy, value:"{object.rotation}", onchange:move |e| {
                                    if let Ok(angle @ (0 | 90 | 180 | 270)) = e.value().parse::<u16>() {
                                        edit_item(template,canvas_items,field(),|item| item.rotation = angle);
                                    }
                                },
                                    for angle in [0u16,90,180,270] { option { value:"{angle}",selected:object.rotation==angle, "{angle}°" } }
                                } }
                                if object.kind == Kind::Text {
                                    label { "字体", FontPicker {
                                        family:object.font_family.as_deref().unwrap_or(crate::raster::LABEL_FONT).to_owned(),
                                        disabled:is_busy,
                                        on_change:move |name:String| {
                                            edit_item(template,canvas_items,field(),|item| {
                                                item.font_family=(name!=crate::raster::LABEL_FONT).then_some(name);
                                            });
                                        },
                                    } }
                                    label { "字号 / 点", input { r#type:"number", min:"1", max:core::MAX_MEDIA_WIDTH_DOTS, disabled:is_busy,
                                        value:object.text_size(), oninput:move |e| {
                                            if let Ok(size @ 1..=core::MAX_MEDIA_WIDTH_DOTS) = e.value().parse::<u32>() {
                                                edit_item(template,canvas_items,field(),|item| item.font_size = Some(size));
                                            }
                                        }
                                    } }
                                } else if object.kind == Kind::Image || object.kind.is_shape() {
                                    for (name,value,is_width) in [(if object.kind==Kind::Line {"长度 / 点"} else {"宽 / 点"},object.w,true),(if object.kind==Kind::Line {"线宽 / 点"} else {"高 / 点"},object.h,false)] {
                                        label { "{name}", input { r#type:"number", min:1, max:if is_width {core::MAX_MEDIA_LENGTH_DOTS} else {core::MAX_MEDIA_WIDTH_DOTS},
                                            disabled:is_busy,value:"{value}", oninput:move |e| {
                                                let max=if is_width {core::MAX_MEDIA_LENGTH_DOTS} else {core::MAX_MEDIA_WIDTH_DOTS};
                                                if let Ok(n)=e.value().parse::<u32>() {if (1..=max).contains(&n) {
                                                    edit_item(template,canvas_items,field(),|f| if is_width {f.w=n;} else {f.h=n;});
                                                }}
                                            }
                                        } }
                                    }
                                } else {
                                    label { "模块 / 点", input { r#type:"number", min:"1", max:core::MAX_MEDIA_WIDTH_DOTS, disabled:is_busy,
                                        value:object.module_size.unwrap_or(2), oninput:move |e| {
                                            if let Ok(size @ 1..=core::MAX_MEDIA_WIDTH_DOTS) = e.value().parse::<u32>() {
                                                edit_item(template,canvas_items,field(),|item| item.module_size = Some(size));
                                            }
                                        }
                                    } }
                                }
                                if object.kind == Kind::Barcode {
                                    label { "条高 / 点", input { r#type:"number", min:"1", disabled:is_busy,
                                        value:object.h, oninput:move |e| {
                                            if let Ok(v @ 1..) = e.value().parse::<u32>() {
                                                edit_item(template,canvas_items,field(),|item| item.h = v);
                                            }
                                        }
                                    } }
                                }
                            }
                            div { class:"alignment-grid", role:"group", "aria-label":"相对标签对齐",
                                for (label,horizontal,edge,guide,bars) in [
                                    ("靠左",true,0,"M4 3v18","M6 6h13v4H6z M6 14h8v4H6z"),
                                    ("水平居中",true,1,"M12 2v20","M3 6h18v4H3z M7 14h10v4H7z"),
                                    ("靠右",true,2,"M20 3v18","M5 6h13v4H5z M10 14h8v4h-8z"),
                                    ("靠上",false,0,"M3 4h18","M6 6h4v13H6z M14 6h4v8h-4z"),
                                    ("垂直居中",false,1,"M2 12h20","M6 3h4v18H6z M14 7h4v10h-4z"),
                                    ("靠下",false,2,"M3 20h18","M6 5h4v13H6z M14 10h4v8h-4z"),
                                ] {
                                    button { r#type:"button",disabled:is_busy,onclick:move |_| {
                                        edit_item(template,canvas_items,field(),|item|editor::align(item,(w,h),turns,feed_shift,horizontal,edge));
                                    },
                                        svg {view_box:"0 0 24 24","aria-hidden":"true",
                                            path {d:guide,stroke:"currentColor",stroke_width:"1.5"}
                                            path {d:bars,fill:"currentColor"}
                                        }
                                        span {"{label}"}
                                    }
                                }
                            }
                            button { r#type:"button",disabled:is_busy || template.read().elements.len()>=core::MAX_FIELDS,onclick:move |_| {
                                let mut draft=template.write();
                                let Some(mut duplicate)=draft.elements.get(field()).cloned() else {return;};
                                duplicate.id=uuid::Uuid::new_v4();
                                duplicate.x=duplicate.x.saturating_add(4);
                                duplicate.y=duplicate.y.saturating_add(4);
                                field.set(draft.elements.len());
                                draft.elements.push(duplicate);
                            },"复制所选元素" }
                            span { class:"muted", "占用 {object.footprint().0} × {object.footprint().1} 点" }
                        }

                    }
                    if inspector_tab()=="规格" {
                    section { class: "region",
                        label { "规格（纸宽 × 走纸长）", select { autofocus:!supported_media, onmounted:move |e| async move {if !supported_media {let _=e.set_focus(true).await;}}, disabled: is_busy, value: "{media_selector}", onchange: move |e| {
                            if let Ok(i) = e.value().parse::<usize>() {
                                if let Some(stock) = media_choices.read().get(i).cloned() {
                                    template.write().media = stock;
                                    page.set(0);
                                }
                            }
                        },
                            if media_selector.is_empty() {
                                option { value:"", if supported_media {"{media.name}（模板规格）"} else {"选择规格…"} }
                            }
                            for (i, entry) in media_choices.read().iter().enumerate() {
                                option { key:"{i}", value:"{i}", "{entry.name}" }
                            }
                        } }
                            safety::SafetyPicker {key:"safe-{model:?}-{media.id}-{turns}",saved:saved_margins().unwrap_or_default(),model,stock:media.id,turns,on_preview:move|v|editing_margins.set(v),on_saved:move|_|margin_revision+=1,on_error:move|e|notice.set((e,true))}
                            AreaPicker {key:"{model:?}-{media.id}",area:template.read().area,model,media:media.clone(),on_change:move|v|{if let Err(e)=template.write().set_print_area(v,model){notice.set((e,true));}}}
                        span {class:"muted","{layout_name}{corner_name}点阵 {printable_length_dots} × {printable_width_dots} 点"}
                            if supported_media && model==Model::P2 {button {disabled:is_busy,onclick:move |_| quality_open.set(true),"打印质量校准"}}
                            if supported_media && ((model == Model::P2 && (width_mm,length_mm,w,h)==(40,30,240,320))) {
                                button { r#type:"button", disabled:is_busy, onclick:move |_| {
                                    match crate::raster::range_label(model, &template.read().media, usb_mode()) {
                                        Ok(label) => { range_label.set(Some(label)); }
                                        Err(reason) => notice.set((reason, true))
                                    }
                                }, "标定四边范围" }
                            }


                    }
                    }
                    if inspector_tab()=="模板" {
                    section { class: "region", "aria-label":"模板库",
                        if supported_media {
                            div {class:"part-layouts",
                                for preset in storage::presets().iter().filter(|p| p.template.media.id==media.id && part_thumbnails.read().contains_key(&p.template.id)) {
                                    button {key:"{preset.template.id}",type:"button",disabled:is_busy,
                                        "aria-pressed":template.read().elements.first().is_some_and(|f| !f.detail_fields.is_empty() && f.w==preset.template.elements[0].w),
                                        onclick:move |_|load_template(preset.template.duplicate()),
                                        img {class:"part-thumb",src:"{part_thumbnails.read()[&preset.template.id]}",alt:""}
                                        "{preset.template.name.split('·').next_back().unwrap().trim()}"
                                    }
                                }
                            }
                            div {class:"actions",
                                for preset in storage::presets().iter().filter(|p| p.template.media.id==media.id && !part_thumbnails.read().contains_key(&p.template.id)) {
                                    button {key:"{preset.template.id}",type:"button",disabled:is_busy,
                                        onclick:move |_|load_template(preset.template.duplicate()),
                                        "{preset.template.name.split('·').next().unwrap().trim()}"
                                    }
                                }
                            }
                        }
                        if !recent_tiles.read().is_empty() {
                            span { class:"muted","最近使用" }
                            div { class:"recent-templates",
                                for (index,name,width,length,thumb) in recent_tiles() {
                                    button { key:"{name}", r#type:"button", disabled:is_busy, onclick:move |_| open_template(index),
                                        if let Some(src) = thumb { img {src,alt:""} }
                                        span { "{name}" } small { "{width} × {length} mm" }
                                    }
                                }
                            }
                        }
                        if supported_media && library.read().iter().any(|t| t.media.id==media.id) {
                            label { "本机模板", select { disabled: is_busy, value: "{template_selector}", onchange: move |e| {
                                if let Ok(i) = e.value().parse::<usize>() {
                                    open_template(i);
                                }
                            },
                                option { value: "", selected:template_selector.is_empty(), "选择模板…" }
                                for (i, entry) in library.read().iter().enumerate().filter(|(_,t)|t.media.id==media.id) {
                                    option { key:"{entry.id}", value:"{i}", selected:entry.id==template.read().id, "{entry.name}" }
                                }
                            } }
                        }
                        label { "模板名称", input { id:"template-name", disabled: is_busy, value: "{save_name}", oninput: move |e| template.write().name=e.value() } }
                        div { class: "actions",
                            button { r#type: "button", disabled: is_busy, onclick: move |_| {
                                let mut item = template();
                                item.name = item.name.trim().to_owned();
                                if item.name.is_empty() { notice.set(("请输入模板名称。".to_string(), true)); return; }
                                if let Err(e)=core::validate_template(&item) { notice.set((e,true)); return; }
                                let mut entries = library();
                                if entries.iter().any(|t| t.id!=item.id && t.name==item.name) {notice.set(("模板名称已被使用，请更换名称。".into(),true));return;}
                                if let Some(old) = entries.iter_mut().find(|existing| existing.id == item.id) { *old = item.clone(); }
                                else { entries.push(item.clone()); }
                                match storage::save_templates(&entries) {
                                    Ok(()) => { library.set(entries); template.set(item); notice.set(("模板已保存在本机。".to_string(), false)); }
                                    Err(e) => notice.set((e, true)),
                                }
                            }, "保存模板" }
                            button { r#type: "button", disabled: is_busy, onclick: move |_| {
                                let mut draft = template.read().duplicate();
                                draft.name = storage::available_name(&format!("{} 副本", draft.name.trim()), &library.read());
                                template.set(draft);
                                notice.set(("正在编辑副本，保存后加入本机模板。".into(),false));
                            }, "复制为新模板" }
                            button { r#type: "button", disabled: is_busy, onclick: move |_| {
                                let media = template.read().media.clone();
                                let draft = Template {area:Default::default(),id:uuid::Uuid::new_v4(),name:storage::available_name("未命名模板", &library.read()), media, elements:Vec::new()};
                                values.set(core::Row::new()); template.set(draft); field.set(0); page.set(0);
                                notice.set(("已新建空白模板。".to_string(), false));
                            }, "新建空白" }
                            button { r#type:"button", disabled:is_busy, onclick:move |_| {
                                if busy() {return;}
                                let item=template();
                                if let Err(e)=core::validate_template(&item) { notice.set((e,true)); return; }
                                busy.set(true);
                                spawn(async move {
                                    if let Some(path)=rfd::AsyncFileDialog::new().set_file_name("label-template.json").add_filter("标签模板", &["json"]).save_file().await {
                                        notice.set(match storage::export_template(path.path(),&item) {
                                            Ok(())=>("已导出模板。".into(),false),Err(e)=>(e,true)
                                        });
                                    }
                                    busy.set(false);
                                });
                            }, "导出" }
                            button { r#type:"button", disabled:is_busy, onclick:move |_| {
                                if busy() {return;}
                                busy.set(true);
                                spawn(async move {
                                    if let Some(path)=rfd::AsyncFileDialog::new().add_filter("标签模板", &["json"]).pick_file().await {
                                        match storage::import_template(path.path()) {
                                            Ok(item)=>{load_template(item);notice.set(("已导入模板，保存后才会加入本机模板列表。".into(),false));}
                                            Err(e)=>notice.set((e,true)),
                                        }
                                    }
                                    busy.set(false);
                                });
                            }, "导入模板" }

                        }

                    }
                    }
                    if inspector_tab()=="数据" {
                    if !variables.read().is_empty() && !using_table {
                        section { class:"region template-inputs",
                            h2 { "填写模板" }
                            for key in variables() {
                                {let small=canvas_items.read().iter().any(|(f,art)| {
                                    let line=if f.detail_fields.contains(&key) {1} else if f.text==format!("{{{key}}}") {0} else {return false};
                                    art.as_ref().is_some_and(|a|a.contains(&format!("data-small-line='{line}-true'")))
                                });
                                rsx!{label { key:"{key}", "{key}", input {disabled:is_busy, value:values.read().get(&key).cloned().unwrap_or_default(),
                                    oninput:move |e| {values.write().insert(key.clone(),e.value());}
                                } if small {small { "打印字号偏小" }} }}}
                            }
                        }
                    }
                    section { class: "region",
                        h2 { "批量与递增" }
                        div { class:"actions",
                            button { r#type:"button", disabled:is_busy, onclick:move |_| {
                                if busy() { return; }
                                busy.set(true);
                                spawn(async move {
                                    if let Some(file) = rfd::AsyncFileDialog::new()
                                        .add_filter("Excel / CSV", &["xlsx", "xls", "xlsm", "csv"]).pick_file().await {
                                        let path = file.path().to_owned();
                                        match tokio::task::spawn_blocking(move || DataFile::open(&path)).await {
                                            Ok(Ok(file)) => {
                                                data_file.set(Some(file));
                                                csv_text.set(String::new());editing_breaks.set(None);record_breaks.write().clear();
                                                bindings.write().clear();
                                                page.set(0);
                                                notice.set((String::new(), false));
                                            }
                                            Ok(Err(reason)) => notice.set((reason, true)),
                                            Err(_) => notice.set(("无法读取表格文件。".into(), true)),
                                        }
                                    }
                                    busy.set(false);
                                });
                            }, "导入表格" }
                            if using_table {
                                button { r#type:"button", disabled:is_busy, onclick:move |_| {
                                    data_file.set(None); csv_text.set(String::new());editing_breaks.set(None);record_breaks.write().clear(); bindings.write().clear(); page.set(0);
                                }, "移除数据" }
                            }
                        }
                        if let Some(file) = data_file.read().as_ref() {
                            span { class:"muted toolbar-notice", "{file.name}" }
                            if file.sheets.len() > 1 {
                                label { "工作表", select { value:"{file.sheet}", disabled:is_busy, onchange:move |event| {
                                    let sheet = event.value();
                                    let Some(book) = data_file.read().as_ref().and_then(|f| f.book.clone()) else {return;};
                                    busy.set(true);
                                    spawn(async move {
                                        let name = sheet.clone();
                                        let result = tokio::task::spawn_blocking(move || {
                                            book.lock().map_err(|_| "请重新导入工作簿。".to_owned())?.table(&name).map(Arc::new)
                                        }).await.unwrap_or_else(|_| Err("无法读取工作表。".into()));
                                        if let Some(file) = data_file.write().as_mut() {
                                            file.sheet = sheet;
                                            file.table = result;
                                            editing_breaks.set(None);record_breaks.write().clear();
                                        }
                                        bindings.write().clear();
                                        page.set(0);
                                        busy.set(false);
                                    });
                                },
                                    for sheet in &file.sheets { option { key:"{sheet}", value:"{sheet}", "{sheet}" } }
                                } }
                            }
                        } else {
                            details {
                                summary { "粘贴 CSV" }
                                label { "CSV 数据", textarea { rows:3, disabled:is_busy, spellcheck:false, value:"{csv_text}", placeholder:"名称,编号",
                                    oninput:move |e| { csv_text.set(e.value());editing_breaks.set(None);record_breaks.write().clear(); bindings.write().clear(); page.set(0); }
                                } }
                            }
                        }
                        if let Ok(Some(table)) = &*data_table.read() {
                            for (key, col) in variables().into_iter().zip(automatic()) {
                                if col.is_none() {
                                    {
                                        let selected = match bindings.read().get(&key) {
                                            Some(FieldBinding::Column(index)) => index.to_string(),
                                            Some(FieldBinding::Fixed(_)) => "fixed".into(),
                                            None => String::new(),
                                        };
                                        let pick_key = key.clone();
                                        let edit_key = key.clone();
                                        rsx! {
                                            div { key:"{key}", class:"region",
                                                label { "{key}", select { disabled:is_busy, value:"{selected}", onchange:move |e| {
                                                    let value = e.value();
                                                    let mut choices = bindings.write();
                                                    if value == "fixed" {
                                                        choices.insert(pick_key.clone(), FieldBinding::Fixed(values.read().get(&pick_key).cloned().unwrap_or_default()));
                                                    } else if let Ok(index) = value.parse::<usize>() {
                                                        choices.insert(pick_key.clone(), FieldBinding::Column(index));
                                                    } else {
                                                        choices.remove(&pick_key);
                                                    }
                                                    page.set(0);
                                                },
                                                    option { value:"", if template.read().elements.iter().any(|f|f.detail_fields.contains(&edit_key)) {"留空"} else {"请选择对应列"} }
                                                    for (i, header) in table.headers.iter().enumerate() {
                                                        {
                                                            let sample: String = table.rows.iter().map(|row| row[i].trim())
                                                                .find(|cell| !cell.is_empty()).unwrap_or_default().chars().take(20).collect();
                                                            let caption = if sample.is_empty() { header.clone() } else { format!("{header}（{sample}）") };
                                                            rsx! { option { value:"{i}", "第 {i+1} 列 · {caption}" } }
                                                        }
                                                    }
                                                    option { value:"fixed", "填写固定值" }
                                                } }
                                                if let Some(FieldBinding::Fixed(value)) = bindings.read().get(&key) {
                                                    input { "aria-label":"{key}固定值", value:"{value}", disabled:is_busy,
                                                        oninput:move |e| {bindings.write().insert(edit_key.clone(), FieldBinding::Fixed(e.value()));}
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        } else if let Err(reason) = &*data_table.read() {
                            p { class:"error inline", "{reason}" }
                        }
                        div { class: "coords numeric",
                            label { "记录数", input { r#type: "number", min: 1, max: "500", disabled: is_busy || using_table, value: if using_table { table_record_count } else { count() }, oninput: move |e| if let Ok(v) = e.value().parse() {count.set(v); page.set(0);} } }
                            label { "起号", input { r#type: "number", disabled: is_busy, value: "{start}", oninput: move |e| if let Ok(v) = e.value().parse() {start.set(v);} } }
                            label { "步长", input { r#type: "number", disabled: is_busy, value: "{step}", oninput: move |e| if let Ok(v) = e.value().parse() {step.set(v);} } }
                            label { "位数", input { r#type: "number", min: 0, max: "18", disabled: is_busy, value: "{pad}", oninput: move |e| if let Ok(v) = e.value().parse() {pad.set(v);} } }
                        }
                        p { class: "muted", "用 {{seq}} 代表递增号，用 {{列名}} 引用模板字段或表格列。同一记录的各份使用相同序号。" }
                    }
                    }
                }
            }
            }
            if let Some(reason) = error_message {
                dialog { key:"{show_link_error}", id:"print-error-dialog", "data-link-loss":show_link_error, class:"dialog native-dialog", "aria-labelledby":"print-error-title", "aria-describedby":"print-error-message",
                    onmounted: move |_| {
                        let _=document::eval("const dialog = document.getElementById('print-error-dialog'); if (dialog && !dialog.open) { dialog.addEventListener('cancel', e=>e.preventDefault()); dialog.addEventListener('click', e=>{ if(e.target.closest('button')) { dialog.close(); if(dialog.dataset.linkLoss==='true') document.getElementById('connect-printer')?.focus(); const name=document.getElementById('template-name'); if(dialog.textContent.includes('请输入模板名称') && name) name.focus(); } }); dialog.showModal(); dialog.querySelector('button').focus(); }");
                    },
                    h2 { id:"print-error-title", if show_link_error { "打印机已断开" } else { "操作未完成" } }
                    p { id:"print-error-message", "{reason}" }
                    div { class:"actions",
                        button { r#type:"button", class:"primary", onclick: move |_| {
                            if show_link_error { bluetooth_loss.set(None); } else { notice.set((String::new(), false)); }
                        }, "确认" }
                    }
                }
            }
            if let Some(draft)=manual(){
                crate::service::manual::Confirm{draft,initial_density:p2_density(),on_close:move |_|manual.set(None),on_submit:move |id:String|{manual.set(None);submitted(id)}}
            }
            if let Some(label)=range_label(){
                dialog {id:"print-dialog",class:"dialog native-dialog","aria-label":"四边范围标定",
                    onmounted:move |_|{let _=document::eval("document.getElementById('print-dialog').showModal()");},
                    oncancel:move |_|range_label.set(None),
                    h2{"{model_name} 四边范围标定"}
                    div{class:"range-preview",img{src:"{label.preview}",alt:"先出纸边朝上的四边标定点阵"}}
                    p{"箭头朝上读。T 是先出纸边，B 是最后出纸边，L、R 分别是纸面左、右边。每阶 1 点，每个长刻度 8 点。"}
                    if model==Model::P2{p{"40 × 30 mm 标签居中装纸。实线标出纸边，虚线距边 1 mm。"}}
                    div{class:"actions",button{onclick:move |_|range_label.set(None),"取消"}button{class:"primary",disabled:!linked||is_busy,onclick:move |_|{
                        let Some(session)=connection() else{return};let Some(label)=range_label.write().take() else{return};
                        let stock=template.peek().media.clone();let level=p2_density().max(1);busy.set(true);
                        spawn(async move{
                            match session.lock().await.print_stock(&label.page,level,&stock).await{
                                Ok(())=>notice.set((format!("{delivery} 1 张"),false)),Err(e)=>notice.set((e,true))
                            }
                            busy.set(false);
                        });
                    },"打印标定页"}}
                }
            }
        }
    }
}
