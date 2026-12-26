//! The optional print window is expressed in millimetres in the stock's reading view.
use crate::{core::Media, stock::Model};
use serde::{Deserialize, Serialize};
use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PrintArea {
    #[default]
    Full,
    Edge {
        edge: Edge,
        mm: f64,
    },
    Rect {
        x_mm: f64,
        y_mm: f64,
        width_mm: f64,
        height_mm: f64,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DotRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl PrintArea {
    pub fn is_full(&self) -> bool {
        matches!(self, Self::Full)
    }
    pub fn validate(self) -> Result<(), String> {
        let positive = |v: f64| v.is_finite() && v > 0.;
        match self {
            Self::Full => Ok(()),
            Self::Edge { mm, .. } if positive(mm) => Ok(()),
            Self::Rect {
                x_mm,
                y_mm,
                width_mm,
                height_mm,
            } if x_mm.is_finite()
                && y_mm.is_finite()
                && positive(width_mm)
                && positive(height_mm) =>
            {
                Ok(())
            }
            _ => Err("范围的位置须为有效毫米数，宽度和高度须大于零。".into()),
        }
    }
    pub fn reading_rect(self, m: &Media, model: Model) -> Result<DotRect, String> {
        self.validate()?;
        let (a, b) = m.canvas_size();
        let (w, h) = if model.reading_turns((a, b)) % 2 == 1 {
            (b, a)
        } else {
            (a, b)
        };
        let at = |mm: f64, max: u32| {
            (mm * f64::from(m.dpi) / 25.4)
                .round()
                .clamp(0., f64::from(max)) as u32
        };
        let area = match self {
            Self::Full => DotRect { x: 0, y: 0, w, h },
            Self::Edge {
                edge: Edge::Left,
                mm,
            } => DotRect {
                x: 0,
                y: 0,
                w: at(mm, w),
                h,
            },
            Self::Edge {
                edge: Edge::Right,
                mm,
            } => {
                let n = at(mm, w);
                DotRect {
                    x: w - n,
                    y: 0,
                    w: n,
                    h,
                }
            }
            Self::Edge {
                edge: Edge::Top,
                mm,
            } => DotRect {
                x: 0,
                y: 0,
                w,
                h: at(mm, h),
            },
            Self::Edge {
                edge: Edge::Bottom,
                mm,
            } => {
                let n = at(mm, h);
                DotRect {
                    x: 0,
                    y: h - n,
                    w,
                    h: n,
                }
            }
            Self::Rect {
                x_mm,
                y_mm,
                width_mm,
                height_mm,
            } => {
                let x = at(x_mm, w);
                let y = at(y_mm, h);
                DotRect {
                    x,
                    y,
                    w: at(x_mm + width_mm, w) - x,
                    h: at(y_mm + height_mm, h) - y,
                }
            }
        };
        Ok(area)
    }
    pub fn paper_rect(self, m: &Media, model: Model) -> Result<DotRect, String> {
        let DotRect { x, y, w, h } = self.reading_rect(m, model)?;
        let (along, across) = m.canvas_size();
        Ok(match model.reading_turns((along, across)) {
            1 => DotRect {
                x: y,
                y: across - x - w,
                w: h,
                h: w,
            },
            2 => DotRect {
                x: along - x - w,
                y: across - y - h,
                w,
                h,
            },
            3 => DotRect {
                x: along - y - h,
                y: x,
                w: h,
                h: w,
            },
            _ => DotRect { x, y, w, h },
        })
    }
    /// Clear ink outside the window without changing head alignment or page feed length.
    pub fn mask(self, bytes: &mut [u8], m: &Media, model: Model) -> Result<(), String> {
        let head = model.head_dots().ok_or("机型未提供打印头宽度")?;
        self.mask_on_head(bytes, m, model, head)
    }
    pub fn mask_on_head(
        self,
        bytes: &mut [u8],
        m: &Media,
        model: Model,
        head: u32,
    ) -> Result<(), String> {
        let (along, across) = m.canvas_size();
        let stride = head.div_ceil(8) as usize;
        if across > head || stride == 0 || bytes.len() != stride * along as usize {
            return Err("打印点阵与纸型不匹配。".into());
        }
        if self.is_full() {
            return Ok(());
        }
        let r = self.paper_rect(m, model)?;
        let pad = (head - across) / 2;
        let mut visible = vec![0u8; stride];
        for y in r.y..r.y + r.h {
            let dot = pad + across - 1 - y;
            visible[(dot / 8) as usize] |= 0x80 >> (dot % 8);
        }
        for (x, row) in bytes.chunks_exact_mut(stride).enumerate() {
            if (r.x..r.x + r.w).contains(&(x as u32)) {
                for (v, mask) in row.iter_mut().zip(&visible) {
                    *v &= mask;
                }
            } else {
                row.fill(0)
            }
        }
        Ok(())
    }
}
impl FromStr for PrintArea {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let invalid = || {
            "打印范围格式为 full、left=18、right=18、top=8、bottom=8 或 x,y,width,height（毫米）。"
                .to_string()
        };
        let number = |v: &str| v.trim().parse::<f64>().map_err(|_| invalid());
        let area = if s == "full" {
            Self::Full
        } else if let Some((k, v)) = s.split_once('=') {
            let edge = match k {
                "left" => Edge::Left,
                "right" => Edge::Right,
                "top" => Edge::Top,
                "bottom" => Edge::Bottom,
                _ => return Err(invalid()),
            };
            Self::Edge {
                edge,
                mm: number(v)?,
            }
        } else {
            let coords: Vec<_> = s.split(',').map(number).collect::<Result<_, _>>()?;
            let [x_mm, y_mm, width_mm, height_mm] = coords.as_slice() else {
                return Err(invalid());
            };
            Self::Rect {
                x_mm: *x_mm,
                y_mm: *y_mm,
                width_mm: *width_mm,
                height_mm: *height_mm,
            }
        };
        area.validate()?;
        Ok(area)
    }
}

#[cfg(all(test, feature = "desktop"))]
pub(crate) fn fitted_p0_template(area: PrintArea) -> crate::core::Template {
    let media = Media::for_model(Model::P0);
    let rect = area.paper_rect(&media, Model::P0).unwrap();
    let field = serde_json::from_value(serde_json::json!({
        "kind": "Text", "text": "{名称}", "auto_size": true,
        "x": rect.x, "y": rect.y, "w": rect.w, "h": rect.h
    }))
    .unwrap();
    crate::core::Template {
        media,
        area,
        elements: vec![field],
        ..Default::default()
    }
}

#[cfg(all(test, feature = "desktop"))]
mod tests {
    use super::*;
    #[test]
    fn physical_page_and_preview_keep_the_same_window_in_both_reading_directions() {
        for model in [Model::P0, Model::P2] {
            let media = Media::for_model(model);
            let (w, h) = media.canvas_size();
            let svg=format!("<svg xmlns='http://www.w3.org/2000/svg' width='{w}' height='{h}'><rect width='{w}' height='{h}'/></svg>");
            let area = PrintArea::Rect {
                x_mm: 2.,
                y_mm: 1.5,
                width_mm: 8.5,
                height_mm: 4.,
            };
            let bytes = model.rasterize_in_area(&svg, &media, area).unwrap();
            let head = model.head_dots().unwrap();
            let window = area.reading_rect(&media, model).unwrap();
            let full = model.rasterize(&svg, &media).unwrap();
            assert_eq!(bytes.len(), full.len());
            for feed in 0..w {
                for track in 0..h {
                    let (x, y) = match model {
                        Model::P2 => (h - 1 - track, feed),
                        _ => (feed, track),
                    };
                    let dot = (head - h) / 2 + h - 1 - track;
                    let idx = (feed * head.div_ceil(8) + dot / 8) as usize;
                    let bit = 0x80 >> (dot % 8);
                    let selected = (window.x..window.x + window.w).contains(&x)
                        && (window.y..window.y + window.h).contains(&y);
                    assert_eq!(bytes[idx] & bit, if selected { full[idx] & bit } else { 0 });
                }
            }
            assert_eq!(
                model.preview_in_area(&svg, &media, area).unwrap(),
                crate::raster::preview_png(&bytes, &media, head).unwrap()
            );
            assert_eq!(
                model
                    .rasterize_in_area(&svg, &media, PrintArea::Full)
                    .unwrap(),
                full
            );
        }
    }
    #[test]
    fn task_window_overrides_fitted_text_box_and_survives_export() {
        let t = fitted_p0_template("left=18".parse().unwrap());
        let media = t.media.clone();
        assert_eq!(
            t.area.paper_rect(&media, Model::P0).unwrap(),
            DotRect {
                x: 0,
                y: 0,
                w: 144,
                h: 96
            }
        );
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("parts.json");
        crate::storage::export_template(&file, &t).unwrap();
        let imported = crate::storage::import_template(&file).unwrap();
        assert_eq!(imported, t);
        let mut t = imported;
        let mut moved = t.elements[0].clone();
        moved.id = uuid::Uuid::new_v4();
        moved.x += 3;
        t.elements.push(moved.clone());
        t.set_print_area("right=12".parse().unwrap(), Model::P0)
            .unwrap();
        assert_eq!((t.elements[0].x, t.elements[0].w), (144, 96));
        assert_eq!(t.elements[1], moved);
        t.set_print_area(PrintArea::Full, Model::P0).unwrap();
        assert_eq!(t.elements[0].w, 240);
    }
}
