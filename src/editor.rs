use crate::core::{Field, Kind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    Move,
    Resize,
}

/// Map a new upright element from the displayed sheet back into print coordinates.
pub fn insert_in_view(
    item: &mut Field,
    sheet: (u32, u32),
    turns: u8,
    offset: u32,
    shift: u32,
    insets: [u32; 4],
) {
    let size = crate::core::editor_art(item, &Default::default(), "0001", 0)
        .map(|(bounds, _)| bounds.footprint())
        .unwrap_or((item.w, item.h));
    let (w, h) = sheet;
    let (sw, sh) = if turns % 2 == 0 { sheet } else { (h, w) };
    let [left, right, top, bottom] = insets;
    let start = |total: u32, extent: u32, near: u32, far: u32| {
        let last = total.saturating_sub(extent);
        i64::from(
            offset
                .max(near)
                .min(last.saturating_sub(far).max(near.min(last))),
        )
    };
    let x = start(sw, size.0, left, right);
    let y = start(sh, size.1, top, bottom);
    place_in_view(item, sheet, turns, (x, y), size, shift);
}

pub fn place_in_view(
    item: &mut Field,
    (w, h): (u32, u32),
    turns: u8,
    (x, y): (i64, i64),
    size: (u32, u32),
    shift: u32,
) {
    let right = x + i64::from(size.0);
    let bottom = y + i64::from(size.1);
    let (px, py) = match turns {
        1 => (y, i64::from(h) - right),
        2 => (i64::from(w) - right, i64::from(h) - bottom),
        3 => (i64::from(w) - bottom, x),
        _ => (x, y),
    };
    item.x = px + i64::from(shift);
    item.y = py;
    item.rotation = u16::from((4 - turns) % 4) * 90;
}

/// Layer order in a template is back to front, matching the print renderer.
pub fn move_layer(elements: &mut [Field], from: usize, to: usize, selected: usize) -> usize {
    let id = elements[selected].id;
    if from < to {
        elements[from..=to].rotate_left(1);
    } else {
        elements[to..=from].rotate_right(1);
    }
    elements.iter().position(|item| item.id == id).unwrap()
}

/// Align the resolved footprint to the displayed sheet, including its feed offset.
pub fn align(
    field: &mut Field,
    sheet: (u32, u32),
    turns: u8,
    feed_shift: u32,
    horizontal: bool,
    edge: i64,
) {
    let stock_x = horizontal != (turns % 2 == 1);
    let reversed = if horizontal {
        matches!(turns, 1 | 2)
    } else {
        matches!(turns, 2 | 3)
    };
    let edge = if reversed { 2 - edge } else { edge };
    let (w, h) = field.footprint();
    if stock_x {
        field.x = i64::from(feed_shift) + (i64::from(sheet.0) - i64::from(w)) * edge / 2;
    } else {
        field.y = (i64::from(sheet.1) - i64::from(h)) * edge / 2;
    }
}

