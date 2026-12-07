//! Advisory guides in physical paper coordinates. No print path consumes these settings.
use crate::{
    core::{Field, Media},
    raster,
    stock::Model,
    storage,
};

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Margins(pub [f64; 4]); // left, right, top, bottom in the unrotated paper view
impl Default for Margins {
    fn default() -> Self {
        Self([1.; 4])
    }
}

pub fn rotate<T: Copy>([l, r, t, b]: [T; 4], turns: u8) -> [T; 4] {
    match turns % 4 {
        1 => [b, t, l, r],
        2 => [r, l, b, t],
        3 => [t, b, r, l],
        _ => [l, r, t, b],
    }
}
impl Margins {
    pub fn dots(self, m: &Media) -> [i64; 4] {
        let per_mm = f64::from(m.dpi) / 25.4;
        let [l, r, t, b] = self.0.map(|mm| (mm * per_mm).round() as i64);
        // Wide paper can extend past the centred print head on both sides.
        let spare = crate::stock::dots_at(m.width_mm, m.dpi).saturating_sub(m.printable_width_dots);
        [
            l,
            r,
            (t - i64::from(spare / 2)).max(0),
            (b - i64::from(spare - spare / 2)).max(0),
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ink {
    left: i64,
    right: i64,
    top: i64,
    bottom: i64,
}
impl Ink {
    pub fn measure(field: &Field, svg: &str) -> Option<Self> {
        if svg.is_empty() {
            return None;
        }
        let (w, h) = field.footprint();
        let mask = raster::ink_mask(svg).ok()?;
        if w == 0 || mask.len() != w as usize * h as usize {
            return None;
        }
        let mut bounds = Self {
            left: w.into(),
            right: 0,
            top: h.into(),
            bottom: 0,
        };
        for (i, _) in mask.iter().enumerate().filter(|(_, black)| **black) {
            let x = (i % w as usize) as i64;
            let y = (i / w as usize) as i64;
            bounds.left = bounds.left.min(x);
            bounds.right = bounds.right.max(x + 1);
            bounds.top = bounds.top.min(y);
            bounds.bottom = bounds.bottom.max(y + 1);
        }
        (bounds.right > 0).then_some(bounds)
    }
    pub fn excess(self, f: &Field, [l, r, t, b]: [i64; 4], (w, h): (u32, u32)) -> [i64; 4] {
        [
            l.saturating_sub(f.x.saturating_add(self.left)),
            f.x.saturating_add(self.right)
                .saturating_sub(i64::from(w) - r),
            t.saturating_sub(f.y.saturating_add(self.top)),
            f.y.saturating_add(self.bottom)
                .saturating_sub(i64::from(h) - b),
        ]
        .map(|x| x.max(0))
    }
}
pub fn file(model: Model, id: uuid::Uuid) -> String {
    format!("safe-margins/{}/{id}.json", model.name())
}
pub fn load(model: Model, id: uuid::Uuid) -> Result<Margins, String> {
    storage::load(&file(model, id))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        area::PrintArea,
        core::{Row, Template},
    };
    #[test]
    fn warning_follows_real_ink_and_never_changes_page_pixels() {
        for model in [Model::P0, Model::P2] {
            let media = Media::for_model(model);
            let mut field = Template::example().elements.remove(0);
            field.w = 12;
            field.h = 12;
            field.x = 0;
            field.y = 0;
            let svg="<svg xmlns='http://www.w3.org/2000/svg' width='12' height='12'><rect x='8' y='8' width='3' height='3'/></svg>";
            let ink = Ink::measure(&field, svg).unwrap();
            let test =
                |field: &Field, m: Margins| ink.excess(field, m.dots(&media), media.canvas_size());
            assert_eq!(test(&field, Margins::default()), [0; 4]);
            field.x -= 1;
            assert_eq!(test(&field, Margins::default()), [1, 0, 0, 0]);
            assert_eq!(rotate(test(&field, Margins::default()), 1), [0, 0, 1, 0]);
            // Place printable text at the paper edge, within the page but inside its advisory margin.
            field.text = "A".into();
            field.x = 0;
            field.font_size = Some(12);
            let doc = Template {
                media: media.clone(),
                elements: vec![field],
                ..Template::default()
            };
            let svg = crate::core::render_svg(&doc, &Row::new(), "1").unwrap();
            let page = model
                .rasterize_in_area(&svg, &media, PrintArea::Full)
                .unwrap();
            let (f, art) = crate::core::editor_art(&doc.elements[0], &Row::new(), "1", 0).unwrap();
            let bounds = Ink::measure(&f, &art).unwrap();
            assert_eq!(bounds.excess(&f, [0; 4], media.canvas_size()), [0; 4]);
            assert!(bounds
                .excess(&f, Margins::default().dots(&media), media.canvas_size())
                .iter()
                .any(|v| *v > 0));
            assert!(page.iter().any(|b| *b != 0));
            assert_eq!(
                model
                    .preview_in_area(&svg, &media, PrintArea::Full)
                    .unwrap(),
                raster::preview_png(&page, &media, model.head_dots().unwrap()).unwrap()
            );
        }
    }
}
