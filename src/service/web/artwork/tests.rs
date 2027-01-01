use super::dispatch;
use crate::{
    core::{builtin_media, Media},
    raster,
    service::{db, set_stock},
    stock::Model,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

fn queue() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    db::init(&c).unwrap();
    c
}

fn register(c: &mut Connection, model: Model) -> String {
    db::register(c, "ble:mock", false, model, "test", Some("mock")).unwrap()
}

fn assert_empty(c: &Connection) {
    let rows: usize = c
        .query_row(
            "select (select count(*) from jobs) + (select count(*) from pages)
             + (select count(*) from web_submissions)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rows, 0);
}

#[test]
fn svg_preview_without_a_device_matches_every_queued_copy_on_all_stocks() {
    for (model, media, _) in builtin_media() {
        let mut c = queue();
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {} {}'><rect x='2' y='1' width='5' height='3'/></svg>",
            media.length_mm, media.width_mm
        );
        let p = json!({"format":"svg-v1","model":model,"media_id":media.id,"svg":svg});
        let view = dispatch(&mut c, "preview", p).unwrap();
        assert!(view["warnings"].is_array());
        assert_eq!(
            view["items"],
            json!([{
                "outside":false, "overflow":false, "error":null, "excess":[0,0,0,0]
            }])
        );
        assert_empty(&c);

        let device = register(&mut c, *model);
        set_stock(&c, &device, media.id, "").unwrap();
        c.execute("update endpoints set online=0", []).unwrap();
        let request = json!({
            "format":"svg-v1", "device":device, "model":model, "media_id":media.id,
            "job_id":Uuid::new_v4(), "copies":3,
            "pages":[{"svg":svg,"preview_id":view["preview_id"]}]
        });
        let job = dispatch(&mut c, "print", request).unwrap();
        let mut stmt = c
            .prepare("select pixels,preview from pages where job=? order by n")
            .unwrap();
        let mut rows = stmt.query([job["id"].as_str().unwrap()]).unwrap();
        for _ in 0..3 {
            let row = rows.next().unwrap().unwrap();
            let pixels: Vec<u8> = row.get(0).unwrap();
            assert!(pixels.iter().any(|&b| b != 0));
            assert_eq!(view["preview_id"], format!("{:x}", Sha256::digest(&pixels)));
            assert_eq!(view["image"], row.get::<_, String>(1).unwrap());
            assert_eq!(
                view["image"],
                raster::preview_png(&pixels, media, model.head_dots().unwrap()).unwrap()
            );
        }
        assert!(rows.next().unwrap().is_none());
    }
}

fn batch(c: &mut Connection, device: &str, labels: &[&str]) -> (Value, Vec<Value>) {
    let media = Media::for_model(Model::P0).id;
    let mut pages = vec![];
    let mut previews = vec![];
    for text in labels {
        let regions = json!([
            {"type":"svg","x":1,"y":1,"w":4,"h":4,
             "svg":"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 40 40'><circle cx='20' cy='20' r='10'/></svg>"},
            {"type":"text","x":6,"y":1,"w":15,"h":10,"text":text}
        ]);
        let p = json!({"format":"regions-v1","model":"P0","media_id":media,"regions":regions});
        let view = dispatch(c, "preview", p).unwrap();
        pages.push(json!({"regions":regions,"preview_id":view["preview_id"]}));
        previews.push(view["image"].clone());
    }
    (
        json!({
            "format":"regions-v1", "device":device, "model":"P0", "media_id":media,
            "job_id":Uuid::new_v4(), "copies":2, "pages":pages
        }),
        previews,
    )
}

