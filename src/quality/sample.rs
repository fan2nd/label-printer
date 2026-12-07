use crate::{
    core::Media,
    core::{Field, Kind},
    raster, symbol,
};
use std::fmt::Write;
use uuid::Uuid;
#[derive(PartialEq)]
struct Tile {
    w: usize,
    h: usize,
    svg: String,
}
#[derive(PartialEq)]
pub struct Layout {
    tiles: Vec<Vec<(usize, usize, Tile)>>,
    pub omitted: Vec<usize>,
}
impl Layout {
    pub fn count(&self) -> usize {
        self.tiles.len()
    }
    pub fn build(m: &Media) -> Result<Self, String> {
        m.validate()?;
        if !m.supports_p2() {
            return Err("请选择 P2 规格。".into());
        }
        let (feed, across) = m.canvas_size();
        let width = across.saturating_sub(8) as usize;
        let height = feed.saturating_sub(22) as usize;
        let mut layout = Self {
            tiles: vec![],
            omitted: vec![],
        };
        let mut heights: Vec<Vec<usize>> = vec![];
        for i in 0..12 {
            let tile = tile(i, m.dpi, raster::LABEL_FONT, height)?;
            if tile.w > width || tile.h > height {
                layout
                    .omitted
                    .push(*BAR_MM.get(i).ok_or("此规格放不下测试图案")? as usize);
                continue;
            }
            let mut slot = None;
            for (sheet, sky) in heights.iter().enumerate() {
                if let Some((x, y)) = sky
                    .windows(tile.w)
                    .enumerate()
                    .map(|(x, r)| (x, *r.iter().max().unwrap()))
                    .filter(|(_, y)| y + tile.h <= height)
                    .min_by_key(|(_, y)| *y)
                {
                    slot = Some((sheet, x, y));
                    break;
                }
            }
            let (sheet, x, y) = slot.unwrap_or_else(|| {
                heights.push(vec![0; width]);
                layout.tiles.push(vec![]);
                (layout.tiles.len() - 1, 0, 0)
            });
            heights[sheet][x..x + tile.w].fill(y + tile.h);
            layout.tiles[sheet].push((x + 4, y + 18, tile));
        }
        if layout.count() == 0 {
            return Err("此纸张放不下样张项目，请更换规格。".into());
        }
        Ok(layout)
    }
    pub fn render(&self, m: &Media, index: usize) -> Result<Vec<u8>, String> {
        let tiles = self.tiles.get(index).ok_or("无此样张页")?;
        let mut raw=format!("<path d='M5 12L10 3L15 12Z'/><text x='20' y='15' font-family='sans-serif' font-size='13'>P2 · {}/{}</text>",index+1,self.count());
        for (x, y, tile) in tiles {
            write!(raw, "<g transform='translate({x} {y})'>{}</g>", tile.svg).unwrap();
        }
        raster::sample_page(crate::stock::Model::P2, m, &raw)
    }
}
const BAR_MM: [u32; 5] = [1, 3, 6, 12, 20];
fn tile(i: usize, dpi: u32, font: &str, height: usize) -> Result<Tile, String> {
    if i < 5 {
        let mm = BAR_MM[i];
        let len = (f64::from(mm * dpi) / 25.4).round() as usize;
        // Keep a clean trailing zone beyond the common end of every bar.
        let h = BAR_MM
            .iter()
            .map(|mm| crate::stock::dots_at(*mm as u16, dpi) as usize + 9)
            .filter(|h| *h <= height)
            .max()
            .unwrap_or(0)
            .max(len + 9);
        let end = h - 8;
        return Ok(Tile{w:39,h,svg:format!("<rect width='24' height='{len}' y='{}'/><text transform='translate(34 {}) rotate(-90)' font-family='sans-serif' font-size='10'>{mm}</text>",end-len,end)});
    }
    if i < 9 {
        let size = if i < 7 { 12 } else { 18 };
        let text = "阻值 A08Ω";
        let raster = if i % 2 == 0 {
            crate::thermal_font::bold_sample(text, size, font)?
        } else {
            crate::thermal_font::shape(text, size, Some(font))?
        };
        let image = crate::picture::monochrome_image(raster.width, raster.height, &raster.ink)?;
        return Ok(Tile {
            w: (raster.width as usize + 2).max(94),
            h: (raster.height as usize + 2).max(size as usize + 5),
            svg: format!("<g transform='translate(1 1)'>{image}</g>"),
        });
    }
    if i == 11 {
        let mut svg = String::new();
        let mut pos = 3;
        for n in 1..=4 {
            write!(svg,"<rect x='3' y='{pos}' width='36' height='{n}'/><rect x='{}' y='3' width='{n}' height='24'/>",pos+40).unwrap();
            pos += n + 4;
        }
        return Ok(Tile { w: 74, h: 32, svg });
    }
    let kind = if i == 9 { Kind::Qr } else { Kind::Barcode };
    let code = symbol::encode(kind, if i == 9 { "P2" } else { "4030" })?;
    let margin = if i == 9 { 8 } else { 20 };
    let field = Field {
        detail_fields: Vec::new(),
        breaks: Default::default(),
        id: Uuid::nil(),
        kind,
        text: String::new(),
        x: margin,
        y: if i == 9 { 8 } else { 3 },
        w: 1,
        h: 24,
        module_size: Some(2),
        rotation: 0,
        font_size: None,
        font_family: None,
        picture: None,
        stroke_dots: 1,
        filled: false,
    };
    let field = code.layout(&field)?;
    let mut svg = String::new();
    code.draw(&mut svg, &field);
    Ok(Tile {
        w: field.w as usize + margin as usize * 2,
        h: field.h as usize + field.y as usize * 2,
        svg,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stock::Model;
    #[test]
    fn stock_keeps_real_bar_lengths_and_all_detail_samples() {
        for (_, m, _) in crate::core::builtin_media()
            .iter()
            .filter(|v| v.0 == Model::P2)
        {
            let plan = Layout::build(m).unwrap();
            assert_eq!(plan.count(), 1);
            assert_eq!(
                plan.omitted,
                if m.length_mm == 20 { vec![20] } else { vec![] }
            );
            for i in 0..plan.count() {
                let page = plan.render(m, i).unwrap();
                for (bar, mm) in BAR_MM
                    .into_iter()
                    .filter(|mm| !plan.omitted.contains(&(*mm as usize)))
                    .enumerate()
                {
                    let bit = (384 - m.canvas_size().1 as usize) / 2 + 4 + bar * 39 + 12;
                    let longest = page
                        .chunks_exact(48)
                        .take(plan.tiles[i][bar].2.h + 18)
                        .map(|row| row[bit / 8] & (128 >> (bit % 8)) != 0)
                        .scan(0, |len, black| {
                            *len = if black { *len + 1 } else { 0 };
                            Some(*len)
                        })
                        .max()
                        .unwrap();
                    assert_eq!(longest, crate::stock::dots_at(mm as u16, m.dpi));
                }
                assert_eq!(page.len(), 48 * m.canvas_size().0 as usize);
            }
            assert!(plan.render(m, plan.count()).is_err());
        }
    }
}
