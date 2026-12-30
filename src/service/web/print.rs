use super::*;
use crate::{
    artwork::Error,
    print_job::{PrintJob, PrintScope},
    raster::Sheet,
};
use sha2::{Digest, Sha256};
#[derive(Deserialize)]
struct Layout {
    model: Model,
    template: Template,
    #[serde(default)]
    rows: Vec<core::Row>,
    #[serde(default)]
    sequence: core::Sequence,
    #[serde(default)]
    index: usize,
    #[serde(default)]
    sample: Option<String>,
    #[serde(default)]
    edit_id: Option<Uuid>,
    #[serde(default)]
    transport: Option<Transport>,
}
impl Layout {
    fn parse(p: &Value) -> Result<Self> {
        let mut v: Self = decode(p)?;
        if let Some(sample) = v.sample.as_deref() {
            if sample != "range" {
                return Err("不支持此样张，仅支持边界标定".into());
            }
            if v.index != 0 {
                return Err("边界标定仅一张".into());
            }
        }
        core::validate_template(&v.template)?;
        if !v.model.supports(&v.template.media) {
            return Err("设备不支持当前纸型".into());
        }
        if v.rows.is_empty() {
            v.rows.push(Default::default())
        }
        if v.rows.len() > core::MAX_BATCH {
            return Err("记录超过批量上限".into());
        }
        Ok(v)
    }
    fn sheet(&self, i: usize, editing: bool) -> Result<(Sheet, Value)> {
        let m = &self.template.media;
        let mut info =
            json!({"fields":core::variable_names(&self.template),"items":[],"warnings":[]});
        let pixels = if self.sample.is_some() {
            raster::range_label(self.model, m)?
        } else {
            let row = self.rows.get(i).ok_or("页码超出范围")?;
            let seq = self.sequence.at(i)?;
            let mut items = vec![];
            let margins = safety::load(self.model, m.id)?.dots(m);
            for (n, f) in self.template.elements.iter().enumerate() {
                let active = editing && self.edit_id == Some(f.id) && f.kind == core::Kind::Text;
                let (mut bounds, svg, lines, edit_lines, error) =
                    match core::Artwork::render(f, row, &seq, active) {
                        Ok(art) => (art.bounds, Some(art.image), art.lines, art.edit_lines, None),
                        Err(e) if editing => (f.clone(), None, Vec::new(), Vec::new(), Some(e)),
                        Err(e) => return Err(format!("第 {} 张，元素 {}，{e}", i + 1, n + 1)),
                    };
                if editing {
                    // Measure once per layer and reuse these exact dots for the
                    // interactive overlay, warning distances and die-cut test.
                    let mask = svg
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .map(raster::ink_mask)
                        .transpose()?;
                    let image = mask
                        .as_deref()
                        .map(|mask| raster::ink_preview(bounds.footprint(), mask))
                        .transpose()?;
                    let excess = mask
                        .as_deref()
                        .and_then(|mask| safety::Ink::measure(&bounds, mask))
                        .map(|ink| ink.excess(&bounds, margins, m.canvas_size()))
                        .unwrap_or_default();
                    let outside = core::outside_mask(m, &bounds, mask.as_deref(), 0);
                    bounds.picture = None;
                    let breaks = if f.fitted_text() {
                        core::materialize(&f.text,row,&seq).ok().filter(|v|!v.is_empty()&&!v.contains('\n')).map(|value|json!({"points":crate::breaks::allowed(&f.breaks,&value),"value":value}))
                    } else {
                        None
                    };
                    let overflow = f.fitted_text() && (bounds.w > f.w || bounds.h > f.h);
                    if overflow {
                        info["warnings"].as_array_mut().unwrap().push(json!(format!(
                            "元素 {} 已达最小字号 {} 点，内容超出文字框",
                            n + 1,
                            core::MIN_FONT_SIZE
                        )));
                    }
                    let mut item = json!({
                        "breaks":breaks, "field":bounds, "image":image, "lines":lines,
                        "overflow":overflow,
                        "error":error, "excess":excess, "outside":outside
                    });
                    if active {
                        item["edit_lines"] = json!(edit_lines);
                    }
                    info["items"].as_array_mut().unwrap().push(item);
                }
                items.push((bounds, svg));
            }
            let svg = core::draft_svg(m, &items);
            self.model.rasterize_in_area(&svg, m, self.template.area)?
        };
        Ok((
            Sheet::new(pixels, m, self.model.head_dots().unwrap())?,
            info,
        ))
    }
}
pub fn preview(p: &Value) -> Result<Value> {
    let v = Layout::parse(p)?;
    let (s, mut info) = v.sheet(v.index, true)?;
    let rect = v.template.area.paper_rect(&v.template.media, v.model)?;
    info["area"] = json!([rect.x, rect.y, rect.w, rect.h]);
    info["image"] = if v.sample.is_some() {
        json!(raster::head_preview(&s.pixels, &v.template.media, v.model)?)
    } else {
        json!(s.preview)
    };
    info["preview_id"] = json!(s.preview_id());
    Ok(info)
}