#[test]
fn region_reports_follow_input_order_and_independent_ink_before_compositing() {
    let mut c = queue();
    let media = Media::for_model(Model::P0);
    let request = json!({
        "format":"regions-v1","model":"P0","media_id":media.id,
        "regions":[
            {"type":"svg","x":0,"y":3,"w":3,"h":2,
             "svg":"<svg viewBox='0 0 30 20'><rect width='30' height='20'/></svg>"},
            {"type":"text","x":0,"y":3,"w":3,"h":2,"text":""},
            {"type":"svg","x":0,"y":3,"w":3,"h":2,
             "svg":"<svg viewBox='0 0 3 2'><rect width='3' height='2' fill='white'/></svg>"},
            {"type":"text","x":4,"y":1,"w":20,"h":10,"text":"3528"}
        ]
    });
    let view = dispatch(&mut c, "preview", request).unwrap();
    let item = |excess| json!({"error":null,"outside":false,"overflow":false,"excess":excess});
    let clean = item([0; 4]);
    assert_eq!(
        view["items"],
        json!([item([8, 0, 0, 0]), clean, clean, clean])
    );
    assert_eq!(view["warnings"], json!([]));
    assert_empty(&c);
}

#[test]
fn edge_ink_inside_the_die_gives_a_warning_without_overflow() {
    let mut c = queue();
    let media = Media::for_model(Model::P0);
    let p = json!({"format":"svg-v1","model":"P0","media_id":media.id,
        "svg":"<svg><rect y='4' width='2' height='2'/></svg>"});
    let view = dispatch(&mut c, "preview", p).unwrap();
    assert_eq!(view["items"][0]["outside"], false);
    assert_eq!(view["items"][0]["excess"], json!([8, 0, 0, 0]));
    assert_eq!(view["warnings"].as_array().unwrap().len(), 1);
}

#[test]
fn every_page_is_checked_before_queueing_and_retries_reuse_frozen_pages() {
    let mut c = queue();
    let device = register(&mut c, Model::P0);
    set_stock(&c, &device, Media::for_model(Model::P0).id, "").unwrap();
    let (request, previews) = batch(&mut c, &device, &["SS8050", "SS8550", "2N7002"]);
    let mut changed = request.clone();
    changed["pages"][1]["regions"][1]["text"] = json!("OTHER");
    let err = dispatch(&mut c, "print", changed).unwrap_err();
    assert_eq!(err.code, "PREVIEW_MISMATCH");
    assert_eq!(err.page, Some(2));
    assert_empty(&c);

    let mut invalid = request.clone();
    invalid["pages"][1]["regions"][1]["w"] = json!(80);
    let err = dispatch(&mut c, "print", invalid).unwrap_err();
    assert_eq!(err.code, "REGION_OUT_OF_BOUNDS");
    assert_eq!((err.page, err.region), (Some(2), Some(2)));
    assert_empty(&c);

    let mut missing = request.clone();
    missing["pages"][2]
        .as_object_mut()
        .unwrap()
        .remove("preview_id");
    assert!(dispatch(&mut c, "print", missing).is_err());
    assert_empty(&c);

    let job = dispatch(&mut c, "print", request.clone()).unwrap();
    assert_eq!(job["id"], request["job_id"]);
    // A lost HTTP reply may be retried after the operator has changed rolls.
    c.execute("update machines set media=null", []).unwrap();
    assert_eq!(dispatch(&mut c, "print", request.clone()).unwrap(), job);
    let mut conflict = request;
    conflict["copies"] = json!(1);
    assert_eq!(
        dispatch(&mut c, "print", conflict).unwrap_err().code,
        "JOB_CONFLICT"
    );

    let jobs = db::jobs(&c).unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].total, 6);
    assert_eq!(jobs[0].machine.as_deref(), Some(device.as_str()));
    let stored: Vec<String> = c
        .prepare("select preview from pages order by n")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(stored.len(), 6);
    for (n, image) in stored.into_iter().enumerate() {
        assert_eq!(previews[n / 2], image);
    }
}

