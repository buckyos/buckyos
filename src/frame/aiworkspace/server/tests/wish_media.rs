//! A macro's generated pictures (`aiws.ai.image`): the executor imports what the AI service made as a staged asset of
//! the Workspace, the macro holds only its object id, and `result.file` writes it as an image result — applied as an
//! asset with its size, produced again from the cache on a later run, and never an object the Workspace does not have.

#[path = "common/wishkit.rs"]
mod wishkit;
use serde_json::json;
use std::sync::atomic::Ordering;
use wishkit::*;

const PROGRAM: &str = r#"
export default async function main(aiws) {
  aiws.declare({ inputs: {}, ai: { image: { max_calls: 2 } } })
  const poster = await aiws.ai.image({ prompt: '雨夜快递员的电影海报，赛博朋克水彩', aspect: '3:4' })
  if (poster.kind !== 'image' || !poster.object_id.startsWith('cyfile:') || poster.width !== 64 || poster.height !== 48) throw new Error(JSON.stringify(poster))
  aiws.result.file('poster', poster, { title: '海报' })
}
"#;

const FOREIGN: &str = r#"
export default async function main(aiws) {
  aiws.declare({ inputs: {} })
  aiws.result.file('poster', { object_id: 'cyfile:' + 'ab'.repeat(32), media_type: 'image/png' })
}
"#;

fn analysis() -> Script {
    Box::new(|t: &Turn| match t.results.len() {
        0 => call("submit_analysis", json!({ "analysis": {
            "schema_version": "wish.analysis.v3", "status": "ready", "inputs": [],
            "context_prompt": "宏调用 aiws.ai.image 生成一张竖版电影海报。",
            "output_contract": { "results": [{ "name": "poster", "type": "image", "title": "海报" }] },
            "checks": [], "blockers": [], "warnings": [] } })),
        _ => text("分析完成。"),
    })
}

fn coding(source: &'static str) -> Script {
    Box::new(move |t: &Turn| match t.results.len() {
        0 => call("run_program", json!({ "source": source })),
        1 => call("finish", json!({ "summary": "完成" })),
        _ => text("已完成。"),
    })
}

#[test]
fn generated_pictures_are_staged_assets_the_macro_writes_by_id() {
    run_test(|| async move {
        let m = model();
        *m.analyze.lock().unwrap() = analysis();
        *m.execute.lock().unwrap() = coding(PROGRAM);
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), m.clone()).await;
        srv.ws = srv.rpc("ws.create", json!({ "title": "短片" })).await["workspace_id"].as_str().unwrap().to_string();
        srv.commit(json!([
            { "op": "entity.create", "entity_id": "sf-content", "type_id": "buckyos.container", "parent_id": "canvas-content", "order_key": "s",
              "payload": { "kind": "folder", "system": "surface_content", "surface_id": "sf", "title": "短片" } },
            { "op": "entity.create", "entity_id": "sf", "type_id": "buckyos.container", "parent_id": "surfaces", "order_key": "s", "name": "短片",
              "payload": { "kind": "surface", "layout": { "mode": "free" }, "title": "短片", "content_folder_id": "sf-content" } },
            { "op": "entity.create", "entity_id": "wish-poster", "type_id": "buckyos.wish", "parent_id": "sf-content", "order_key": "w", "name": "海报",
              "payload": { "title": "海报", "prompt": "画一张电影海报", "executor": "xllm", "output_mode": "overwrite",
                           "output": { "container_id": "sf-content", "surface_id": "sf", "name": "海报结果" } } },
        ])).await;
        srv.done(&srv.run("wish.xllm@1", json!({ "wish_id": "wish-poster", "stage": "analyze" })).await);

        // coding: the picture is generated once in the trial run; the macro is written, the picture only by a run
        let c = srv.run("wish.xllm@1", json!({ "wish_id": "wish-poster", "stage": "code" })).await;
        srv.done(&c);
        assert_eq!(m.image_calls.load(Ordering::SeqCst), 1);
        assert_eq!(m.budget.lock().unwrap()["image_model"], "image.txt2img", "the stage budget names the media models");
        assert_eq!(c["record"]["summary"]["trial"]["results"], 1);
        let w = srv.wish_of("wish-poster").await;
        assert_eq!(w["program"]["manifest"]["ai"]["image"]["max_calls"], 2);
        assert_eq!(c["record"]["outputs"]["program"]["ai"], true);

        // running the stored macro: the same request is answered from the cache — the same picture, nothing generated
        let r = srv.run("wish.xllm@1", json!({ "wish_id": "wish-poster", "stage": "run" })).await;
        srv.done(&r);
        assert_eq!(m.image_calls.load(Ordering::SeqCst), 1);
        assert!(r["record"].get("usage").is_none(), "a cached picture is no AI call: {}", r["record"]);
        let w = srv.wish_of("wish-poster").await;
        let asset = w["last_run"]["result_bindings"]["results"]["poster"]["entity_id"].as_str().unwrap().to_string();
        let read = srv.rpc("doc.read", json!({ "entity_id": asset })).await;
        let id = read["content"]["payload"]["object_id"].as_str().unwrap().to_string();
        assert!(id.starts_with("cyfile:"), "{read}");
        assert_eq!(read["content"]["payload"]["image"], json!({ "width": 64, "height": 48 }));
        assert_eq!(read["content"]["payload"]["file_name"], "poster.png");
        assert!(srv.asset_bytes(&srv.ws, &id).await.starts_with(b"\x89PNG"));

        // a macro cannot write an object of the store the Workspace does not have
        *m.execute.lock().unwrap() = coding(FOREIGN);
        let f = srv.run("wish.xllm@1", json!({ "wish_id": "wish-poster", "stage": "code" })).await;
        assert_eq!(f["state"], "failed", "{f}");
        assert!(f["error"]["detail"].as_str().unwrap_or("").contains("is not a file of this Workspace"), "{f}");
    });
}

