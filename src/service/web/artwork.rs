//! The format field is specific to HTTP. Template callers, MCP and local RPC
//! retain their original contracts and share only the final submission path.
use super::{manual, media_list, print, safety, Connection, Model};
use crate::{
    artwork::{render_page, Error, PageContent, Region, RenderedPage},
    core::Media,
    print_job::{PrintJob, PrintScope},
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

pub(super) const FORMATS: [Format; 2] = [Format::Svg, Format::Regions];

#[derive(Clone, Copy, Deserialize, serde::Serialize)]
pub(super) enum Format {
    #[serde(rename = "svg-v1")]
    Svg,
    #[serde(rename = "regions-v1")]
    Regions,
}

impl Format {
    fn content(self, mut page: Value) -> Result<PageContent, Error> {
        if !page.is_object() || (page.get("svg").is_some() && page.get("regions").is_some()) {
            return Err(Error::new("INVALID_PAGE", "请按指定格式提供一种页面内容"));
        }
        match self {
            Self::Svg => match page["svg"].take() {
                Value::String(source) => Ok(PageContent::Svg(source)),
                _ => Err(Error::new("INVALID_SVG", "请提供 svg 字符串")),
            },
            Self::Regions => {
                let Value::Array(items) = page["regions"].take() else {
                    return Err(Error::new("INVALID_REGION", "请提供 regions 数组"));
                };
                let regions = items
                    .into_iter()
                    .enumerate()
                    .map(|(i, item)| {
                        serde_json::from_value::<Region>(item).map_err(|_| {
                            Error::new("INVALID_REGION", "请检查区域类型、坐标、宽高和内容")
                                .at_region(i + 1)
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(PageContent::Regions(regions))
            }
        }
    }
}

struct Paper {
    model: Model,
    media: Media,
    format: Format,
}

fn field<'a, T: Deserialize<'a>>(p: &'a Value, key: &str) -> Result<T, Error> {
    T::deserialize(&p[key]).map_err(|_| Error::new("INVALID_REQUEST", format!("请检查 {key} 字段")))
}

impl Paper {
    fn resolve(p: &Value, format: Format) -> Result<Self, Error> {
        let model: Model = field(p, "model")
            .map_err(|_| Error::new("MODEL_MISMATCH", "请指定支持的打印机型号"))?;
        let id: Uuid = field(p, "media_id")?;
        let media = media_list()
            .map_err(|e| Error::new("CATALOG_ERROR", e))?
            .into_iter()
            .find(|m| m.id == id)
            .ok_or_else(|| Error::new("MEDIA_MISMATCH", "未登记的纸型，请重新查询纸型目录"))?;
        media
            .validate()
            .map_err(|e| Error::new("MEDIA_MISMATCH", e))?;
        if !model.offers(&media) || !model.supports(&media) {
            return Err(Error::new("MODEL_MISMATCH", "打印机型号与纸型不匹配"));
        }
        Ok(Self {
            model,
            media,
            format,
        })
    }

    fn render(&self, page: Value) -> Result<RenderedPage, Error> {
        render_page(self.model, &self.media, &self.format.content(page)?)
    }
}

fn prepare(c: &Connection, mut request: Value, format: Format) -> Result<print::Batch, Error> {
    let paper = Paper::resolve(&request, format)?;
    let device: Uuid = field(&request, "device")?;
    let machine = print::target(c, &device.to_string(), paper.model)?;
    if machine.media.as_ref() != Some(&paper.media.id.to_string()) {
        return Err(Error::new(
            "MEDIA_MISMATCH",
            format!("请为指定设备装入并登记 {}", paper.media.name),
        ));
    }
    let copies = if request.get("copies").is_some() {
        field(&request, "copies")?
    } else {
        1
    };
    let Value::Array(pages) = request["pages"].take() else {
        return Err(Error::new("INVALID_PAGE", "打印请求需要 pages 数组"));
    };
    let plan = PrintJob::new(PrintScope::Batch, pages.len(), copies).ok_or_else(|| {
        Error::new(
            "INVALID_BATCH",
            format!("每批含份数须为 1～{} 张", crate::core::MAX_BATCH),
        )
    })?;

    let mut sheets = Vec::with_capacity(pages.len());
    for (i, mut page) in pages.into_iter().enumerate() {
        let expected = page.get_mut("preview_id").map(Value::take);
        let Some(Value::String(expected)) = expected else {
            return Err(Error::new("PREVIEW_MISMATCH", "请提供该页的预览摘要").at_page(i + 1));
        };
        let rendered = paper.render(page).map_err(|e| e.at_page(i + 1))?;
        if expected != rendered.sheet.preview_id() {
            return Err(Error::new("PREVIEW_MISMATCH", "点阵已变化，请重新预览").at_page(i + 1));
        }
        sheets.push(rendered.sheet);
    }
    let draft = manual::Draft {
        model: paper.model,
        media: paper.media,
        area: Default::default(),
        title: match format {
            Format::Svg => "SVG 标签",
            Format::Regions => "区域标签",
        }
        .into(),
        copies: plan.copies,
    };
    Ok(print::Batch {
        draft,
        machine,
        sheets,
        transport: None,
    })
}

pub(super) fn dispatch(c: &mut Connection, method: &str, p: Value) -> Result<Value, Error> {
    let format = Format::deserialize(&p["format"])
        .map_err(|_| Error::new("UNSUPPORTED_FORMAT", "不支持的标签内容格式"))?;
    match method {
        "preview" => {
            let paper = Paper::resolve(&p, format)?;
            let rendered = paper.render(p).map_err(|e| e.at_page(1))?;
            let margins = safety::load(paper.model, paper.media.id)
                .map_err(|e| Error::new("CATALOG_ERROR", e))?;
            let dots = margins.dots(&paper.media);
            let size = paper.media.canvas_size();
            // Invalid regions and text overflow already return a page/region error.
            let items: Vec<_> = rendered
                .items
                .iter()
                .map(|item| {
                    json!({
                        "error": null,
                        "outside": item.outside,
                        "overflow": false,
                        "excess": item.ink.excess_at((0, 0), dots, size)
                    })
                })
                .collect();
            Ok(json!({
                "image": rendered.sheet.preview,
                "preview_id": rendered.sheet.preview_id(),
                "items": items,
                "warnings": rendered.warnings(&paper.media, margins)
            }))
        }
        "print" => print::submit_batch(
            c,
            field(&p, "job_id")?,
            p,
            print::StockPolicy::RequireMatch,
            |c, p| prepare(c, p, format),
        ),
        _ => Err(Error::new("INVALID_REQUEST", "不支持的操作")),
    }
}

#[cfg(test)]
mod tests;