#[test]
fn template_stock_confirmation_cannot_change_the_registered_roll() {
    let mut c = queue();
    let device = register(&mut c, Model::P0);
    let (mut request, _) = batch(&mut c, &device, &["SS8050"]);
    let other = builtin_media()
        .iter()
        .find(|(model, media, _)| *model == Model::P0 && media.id != Media::for_model(Model::P0).id)
        .unwrap()
        .1
        .id;
    for stock in [None, Some(other)] {
        if let Some(id) = stock {
            set_stock(&c, &device, id, "银").unwrap();
        }
        let before = db::machines(&c).unwrap();
        assert_eq!(
            dispatch(&mut c, "print", request.clone()).unwrap_err().code,
            "MEDIA_MISMATCH"
        );
        let mut forced = request.clone();
        forced["confirm_stock"] = json!(true);
        forced["previous_stock"] = json!(stock);
        assert!(dispatch(&mut c, "print", forced).is_err());
        assert!(before == db::machines(&c).unwrap());
        assert_empty(&c);
    }
    request["device"] =
        json!(db::register(&mut c, "ble:p2", false, Model::P2, "P2", Some("p2")).unwrap());
    assert_eq!(
        dispatch(&mut c, "print", request).unwrap_err().code,
        "MODEL_MISMATCH"
    );
    assert_empty(&c);
}

#[test]
fn interrupted_page_insert_rolls_back_its_job_and_replay_key() {
    let mut c = queue();
    let device = register(&mut c, Model::P0);
    set_stock(&c, &device, Media::for_model(Model::P0).id, "").unwrap();
    let (request, _) = batch(&mut c, &device, &["SS8050"]);
    c.execute_batch(
        "create temp trigger interrupt_batch before insert on pages when new.n=1
         begin select raise(abort,'simulate second insert failure'); end;",
    )
    .unwrap();
    assert!(dispatch(&mut c, "print", request.clone()).is_err());
    assert_empty(&c);
    c.execute_batch("drop trigger interrupt_batch").unwrap();
    let job = dispatch(&mut c, "print", request.clone()).unwrap();
    assert_eq!(job["id"], request["job_id"]);
    assert_eq!(db::jobs(&c).unwrap()[0].total, 2);
}

#[test]
fn roll_changed_during_render_is_rechecked_in_the_submission_transaction() {
    use super::{prepare, print, Format};
    let mut c = queue();
    let device = register(&mut c, Model::P0);
    let media = Media::for_model(Model::P0);
    set_stock(&c, &device, media.id, "").unwrap();
    let (request, _) = batch(&mut c, &device, &["SS8050"]);
    let job = serde_json::from_value(request["job_id"].clone()).unwrap();
    let other = builtin_media()
        .iter()
        .find(|(model, m, _)| *model == Model::P0 && m.id != media.id)
        .unwrap()
        .1
        .id;
    let error = print::submit_batch(
        &mut c,
        job,
        request,
        print::StockPolicy::RequireMatch,
        |c, value| {
            let prepared = prepare(c, value, Format::Regions)?;
            set_stock(c, &device, other, "替换纸").unwrap();
            Ok(prepared)
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "MEDIA_MISMATCH");
    assert_eq!(db::machines(&c).unwrap()[0].media, Some(other.to_string()));
    assert_empty(&c);
}

#[test]
fn malformed_or_mixed_formats_never_fall_back_to_template_printing() {
    let mut c = queue();
    let media = Media::for_model(Model::P0);
    let mut p = json!({"model":"P0", "media_id":media.id, "svg":"<svg/>"});
    for format in [json!("svg-v2"), json!(null), json!(42)] {
        p["format"] = format;
        assert_eq!(
            dispatch(&mut c, "preview", p.clone()).unwrap_err().code,
            "UNSUPPORTED_FORMAT"
        );
    }
    p["format"] = json!("regions-v1");
    p["regions"] = json!([]);
    assert_eq!(
        dispatch(&mut c, "preview", p.clone()).unwrap_err().code,
        "INVALID_PAGE"
    );
    p.as_object_mut().unwrap().remove("svg");
    assert_eq!(
        dispatch(&mut c, "preview", p.clone()).unwrap_err().code,
        "INVALID_REGION"
    );
    p["regions"] =
        json!([{"type":"svg","x":1.5,"y":2,"w":6,"h":5,"svg":"<svg viewBox='0 0 5 0'/>"}]);
    let e = dispatch(&mut c, "preview", p).unwrap_err();
    assert_eq!(
        (e.code, e.page, e.region),
        ("INVALID_SVG", Some(1), Some(1))
    );
    assert_empty(&c);
}