pub(super) struct Batch {
    pub draft: manual::Draft,
    pub machine: db::Machine,
    pub sheets: Vec<Sheet>,
    pub transport: Option<Transport>,
}

type SubmitResult<T> = std::result::Result<T, Error>;

pub(super) enum StockPolicy {
    RequireMatch,
    EditorConfirmation,
}

fn queue_error(e: impl std::fmt::Display) -> Error {
    Error::new("QUEUE_ERROR", e.to_string())
}

pub(super) fn target(c: &Connection, id: &str, model: Model) -> SubmitResult<db::Machine> {
    db::machines(c)
        .map_err(queue_error)?
        .into_iter()
        .find(|m| m.id == id && m.model == model && !m.ambiguous)
        .ok_or_else(|| Error::new("MODEL_MISMATCH", "请选择对应机型的打印机"))
}

fn replay(c: &Connection, id: &str, digest: &str) -> SubmitResult<bool> {
    let previous: Option<Option<String>> = c
        .query_row(
            "select digest from jobs left join web_submissions using (id) where id=?",
            [id],
            |r| r.get(0),
        )
        .optional()
        .map_err(queue_error)?;
    match previous {
        None => Ok(false),
        Some(Some(value)) if value == digest => Ok(true),
        Some(_) => Err(Error::new("JOB_CONFLICT", "该任务编号已用于其他内容")),
    }
}

/// Hash the complete original request before consuming its artwork. Only the
/// short transaction below can make a fully rendered batch visible to the worker.
pub(super) fn submit_batch(
    c: &mut Connection,
    job: Uuid,
    p: Value,
    policy: StockPolicy,
    prepare: impl FnOnce(&Connection, Value) -> SubmitResult<Batch>,
) -> SubmitResult<Value> {
    let id = job.to_string();
    let mut hasher = Sha256::new();
    serde_json::to_writer(&mut hasher, &p).map_err(queue_error)?;
    let digest = format!("{:x}", hasher.finalize());
    if replay(c, &id, &digest)? {
        return Ok(json!({"id":id}));
    }

    let Batch {
        draft,
        machine,
        sheets,
        transport,
    } = prepare(c, p)?;
    let tx = c
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(queue_error)?;
    if !replay(&tx, &id, &digest)? {
        let mut live = target(&tx, &machine.id, draft.model)?;
        if live.media != machine.media || live.material != machine.material {
            return Err(Error::new(
                "MEDIA_MISMATCH",
                "装纸登记已变化，请核对后再确认",
            ));
        }
        let stock = draft.media.id.to_string();
        if live.media.as_ref() != Some(&stock) {
            match policy {
                StockPolicy::RequireMatch => {
                    return Err(Error::new("MEDIA_MISMATCH", "请核对设备登记的装纸"))
                }
                StockPolicy::EditorConfirmation => {
                    super::super::set_stock(&tx, &live.id, draft.media.id, "")
                        .map_err(queue_error)?;
                    live.media = Some(stock);
                    live.material.clear();
                }
            }
        }
        manual::insert_local(&tx, &draft, &live, &sheets, transport, job).map_err(queue_error)?;
        tx.execute(
            "insert into web_submissions(id,digest) values(?,?)",
            params![id, digest],
        )
        .map_err(queue_error)?;
    }
    tx.commit().map_err(queue_error)?;
    Ok(json!({"id":id}))
}

pub fn submit(c: &mut Connection, p: Value) -> Result<Value> {
    let job: Uuid = decode(&p["job_id"])?;
    submit_batch(c, job, p, StockPolicy::EditorConfirmation, |c, p| {
        prepare_template(c, p).map_err(|e| Error::new("INVALID_TEMPLATE", e))
    })
    .map_err(|e| e.error)
}