/// Operates on this record's resolved geometry (including its symbol module size).
pub fn transform(field: &Field, mode: Gesture, dx: i32, dy: i32) -> Field {
    let width = crate::core::MAX_MEDIA_LENGTH_DOTS;
    let height = crate::core::MAX_MEDIA_WIDTH_DOTS;
    let (dx, dy) = if mode == Gesture::Resize && field.swaps_axes() {
        (dy, dx)
    } else {
        (dx, dy)
    };
    let mut next = field.clone();
    let adjust = |v: u32, d: i32, min: u32, max: u32| {
        (i64::from(v) + i64::from(d)).clamp(i64::from(min), i64::from(max.max(min))) as u32
    };
    match mode {
        Gesture::Move => {
            next.x = field.x.saturating_add(i64::from(dx));
            next.y = field.y.saturating_add(i64::from(dy));
        }
        Gesture::Resize if field.kind == Kind::Image || field.kind.is_shape() => {
            let min = if field.diagonal.is_some() {
                field.stroke_dots
            } else {
                1
            };
            next.w = adjust(field.w, dx, min, width);
            if field.kind != Kind::Line || field.diagonal.is_some() {
                next.h = adjust(field.h, dy, min, height);
            }
        }
        Gesture::Resize if field.kind != Kind::Text => {
            if let Some(unit) = field.module_size.filter(|unit| *unit > 0) {
                let columns = (field.w / unit).max(1);
                let square = field.kind == Kind::Qr;
                let delta = if square && dy.unsigned_abs() > dx.unsigned_abs() {
                    dy
                } else {
                    dx
                };
                if delta != 0 {
                    let mut limit = width;
                    if square {
                        limit = limit.min(height);
                    }
                    let dots = adjust(field.w, delta, 1, limit);
                    let scaled =
                        ((u64::from(dots) + u64::from(columns / 2)) / u64::from(columns)) as u32;
                    let scaled = scaled.clamp(1, (limit / columns).max(1));
                    next.module_size = Some(scaled);
                    next.w = scaled * columns;
                    if square {
                        next.h = next.w;
                    }
                }
            }
            if field.kind == Kind::Barcode && dy != 0 {
                next.h = adjust(field.h, dy, 1, height);
            }
        }
        Gesture::Resize => {}
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    fn field(kind: Kind) -> Field {
        Field {
            detail_fields: Vec::new(),
            diagonal: None,
            auto_size: false,
            auto_wrap: None,
            center_anchor: false,
            breaks: Default::default(),
            rotation: 0,
            stroke_dots: 1,
            filled: false,
            id: uuid::Uuid::new_v4(),
            picture: None,
            kind,
            text: "x".into(),
            x: 16,
            y: 8,
            w: 84,
            h: 84,
            module_size: Some(4),
            font_family: None,
            font_size: None,
        }
    }

    #[test]
    fn upright_insert_preserves_the_displayed_anchor_at_all_four_turns() {
        for turns in 0..4 {
            let mut item = field(Kind::Rectangle);
            item.w = 24;
            item.h = 10;
            insert_in_view(&mut item, (96, 240), turns, 8, 4, [0; 4]);
            let x = item.x - 4;
            let y = item.y;
            let (w, h) = item.footprint();
            let display = match turns {
                0 => (x, y),
                1 => (240 - y - i64::from(h), x),
                2 => (96 - x - i64::from(w), 240 - y - i64::from(h)),
                _ => (y, 96 - x - i64::from(w)),
            };
            assert_eq!(display, (8, 8));
            assert_eq!((item.rotation + u16::from(turns) * 90) % 360, 0);
        }
    }

    #[test]
    fn inserted_text_image_and_barcode_keep_upright_ink_after_template_roundtrip() {
        use crate::core::{editor_art, Row, Template};
        use base64::Engine;
        for kind in [Kind::Image, Kind::Text, Kind::Barcode] {
            let mut original = field(kind);
            original.w = 16;
            original.h = 8;
            original.text = "AB".into();
            original.module_size = Some(1);
            if kind == Kind::Image {
                original.picture=Some(serde_json::from_value(serde_json::json!({"width":2,"height":2,"gray":base64::engine::general_purpose::STANDARD.encode([0u8,255,0,0]),"threshold":128,"dither":false,"invert":false})).unwrap());
            }
            let row = Row::new();
            let (art, svg) = editor_art(&original, &row, "", 0).unwrap();
            let expected = crate::raster::ink_mask(&svg).unwrap();
            for t in 0..4 {
                let mut template = Template::default();
                let mut item = original.clone();
                insert_in_view(&mut item, template.media.canvas_size(), t, 4, 0, [0; 4]);
                template.elements.push(item);
                let restored: Template =
                    serde_json::from_slice(&serde_json::to_vec(&template).unwrap()).unwrap();
                let (f, svg) = editor_art(&restored.elements[0], &row, "", 0).unwrap();
                let pixels = crate::raster::ink_mask(&svg).unwrap();
                let (w, h) = f.footprint();
                for y in 0..h {
                    for x in 0..w {
                        let (sx, sy) = match t {
                            1 => (h - 1 - y, x),
                            2 => (w - 1 - x, h - 1 - y),
                            3 => (y, w - 1 - x),
                            _ => (x, y),
                        };
                        assert_eq!(
                            pixels[(y * w + x) as usize],
                            expected[(sy * art.w + sx) as usize],
                            "{kind:?} view {t}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn diagonal_drag_changes_line_length_and_preserves_explicit_thickness() {
        for rotation in [0, 90, 180, 270] {
            let mut line = field(Kind::Line);
            line.rotation = rotation;
            line.w = 80;
            line.h = 3;
            let resized = transform(&line, Gesture::Resize, 41, 19);
            assert_eq!(
                (resized.w, resized.h),
                (if line.swaps_axes() { 99 } else { 121 }, 3)
            );
            let moved = transform(&line, Gesture::Move, 41, 19);
            assert_eq!((moved.w, moved.h), (80, 3));
        }
    }

    #[test]
    fn moving_layers_keeps_selection_and_saved_paint_order() {
        use crate::core::{self, Row, Template};

        let mut template = Template::default();
        for x in [11, 22, 33] {
            let mut item = field(Kind::Rectangle);
            item.x = x;
            template.elements.push(item);
        }
        let ids: Vec<_> = template.elements.iter().map(|item| item.id).collect();
        let selected = move_layer(&mut template.elements, 0, 2, 1);
        assert_eq!(template.elements[selected].id, ids[1]);
        let selected = move_layer(&mut template.elements, selected, 1, selected);
        assert_eq!(template.elements[selected].id, ids[1]);

        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("layers.json");
        crate::storage::export_template(&file, &template).unwrap();
        let saved = crate::storage::import_template(&file).unwrap();
        assert_eq!(
            saved.elements.iter().map(|f| f.id).collect::<Vec<_>>(),
            [ids[2], ids[1], ids[0]]
        );
        let row = Row::new();
        let svg = core::render_svg(&saved, &row, "1").unwrap();
        let positions = [33, 22, 11].map(|x| svg.find(&format!("translate({x} 8)")).unwrap());
        assert!(positions[0] < positions[1] && positions[1] < positions[2]);
        let items: Vec<_> = saved
            .elements
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let (bounds, art) = core::editor_art(f, &row, "1", i).unwrap();
                (bounds, Some(art))
            })
            .collect();
        assert_eq!(core::draft_svg(&saved.media, &items), svg);
    }

    #[test]
    fn alignment_follows_view_and_rotated_footprint() {
        let mut f = field(Kind::Image);
        (f.w, f.h, f.rotation) = (10, 20, 90);
        for (turns, expected) in [(0, (181, 0)), (1, (1, 0)), (2, (1, 86)), (3, (181, 86))] {
            align(&mut f, (200, 96), turns, 1, true, 2);
            align(&mut f, (200, 96), turns, 1, false, 0);
            assert_eq!((f.x, f.y), expected);
        }
    }

    #[test]
    fn move_past_edges_preserves_dimensions() {
        let f = transform(&field(Kind::Text), Gesture::Move, 1000, -50);
        assert_eq!((f.x, f.y, f.w, f.h), (1016, -42, 84, 84));
    }

    #[test]
    fn corner_resize_snaps_codes_to_whole_modules() {
        let qr = transform(&field(Kind::Qr), Gesture::Resize, 20, 38);
        assert_eq!(
            (qr.x, qr.y, qr.w, qr.h, qr.module_size),
            (16, 8, 126, 126, Some(6))
        );
        let bars = transform(&field(Kind::Barcode), Gesture::Resize, -20, -10);
        assert_eq!((bars.w, bars.h, bars.module_size), (63, 74, Some(3)));
        let text = field(Kind::Text);
        assert_eq!(transform(&text, Gesture::Resize, 40, 40), text);
    }
}