/// A `w`×`h` picture in `format`: red on the left, blue on the right.
fn picture(w: u32, h: u32, format: image::ImageFormat) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, _| if x < w / 2 { image::Rgb([255, 0, 0]) } else { image::Rgb([0, 0, 255]) });
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img).write_to(&mut out, format).unwrap();
    out.into_inner()
}

/// A picture off the aspect the macro asked for by more than 5% is cropped around its centre when
/// the executor imports it (`asset.import_object { obj_id, aspect }`), never scaled; the picture as it came stays staged
/// and is named; within 5%, without an aspect, or a picture this cannot crop, it is staged as it came.
#[test]
fn a_generated_picture_off_the_asked_aspect_is_cropped_on_import() {
    run_test(|| async move {
        let mut srv = Srv::start(tempfile::tempdir().unwrap(), model()).await;
        srv.ws = srv.rpc("ws.create", json!({ "title": "pictures" })).await["workspace_id"].as_str().unwrap().to_string();
        let mut n = 0;
        let mut generated = |bytes: Vec<u8>| {
            n += 1;
            let key = format!("aicc/{n}");
            let nfs = &srv.nfs;
            async move { nfs.put("alice", "assets", &key, bytes).await["obj_id"].as_str().unwrap().to_string() }
        };
        let png = generated(picture(600, 400, image::ImageFormat::Png)).await;
        let jpeg = generated(picture(600, 400, image::ImageFormat::Jpeg)).await;
        let webp = generated(picture(600, 400, image::ImageFormat::WebP)).await;
        let gif = generated(b"GIF89a\x02\x00\x01\x00\x00\x00\x00;".to_vec()).await;
        let import = |obj: &str, aspect: serde_json::Value| srv.rpc("asset.import_object", json!({ "obj_id": obj, "aspect": aspect }));

        // a landscape picture for a portrait asked: the full height, the middle third of the width
        let crop = import(&png, json!("2:3")).await;
        assert_eq!((crop["media_type"].as_str(), &crop["image"]), (Some("image/png"), &json!({ "width": 267, "height": 400 })), "{crop}");
        assert_eq!(crop["original"], json!({ "object_id": png, "media_type": "image/png", "size": crop["original"]["size"], "image": { "width": 600, "height": 400 } }));
        let id = crop["object_id"].as_str().unwrap().to_string();
        assert_ne!(id, png);
        assert_eq!(crop["key"], json!(format!("{}/{id}", srv.ws)));
        let bytes = srv.asset_bytes(&srv.ws, &id).await;
        let back = image::load_from_memory(&bytes).unwrap().to_rgb8();
        assert_eq!((back.width(), back.height(), back.get_pixel(0, 0).0, back.get_pixel(266, 399).0), (267, 400, [255, 0, 0], [0, 0, 255]), "the centre: red, then blue");
        assert_eq!(srv.asset_bytes(&srv.ws, &png).await, picture(600, 400, image::ImageFormat::Png), "the picture as it came is kept");
        // what a cache hit does: the crop imported again for the run is already in shape — the same object, nothing cut
        let again = import(&id, json!("2:3")).await;
        assert_eq!((again["object_id"].as_str(), again.get("original")), (Some(id.as_str()), None), "{again}");

        // within 5% (1.48 for 1.5), or no aspect asked: as it came
        for aspect in [json!("3:2"), json!("37:25"), serde_json::Value::Null] {
            let same = import(&png, aspect.clone()).await;
            assert_eq!((same["object_id"].as_str(), same.get("original"), &same["image"]), (Some(png.as_str()), None, &json!({ "width": 600, "height": 400 })), "{aspect}: {same}");
        }

        // each format stays itself: a JPEG, a WebP (its size read from its header)
        let square = import(&jpeg, json!("1:1")).await;
        assert_eq!((square["media_type"].as_str(), &square["image"], square["original"]["object_id"].as_str()), (Some("image/jpeg"), &json!({ "width": 400, "height": 400 }), Some(jpeg.as_str())), "{square}");
        let wide = import(&webp, json!("16:9")).await;
        assert_eq!((wide["media_type"].as_str(), &wide["image"], wide["original"]["image"].clone()), (Some("image/webp"), &json!({ "width": 600, "height": 338 }), json!({ "width": 600, "height": 400 })), "{wide}");

        // a picture this cannot decode is kept as it came; an aspect that is no W:H is refused
        let kept = import(&gif, json!("1:1")).await;
        assert_eq!((kept["object_id"].as_str(), kept["media_type"].as_str(), kept.get("original")), (Some(gif.as_str()), Some("image/gif"), None), "{kept}");
        let bad = srv.rpc_raw("asset.import_object", json!({ "obj_id": png, "aspect": "wide" })).await;
        assert_eq!(bad["result"]["error"]["code"], "INVALID_OPERATION", "{bad}");
    });
}