fn prepare_template(c: &Connection, p: Value) -> Result<Batch> {
    let v = Layout::parse(&p)?;
    let m = target(c, required(&p, "device")?, v.model).map_err(|e| e.error)?;
    let stock = &v.template.media;
    if !media_list()?
        .iter()
        .any(|s| s == stock && v.model.offers(s))
    {
        return Err("请先选择已登记的标签规格".into());
    }
    if m.media.as_deref() != Some(&stock.id.to_string())
        && (p["confirm_stock"] != true || p.get("previous_stock") != Some(&json!(m.media)))
    {
        return Err("请核对实际装纸，换纸后再确认".into());
    }
    let batch = p["all"] == true && v.sample.is_none();
    let copies = if p["copies"].is_null() {
        1
    } else {
        decode(&p["copies"])?
    };
    if v.sample.is_some() && copies != 1 {
        return Err("边界标定每次仅打印一张".into());
    }
    let scope = if batch {
        PrintScope::Batch
    } else {
        PrintScope::Current(v.index)
    };
    let count = if v.sample.is_some() { 1 } else { v.rows.len() };
    if v.index >= count {
        return Err("页码超出范围".into());
    }
    let plan = PrintJob::new(scope, count, copies).ok_or("请检查打印张数和页码")?;
    let mut sheets = Vec::with_capacity(plan.records.len());
    for n in plan.records {
        let (s, _) = v.sheet(n, false)?;
        if n == v.index
            && p["preview_id"]
                .as_str()
                .is_some_and(|hash| hash != s.preview_id())
        {
            return Err("点阵已变化，请刷新预览后再打印".into());
        }
        sheets.push(s);
    }
    let draft = manual::Draft {
        model: v.model,
        media: stock.clone(),
        area: v.template.area,
        title: v.template.name,
        copies: plan.copies,
    };
    Ok(Batch {
        draft,
        machine: m,
        sheets,
        transport: v.transport,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn text_defaults_and_overflow_match_print_on_both_models() {
        for model in [Model::P0, Model::P2] {
            let mut t = Template::example();
            t.media = core::Media::for_model(model);
            t.elements.truncate(1);
            let f = &mut t.elements[0];
            f.text = "CW32".into();
            f.font_size = None;
            (f.x, f.y, f.w, f.h) = (80, 40, 10, 8);
            let id = f.id;
            let mut p = json!({"model":model,"template":t,"edit_id":id});
            assert_eq!(
                preview(&p).unwrap()["items"][0]["edit_lines"][0]["size"],
                32
            );
            let field = &mut p["template"]["elements"][0];
            field["auto_size"] = json!(true);
            field["text"] = json!("CW32\nL010");
            for rotation in [0, 90, 180, 270] {
                p["template"]["elements"][0]["rotation"] = json!(rotation);
                let result = preview(&p).unwrap();
                assert_eq!(result["warnings"].as_array().unwrap().len(), 1);
                let item = &result["items"][0];
                assert_eq!(item["lines"].as_array().unwrap().len(), 2);
                for i in 0..2 {
                    assert_eq!(item["lines"][i]["size"], 16);
                    assert_eq!(item["lines"][i]["rect"], item["edit_lines"][i]["rect"]);
                }
                let (sheet, _) = Layout::parse(&p).unwrap().sheet(0, false).unwrap();
                assert_eq!(result["image"], sheet.preview);
                assert!(sheet.pixels.iter().any(|&b| b != 0));
            }
            let field = &mut p["template"]["elements"][0];
            field["w"] = json!(100);
            field["h"] = json!(60);
            field["font_size"] = json!(12);
            let result = preview(&p).unwrap();
            assert_eq!(result["warnings"], json!([]));
            assert_eq!(result["items"][0]["lines"][0]["size"], 16);
        }
    }

    #[test]
    fn isolated_rotated_layer_matches_the_submitted_bitmap_including_transparency() {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let mut t = Template::example();
        t.media = core::Media::for_model(Model::P2);
        t.elements.truncate(1);
        for r in [0, 90, 180, 270] {
            let f = &mut t.elements[0];
            f.rotation = r;
            (f.x, f.y, f.w, f.h) = (70, 112, 60, 20);
            f.text = "{型号}".into();
            f.center_anchor = true;
            f.font_size = Some(12);
            let payload = json!({"model":"P2","template":t,"rows":[{"型号":"TLV75533PDBVR"}]});
            let result = preview(&payload).unwrap();
            let item = &result["items"][0];
            assert!(item.get("edit_lines").is_none());
            let mut editing = payload.clone();
            editing["edit_id"] = json!(t.elements[0].id);
            let live = preview(&editing).unwrap();
            assert_eq!(live["image"], result["image"]);
            assert_eq!(live["preview_id"], result["preview_id"]);
            let line = &live["items"][0]["edit_lines"][0];
            assert_eq!(line["start"], 0);
            assert_eq!(line["end"], 13);
            assert_eq!(line["carets"].as_array().unwrap().len(), 14);
            let b: core::Field = decode(&item["field"]).unwrap();
            let (width, height) = b.footprint();
            assert_eq!(line["rect"], json!([b.x, b.y, width, height]));
            let png = STANDARD
                .decode(
                    item["image"]
                        .as_str()
                        .unwrap()
                        .strip_prefix("data:image/png;base64,")
                        .unwrap(),
                )
                .unwrap();
            let layer = image::load_from_memory(&png).unwrap().to_rgba8();
            assert_eq!(layer.dimensions(), b.footprint());
            let (sheet, _) = Layout::parse(&payload).unwrap().sheet(0, false).unwrap();
            let across = t.media.canvas_size().1;
            let mut printed = 0;
            for (x, y, pixel) in layer.enumerate_pixels() {
                let pin = (384 - across) / 2 + across - 1 - (b.y as u32 + y);
                let byte = sheet.pixels[((b.x as u32 + x) * 48 + pin / 8) as usize];
                let dot = byte & (128 >> (pin % 8)) != 0;
                assert_eq!(pixel.0[3], if dot { 255 } else { 0 });
                printed += u32::from(dot);
            }
            assert!(printed > 0);
            assert_eq!(
                printed,
                sheet.pixels.iter().map(|b| b.count_ones()).sum::<u32>()
            );
        }
    }

    #[test]
    fn unsupported_sample_never_becomes_a_blank_print_or_updates_stock() {
        let mut c = Connection::open_in_memory().unwrap();
        db::init(&c).unwrap();
        let device =
            db::register(&mut c, "ble:test", false, Model::P2, "P2", Some("sample")).unwrap();
        let mut t = Template::example();
        t.media = core::Media::for_model(Model::P2);
        t.elements.clear();
        let p = json!({"job_id":Uuid::new_v4(),"model":"P2","device":device,"template":t,"sample":"quality","confirm_stock":true,"previous_stock":null});
        let error = preview(&p).unwrap_err();
        assert!(error.contains("仅支持边界标定"));
        assert_eq!(submit(&mut c, p).unwrap_err(), error);
        assert!(db::jobs(&c).unwrap().is_empty());
        assert!(db::machines(&c).unwrap()[0].media.is_none());
    }

    #[test]
    fn range_queue_retains_one_reviewed_page_on_legacy_databases() {
        for model in [Model::P0, Model::P2] {
            let mut c = Connection::open_in_memory().unwrap();
            db::init(&c).unwrap();
            c.execute("alter table pages add column level integer", [])
                .unwrap();
            let device =
                db::register(&mut c, "ble:test", false, model, "test", Some("sample")).unwrap();
            let mut t = Template::example();
            t.media = core::Media::for_model(model);
            t.elements.clear();
            let mut p = json!({"job_id":Uuid::new_v4(),"model":model,"device":device,"template":t,"sample":"range","confirm_stock":true,"previous_stock":null});
            let view = preview(&p).unwrap();
            p["preview_id"] = view["preview_id"].clone();
            p["index"] = json!(1);
            assert!(preview(&p).is_err());
            assert!(submit(&mut c, p.clone()).is_err());
            p["index"] = json!(0);
            p["copies"] = json!(2);
            assert!(submit(&mut c, p.clone()).is_err());
            p["copies"] = json!(1);
            let result = submit(&mut c, p).unwrap();
            let id = result["id"].as_str().unwrap();
            let bytes: Vec<u8> = c
                .query_row("select pixels from pages where job=?", [id], |r| r.get(0))
                .unwrap();
            assert_eq!(
                view["image"],
                raster::head_preview(&bytes, &t.media, model).unwrap()
            );
            c.execute(
                "update jobs set request=json_set(request,'$.density',1) where id=?",
                [id],
            )
            .unwrap();
            let jobs = db::jobs(&c).unwrap();
            assert_eq!(jobs.len(), 1);
            assert_eq!(jobs[0].id, id);
            assert_eq!(jobs[0].total, 1);
        }
    }

    #[test]
    fn confirmed_stock_and_preview_are_bound_to_one_submission() {
        let mut c = Connection::open_in_memory().unwrap();
        db::init(&c).unwrap();
        let device =
            db::register(&mut c, "ble:sample", false, Model::P2, "P2", Some("sample")).unwrap();
        let mut t = Template::example();
        t.media = core::Media::for_model(Model::P2);
        t.elements.truncate(1);
        t.elements[0].text = "TEST".into();
        let mut p = json!({"job_id":Uuid::new_v4(),"model":"P2","device":device,"template":t,"copies":3,"all":true});
        let view = preview(&p).unwrap();
        assert!(submit(&mut c, p.clone()).unwrap_err().contains("装纸"));
        p["confirm_stock"] = json!(true);
        p["previous_stock"] = Value::Null;
        p["preview_id"] = json!("changed");
        assert!(submit(&mut c, p.clone()).unwrap_err().contains("点阵"));
        assert!(db::jobs(&c).unwrap().is_empty());
        p["preview_id"] = view["preview_id"].clone();
        let result = submit(&mut c, p.clone()).unwrap();
        assert_eq!(submit(&mut c, p.clone()).unwrap(), result);
        p["copies"] = json!(2);
        assert!(submit(&mut c, p).is_err());
        let (n, img): (usize, String) = c
            .query_row("select count(*),preview from pages", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(n, 3);
        assert_eq!(img, view["image"]);
    }
}
