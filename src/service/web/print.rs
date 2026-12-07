use super::*;
use crate::print_job::{PrintJob, PrintScope};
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
    transport: Option<Transport>,
}
impl Layout {
    fn parse(p: &Value) -> Result<Self> {
        let mut v: Self = decode(p)?;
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
    fn sheet(&self, i: usize, editing: bool) -> Result<(manual::Sheet, Value)> {
        let m = &self.template.media;
        let mut info =
            json!({"fields":core::variable_names(&self.template),"items":[],"warnings":[]});
        let pixels = match self.sample.as_deref() {
            Some("range") if i == 0 => raster::range_label(self.model, m)?,
            Some("range") => return Err("边界标定仅一张".into()),
            Some("quality") if self.model == Model::P2 => {
                let layout = quality::sample::Layout::build(m)?;
                info["count"] = json!(layout.count());
                info["omitted"] = json!(layout.omitted);
                layout.render(m, i)?
            }
            Some(_) => return Err("未知样张".into()),
            None => {
                let row = self.rows.get(i).ok_or("页码超出范围")?;
                let seq = self.sequence.at(i)?;
                let mut items = vec![];
                let margins = safety::load(self.model, m.id)?.dots(m);
                for (n, f) in self.template.elements.iter().enumerate() {
                    let (mut bounds, svg, error) = match core::editor_art(f, row, &seq, n) {
                        Ok((field, svg)) => (field, Some(svg), None),
                        Err(e) if editing => (f.clone(), None, Some(e)),
                        Err(e) => return Err(format!("第 {} 张，元素 {}，{e}", i + 1, n + 1)),
                    };
                    if editing {
                        let excess = svg
                            .as_deref()
                            .and_then(|svg| safety::Ink::measure(&bounds, svg))
                            .map(|ink| ink.excess(&bounds, margins, m.canvas_size()))
                            .unwrap_or_default();
                        let outside = core::outside_media(m, &bounds, svg.as_deref(), 0);
                        bounds.picture = None;
                        let breaks = if !f.detail_fields.is_empty() {
                            core::materialize(&f.text,row,&seq).ok().filter(|v|!v.is_empty()&&!v.contains('\n')).map(|value|json!({"points":crate::breaks::allowed(&f.breaks,&value),"value":value}))
                        } else {
                            None
                        };
                        info["items"].as_array_mut().unwrap().push(json!({"breaks":breaks,"field":bounds,"error":error,"excess":excess,"outside":outside}));
                    }
                    items.push((bounds, svg));
                }
                let svg = core::draft_svg(m, &items);
                self.model.rasterize_in_area(&svg, m, self.template.area)?
            }
        };
        let preview = raster::preview_png(&pixels, m, self.model.head_dots().unwrap())?;
        Ok((manual::Sheet { pixels, preview }, info))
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
    info["preview_id"] = json!(format!("{:x}", Sha256::digest(&s.pixels)));
    Ok(info)
}
fn replay(c: &Connection, id: &str, digest: &str) -> Result<bool> {
    let previous = c
        .query_row("select digest from web_submissions where id=?", [id], |r| {
            r.get::<_, String>(0)
        })
        .optional()
        .map_err(err)?;
    if let Some(value) = previous {
        if value != digest {
            return Err("该任务编号已用于其他内容".into());
        }
        return Ok(true);
    }
    Ok(false)
}
pub fn submit(c: &mut Connection, p: Value) -> Result<Value> {
    let job: Uuid = decode(&p["job_id"])?;
    let id = job.to_string();
    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&p).map_err(err)?));
    if replay(c, &id, &digest)? {
        return Ok(json!({"id":id}));
    }
    let v = Layout::parse(&p)?;
    let target = required(&p, "device")?;
    let m = db::machines(c)?
        .into_iter()
        .find(|m| m.id == target && m.model == v.model && !m.ambiguous)
        .ok_or("请选择对应机型的打印机")?;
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
        return Err("测试每次仅打印一张".into());
    }
    let scope = if batch {
        PrintScope::Batch
    } else {
        PrintScope::Current(v.index)
    };
    let count = if v.sample.is_some() {
        v.index.checked_add(1).ok_or("页码错误")?
    } else {
        v.rows.len()
    };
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
                .is_some_and(|hash| hash != format!("{:x}", Sha256::digest(&s.pixels)))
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
    let tx = c
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(err)?;
    if !replay(&tx, &id, &digest)? {
        manual::insert_local(&tx, &draft, Some(&m), &sheets, v.transport, job)?;
        tx.execute(
            "insert into web_submissions values(?,?)",
            params![id, digest],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok(json!({"id":id}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sample_queue_retains_reviewed_dots_on_legacy_databases() {
        let mut c = Connection::open_in_memory().unwrap();
        db::init(&c).unwrap();
        c.execute("alter table pages add column level integer", [])
            .unwrap();
        let device =
            db::register(&mut c, "ble:test", false, Model::P2, "P2", Some("sample")).unwrap();
        let mut t = Template::example();
        t.media = core::Media::for_model(Model::P2);
        t.elements.clear();
        for sample in ["quality", "range"] {
            let mut p = json!({"job_id":Uuid::new_v4(),"model":"P2","device":device,"template":t,"sample":sample,"confirm_stock":true,"previous_stock":null});
            let view = preview(&p).unwrap();
            p["preview_id"] = view["preview_id"].clone();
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
                raster::head_preview(&bytes, &t.media, Model::P2).unwrap()
            );
            c.execute(
                "update jobs set request=json_set(request,'$.density',1) where id=?",
                [id],
            )
            .unwrap();
            assert!(db::jobs(&c).unwrap().iter().any(|j| j.id == id));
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
