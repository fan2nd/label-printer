use super::*;

pub(super) struct Page {
    pub pixels: Vec<u8>,
    pub preview: String,
}

pub(super) fn render(r: &Request, media: &Media, model: Model) -> Result<Page> {
    media.validate()?;
    if !model.supports(media) {
        return Err("机型不支持该规格".into());
    }
    let area = r.print_area();
    let pixels = if let Some(data) = &r.raster {
        let mut pixels = data.clone();
        area.mask(&mut pixels, media, model)?;
        pixels
    } else {
        let mut template = r.template.clone().ok_or(MISSING_ARTWORK)?;
        if template.media != *media {
            return Err("请选择与模板一致的标签规格。".into());
        }
        template.set_print_area(area, model)?;
        for f in &mut template.elements {
            f.breaks.extend(r.breaks.clone());
        }
        let svg = crate::core::render_svg(&template, &r.fields, &r.sequence)?;
        model.rasterize_in_area(&svg, media, area)?
    };
    Ok(Page {
        preview: crate::raster::preview_png(
            &pixels,
            media,
            model.head_dots().ok_or("未知打印头宽度")?,
        )?,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn user_template_matches_editor_pixels_and_masks_outside_ink() {
        let mut t = crate::area::fitted_p0_template("left=18".parse().unwrap());
        let mut outside = t.elements[0].clone();
        outside.id = Uuid::new_v4();
        outside.x = 160;
        outside.w = 64;
        outside.text = "X".into();
        t.elements.push(outside);
        let r: Request = serde_json::from_value(
            serde_json::json!({"job_id":Uuid::new_v4(),"template":t,"fields":{"名称":"A27"}}),
        )
        .unwrap();
        let page = render(&r, &t.media, Model::P0).unwrap();
        let svg = crate::core::render_svg(&t, &r.fields, &r.sequence).unwrap();
        assert_eq!(
            page.pixels,
            Model::P0.rasterize_in_area(&svg, &t.media, t.area).unwrap()
        );
        let stride = Model::P0.head_dots().unwrap().div_ceil(8) as usize;
        let end = 144 * stride;
        let full = Model::P0.rasterize(&svg, &t.media).unwrap();
        assert!(full[end..].iter().any(|b| *b != 0));
        assert!(page.pixels[..end].iter().any(|b| *b != 0));
        assert!(page.pixels[end..].iter().all(|b| *b == 0));
    }
}
