use super::*;
use crate::{AppType, SubPkgDesc};
use flate2::write::GzEncoder;
use flate2::Compression;
use name_lib::DID;
use package_lib::PackageMeta;
use std::io::Cursor;
use uuid::Uuid;

fn temp_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pikg-test-{prefix}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn make_tar_gz(dir: &Path, name: &str, inner: &[(&str, &[u8])]) -> PathBuf {
    let path = dir.join(name);
    let file = std::fs::File::create(&path).expect("create tar.gz");
    let encoder = GzEncoder::new(file, Compression::default());
    let mut tar = tar::Builder::new(encoder);
    for (entry_name, bytes) in inner {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, entry_name, Cursor::new(bytes.to_vec()))
            .expect("append tar entry");
    }
    tar.finish().expect("finish tar");
    path
}

/// 构造一个结构合法的 (AppDoc, PackageMeta, payload)。
struct Fixture {
    dir: PathBuf,
    app_doc: AppDoc,
    payload_path: PathBuf,
    meta_value: Value,
}

fn build_fixture() -> Fixture {
    let dir = temp_dir("fixture");
    let payload_path = make_tar_gz(&dir, "web-src.tar.gz", &[("index.html", b"hello")]);
    let size = std::fs::metadata(&payload_path).unwrap().len();
    let digest_hex = sha256_file_hex(&payload_path).unwrap();

    let owner = DID::from_str("did:bns:tester").unwrap();
    let mut meta = PackageMeta::new(
        "all.web.demo-web.tester.bns.did",
        "0.1.0",
        "tester",
        &owner,
        None,
    );
    meta.size = size;
    // content = sha256 chunk id，与 payload 一致，供 Verify 交叉校验。
    meta.content = format!("sha256:{digest_hex}");
    let meta_value = serde_json::to_value(&meta).unwrap();
    let (meta_obj_id, _) = build_named_object_by_json(ndn_lib::OBJ_TYPE_PKG, &meta_value);

    let mut web_desc = SubPkgDesc::new("all.web.demo-web.tester.bns.did#0.1.0");
    web_desc.pkg_objid = Some(meta_obj_id);
    let app_doc = AppDoc::builder(AppType::Web, "demo-web", "0.1.0", "tester", &owner)
        .web_pkg(web_desc)
        .build()
        .unwrap();

    Fixture {
        dir,
        app_doc,
        payload_path,
        meta_value,
    }
}

async fn build_valid_pikg(fixture: &Fixture) -> PathBuf {
    let dest = fixture.dir.join("demo.pikg");
    let builder = PikgBuilder::new().app_doc(&fixture.app_doc).unwrap();
    let (builder, _meta_id) = builder
        .add_package_meta_value(fixture.meta_value.clone())
        .unwrap();
    let builder = builder
        .add_payload_file("web", fixture.payload_path.clone())
        .unwrap();
    builder.write_to(&dest).await.unwrap();
    dest
}

/// 低层 zip 重写：对合法包做定点破坏。
/// mutate: (entry_name, bytes) -> None 表示删除该 entry，Some 表示替换内容。
/// extra: 追加 entry（可与已有重名，用于重复 entry 用例）。
fn rewrite_zip(
    src: &Path,
    dest: &Path,
    mutate: impl FnMut(&str, Vec<u8>) -> Option<Vec<u8>>,
    extra: Vec<(String, Vec<u8>)>,
) {
    rewrite_zip_with(src, dest, mutate, extra, false)
}

fn rewrite_zip_with(
    src: &Path,
    dest: &Path,
    mut mutate: impl FnMut(&str, Vec<u8>) -> Option<Vec<u8>>,
    extra: Vec<(String, Vec<u8>)>,
    deflate_chunks: bool,
) {
    use zip::write::SimpleFileOptions;
    let mut archive = open_archive(&PikgSource::File(src.to_path_buf())).unwrap();
    let out = std::fs::File::create(dest).unwrap();
    let mut writer = zip::ZipWriter::new(out);
    let options_for = |name: &str| {
        let method = if name.starts_with(CHUNKS_PREFIX) && !deflate_chunks {
            zip::CompressionMethod::Stored
        } else {
            zip::CompressionMethod::Deflated
        };
        SimpleFileOptions::default().compression_method(method)
    };
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        let name = String::from_utf8(entry.name_raw().to_vec()).unwrap();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        match mutate(&name, bytes) {
            Some(new_bytes) => {
                writer.start_file(name.as_str(), options_for(&name)).unwrap();
                writer.write_all(&new_bytes).unwrap();
            }
            None => continue,
        }
    }
    for (name, bytes) in extra {
        writer.start_file(name.as_str(), options_for(&name)).unwrap();
        writer.write_all(&bytes).unwrap();
    }
    writer.finish().unwrap();
}

fn expect_invalid(result: PikgResult<PikgReader>, needle: &str) {
    match result {
        Ok(_) => panic!("expected InvalidPackage containing `{needle}`"),
        Err(PikgError::InvalidPackage(msg)) => {
            assert!(
                msg.contains(needle),
                "expected error containing `{needle}`, got: {msg}"
            );
        }
        Err(other) => panic!("expected InvalidPackage, got: {other}"),
    }
}

/// A payload of any size has one chunk id, and the reader accepts it.
#[test]
fn a_payload_chunk_id_names_the_whole_file() {
    let dir = temp_dir("payload-chunk-id");
    let path = dir.join("payload.tar.gz");
    std::fs::write(&path, vec![7u8; 1024]).unwrap();
    let digest = sha256_file_hex(&path).unwrap();
    let id = payload_chunk_id(&path, 1024).unwrap();
    assert!(id.starts_with("mix256:"), "{id}");
    let bytes: Vec<u8> = (0..digest.len()).step_by(2).map(|i| u8::from_str_radix(&digest[i..i + 2], 16).unwrap()).collect();
    assert!(chunk_id_matches_content(&id, 1024, &bytes).unwrap());
}

/// An `ext_tools` package: one sub-package per platform; the reader verifies it like any other, and the product
/// refuses to run it, whoever asks.
#[tokio::test]
async fn ext_tools_package_reads_and_is_never_admitted() {
    let dir = temp_dir("ext-tools");
    let payload_path = make_tar_gz(&dir, "ext_tools_linux_x86_64.tar.gz", &[("ext-manifest.json", b"{}"), ("bin/demo", b"#!/bin/sh\n")]);
    let owner = DID::from_str("did:bns:tester").unwrap();
    let mut meta = PackageMeta::new("nightly-linux-amd64.ext_tools_linux_x86_64.ext-demo.tester.bns.did", "1.0.0", "tester", &owner, None);
    meta.size = std::fs::metadata(&payload_path).unwrap().len();
    meta.content = format!("sha256:{}", sha256_file_hex(&payload_path).unwrap());
    let meta_value = serde_json::to_value(&meta).unwrap();
    let (meta_obj_id, _) = build_named_object_by_json(ndn_lib::OBJ_TYPE_PKG, &meta_value);
    let mut desc = SubPkgDesc::new("nightly-linux-amd64.ext_tools_linux_x86_64.ext-demo.tester.bns.did#1.0.0");
    desc.pkg_objid = Some(meta_obj_id);
    let platform = crate::ext_tools_platform("linux-x86_64").unwrap();
    let app_doc = AppDoc::builder(AppType::ExtTools, "ext-demo", "1.0.0", "tester", &owner).ext_tools_pkg(platform, desc).build().unwrap();

    let dest = dir.join("ext-demo.pikg");
    let builder = PikgBuilder::new().app_doc(&app_doc).unwrap();
    let (builder, _) = builder.add_package_meta_value(meta_value).unwrap();
    builder.add_payload_file(platform.key, payload_path).unwrap().write_to(&dest).await.unwrap();
    let reader = PikgReader::open(&dest, None).await.unwrap();
    let read = reader.inspection().app_doc.clone();
    assert_eq!(read.get_app_type(), AppType::ExtTools);
    reader.verify_all_contents().await.unwrap();
    for origin in [crate::AdmissionOrigin::User, crate::AdmissionOrigin::Preinstall, crate::AdmissionOrigin::AgentRuntime, crate::AdmissionOrigin::Deployed] {
        assert_eq!(crate::ProductProfile::full().admit_app(&read, origin), Err(crate::AdmissionDenied::ExtToolsPackage));
    }
}

/// An `aiws` package (AI Workspace controls): one `aiws` sub-package carrying the bundle; the reader verifies it
/// like any other and a changed bundle no longer matches its digest.
#[tokio::test]
async fn aiws_package_reads_and_tampering_fails() {
    let dir = temp_dir("aiws");
    let payload_path = make_tar_gz(&dir, "aiws.tar.gz", &[("aiws-manifest.json", br#"{"manifest_version":1,"purpose":"aiws","controls":[],"workspace_templates":[]}"#), ("controls/kpi/component.json", b"{}")]);
    let size = std::fs::metadata(&payload_path).unwrap().len();
    let digest_hex = sha256_file_hex(&payload_path).unwrap();
    let owner = DID::from_str("did:bns:tester").unwrap();
    let mut meta = PackageMeta::new("all.aiws.kpi-pack.tester.bns.did", "0.1.0", "tester", &owner, None);
    meta.size = size;
    meta.content = format!("sha256:{digest_hex}");
    let meta_value = serde_json::to_value(&meta).unwrap();
    let (meta_obj_id, _) = build_named_object_by_json(ndn_lib::OBJ_TYPE_PKG, &meta_value);
    let mut desc = SubPkgDesc::new("all.aiws.kpi-pack.tester.bns.did#0.1.0");
    desc.pkg_objid = Some(meta_obj_id);
    let app_doc = AppDoc::builder(AppType::Aiws, "kpi-pack", "0.1.0", "tester", &owner).aiws_pkg(desc.clone()).build().unwrap();
    assert_eq!(app_doc.get_app_type(), AppType::Aiws);
    // an aiws package carries nothing else
    assert!(AppDoc::builder(AppType::Aiws, "kpi-pack", "0.1.0", "tester", &owner).aiws_pkg(desc.clone()).web_pkg(desc.clone()).build().is_err());
    assert!(AppDoc::builder(AppType::Web, "kpi-pack", "0.1.0", "tester", &owner).web_pkg(desc.clone()).aiws_pkg(desc).build().is_err());

    let dest = dir.join("kpi.pikg");
    let builder = PikgBuilder::new().app_doc(&app_doc).unwrap();
    let (builder, _) = builder.add_package_meta_value(meta_value).unwrap();
    builder.add_payload_file("aiws", payload_path).unwrap().write_to(&dest).await.unwrap();
    let reader = PikgReader::open(&dest, None).await.unwrap();
    assert_eq!(reader.inspection().app_doc.get_app_type(), AppType::Aiws);
    reader.verify_all_contents().await.unwrap();

    let tampered = dir.join("tampered.pikg");
    rewrite_zip(&dest, &tampered, |name, bytes| {
        if name.ends_with(".tar.gz") {
            let mut changed = bytes;
            let last = changed.len() - 1;
            changed[last] ^= 0xff;
            Some(changed)
        } else {
            Some(bytes)
        }
    }, vec![]);
    let failed = match PikgReader::open(&tampered, None).await {
        Err(_) => true,
        Ok(reader) => reader.verify_all_contents().await.is_err(),
    };
    assert!(failed, "a tampered aiws payload must not verify");
}

#[tokio::test]
async fn valid_partial_pikg_roundtrip() {
    let fixture = build_fixture();
    let pikg_path = build_valid_pikg(&fixture).await;

    let reader = PikgReader::open(&pikg_path, None).await.unwrap();
    let inspection = reader.inspection();
    assert_eq!(
        inspection.app_doc.app_did().to_string(),
        "did:bns:demo-web.tester"
    );
    assert_eq!(inspection.app_doc_object_id.obj_type, OBJ_TYPE_APP_DOC);
    assert!(inspection.signature.is_none());
    assert!(inspection.signed_app_doc_jwt.is_none());
    assert_eq!(inspection.package_meta.content_index.len(), 1);

    // Verify 级全量校验通过（含 PackageMeta chunk 交叉核对）。
    reader.verify_all_contents().await.unwrap();

    // Object provider：按 ObjId 取回 Package Meta。
    let meta_id = inspection
        .app_doc
        .pkg_list
        .web
        .as_ref()
        .unwrap()
        .pkg_objid
        .clone()
        .unwrap();
    let body = reader.read_object(&meta_id).await.unwrap().unwrap();
    let parsed: PackageMeta = serde_json::from_str(&body).unwrap();
    assert_eq!(parsed.version, "0.1.0");
    reader.verify_content(&parsed.content).await.unwrap();
    reader
        .verify_package_archive(&parsed.content)
        .await
        .unwrap();

    // 未知对象返回 None（不报错）。
    let missing = ObjId::new_by_raw("pkg".to_string(), vec![9u8; 32]);
    assert!(reader.read_object(&missing).await.unwrap().is_none());

    let _ = std::fs::remove_dir_all(&fixture.dir);
}

fn test_signer() -> (String, String, String) {
    let (pem, jwk) = name_lib::generate_ed25519_key_pair();
    let x = jwk["x"].as_str().unwrap().to_string();
    ("did:web:publisher.example".to_string(), pem, x)
}

async fn write_with(fixture: &Fixture, name: &str, jwt: Option<String>, json: bool) -> PathBuf {
    let path = fixture.dir.join(name);
    let mut builder = PikgBuilder::new();
    if json {
        builder = builder.app_doc(&fixture.app_doc).unwrap();
    }
    if let Some(jwt) = jwt {
        builder = builder.app_doc_jwt(jwt);
    }
    let (builder, _) = builder
        .add_package_meta_value(fixture.meta_value.clone())
        .unwrap();
    builder
        .add_payload_file("web", fixture.payload_path.clone())
        .unwrap()
        .write_to(&path)
        .await
        .unwrap();
    path
}

/// A JWS over `claims` with a hand-made header, signed by `pem`.
fn raw_jws(header: &str, claims: &Value, pem: &str) -> String {
    use ed25519_dalek::pkcs8::DecodePrivateKey;
    use ed25519_dalek::Signer;
    let key = ed25519_dalek::SigningKey::from_pkcs8_pem(pem).unwrap();
    let input = format!(
        "{}.{}",
        base64_url_encode(header.as_bytes()),
        base64_url_encode(serde_json::to_string(claims).unwrap().as_bytes())
    );
    let signature = key.sign(input.as_bytes());
    format!("{input}.{}", base64_url_encode(&signature.to_bytes()))
}

#[tokio::test]
async fn signed_appdoc_verifies_and_keeps_the_object_id() {
    let mut fixture = build_fixture();
    fixture.app_doc.window = Some(crate::AppWindowDeclaration {
        browser_open_modes: Some(vec![crate::AppBrowserOpen::Tab]),
        desktop_browser_open: Some(crate::AppBrowserOpen::Tab),
        ..Default::default()
    });
    let (did, pem, x) = test_signer();
    let unsigned = PikgReader::open(&build_valid_pikg(&fixture).await, None)
        .await
        .unwrap();

    let signed_path = fixture.dir.join("signed.pikg");
    let (builder, _) = PikgBuilder::new()
        .app_doc(&fixture.app_doc)
        .unwrap()
        .sign(&did, &pem)
        .unwrap()
        .add_package_meta_value(fixture.meta_value.clone())
        .unwrap();
    builder
        .add_payload_file("web", fixture.payload_path.clone())
        .unwrap()
        .write_to(&signed_path)
        .await
        .unwrap();

    let mut archive = open_archive(&PikgSource::File(signed_path.clone())).unwrap();
    let entry_names = (0..archive.len())
        .map(|index| archive.by_index(index).unwrap().name().to_string())
        .collect::<Vec<_>>();
    assert!(entry_names.iter().any(|name| name == APPDOC_JWT_ENTRY));
    assert!(entry_names.iter().any(|name| name == APPDOC_JSON_ENTRY));

    let reader = PikgReader::open(&signed_path, None).await.unwrap();
    let inspection = reader.inspection();
    assert_eq!(inspection.app_doc.window, fixture.app_doc.window);
    let signature = inspection.signature.clone().unwrap();
    assert_eq!(signature.signer_did, did);
    assert_eq!(signature.public_key, x);
    assert_eq!(
        inspection.app_doc_object_id,
        unsigned.inspection().app_doc_object_id
    );
    assert_ne!(inspection.pikg_digest, unsigned.inspection().pikg_digest);
    let jwt = inspection.signed_app_doc_jwt.clone().unwrap();
    let value = serde_json::to_value(&fixture.app_doc).unwrap();
    assert_eq!(jwt, sign_app_doc_jwt(&value, &did, &pem).unwrap());

    // the JWT alone is enough
    let jwt_only = write_with(&fixture, "jwt-only.pikg", Some(jwt.clone()), false).await;
    let reader = PikgReader::open(&jwt_only, None).await.unwrap();
    assert_eq!(reader.inspection().signature.as_ref().unwrap().signer_did, did);
    assert_eq!(
        reader.inspection().app_doc_object_id,
        unsigned.inspection().app_doc_object_id
    );

    // 旧 entry 名不再兼容，也不能在 APPDOC.json 存在时静默降级。
    let legacy_path = fixture.dir.join("legacy-wt.pikg");
    rewrite_zip(
        &signed_path,
        &legacy_path,
        |name, bytes| {
            if name == APPDOC_JWT_ENTRY {
                None
            } else {
                Some(bytes)
            }
        },
        vec![(LEGACY_APPDOC_WT_ENTRY.to_string(), jwt.into_bytes())],
    );
    expect_invalid(
        PikgReader::open(&legacy_path, None).await,
        "legacy APPDOC.wt entry is not supported",
    );

    let _ = std::fs::remove_dir_all(&fixture.dir);
}

#[tokio::test]
async fn bad_signatures_are_rejected() {
    let fixture = build_fixture();
    let (did, pem, x) = test_signer();
    let value = serde_json::to_value(&fixture.app_doc).unwrap();
    let jwt = sign_app_doc_jwt(&value, &did, &pem).unwrap();

    // a flipped signature byte
    let mut parts: Vec<String> = jwt.split('.').map(str::to_string).collect();
    let mut signature = base64url_decode(&parts[2]).unwrap();
    signature[0] ^= 0x01;
    parts[2] = base64_url_encode(&signature);
    let path = write_with(&fixture, "bad-sig.pikg", Some(parts.join(".")), true).await;
    expect_invalid(PikgReader::open(&path, None).await, "signature does not verify");

    // the claims changed after signing
    let mut parts: Vec<String> = jwt.split('.').map(str::to_string).collect();
    let mut claims = value.clone();
    claims["show_name"] = Value::String("Changed".to_string());
    parts[1] = base64_url_encode(serde_json::to_string(&claims).unwrap().as_bytes());
    let path = write_with(&fixture, "changed-claims.pikg", Some(parts.join(".")), false).await;
    expect_invalid(PikgReader::open(&path, None).await, "signature does not verify");

    // signed with another key than the one in the header
    let (_, other_pem, _) = test_signer();
    let header = format!(
        r#"{{"alg":"EdDSA","jwk":{{"crv":"Ed25519","kty":"OKP","x":"{x}"}},"kid":"{did}"}}"#
    );
    let path = write_with(&fixture, "other-key.pikg", Some(raw_jws(&header, &value, &other_pem)), true).await;
    expect_invalid(PikgReader::open(&path, None).await, "signature does not verify");

    // no jwk, a kid that is no DID, another alg, a key of another curve
    for (header, needle) in [
        (format!(r#"{{"alg":"EdDSA","kid":"{did}"}}"#), "jwk is missing"),
        (
            format!(r#"{{"alg":"EdDSA","jwk":{{"crv":"Ed25519","kty":"OKP","x":"{x}"}},"kid":"publisher"}}"#),
            "kid must be the signer DID",
        ),
        (
            format!(r#"{{"alg":"ES256","jwk":{{"crv":"Ed25519","kty":"OKP","x":"{x}"}},"kid":"{did}"}}"#),
            "alg must be EdDSA",
        ),
        (
            format!(r#"{{"alg":"EdDSA","jwk":{{"crv":"X25519","kty":"OKP","x":"{x}"}},"kid":"{did}"}}"#),
            "Ed25519 OKP",
        ),
    ] {
        let path = write_with(&fixture, "bad-header.pikg", Some(raw_jws(&header, &value, &pem)), true).await;
        expect_invalid(PikgReader::open(&path, None).await, needle);
    }

    // not a JWS at all
    let path = write_with(&fixture, "garbage.pikg", Some("not-a-jwt".to_string()), true).await;
    expect_invalid(PikgReader::open(&path, None).await, "APPDOC.jwt signature");

    let _ = std::fs::remove_dir_all(&fixture.dir);
}

#[tokio::test]
async fn named_store_source_reads_and_checks_the_digest() {

    let fixture = build_fixture();
    let pikg_path = build_valid_pikg(&fixture).await;
    let store = test_store(&fixture.dir.join("store")).await;
    let obj_id = store_pikg(&store, &pikg_path).await;
    let local = PikgReader::open(&pikg_path, None).await.unwrap();
    let digest = local.pikg_digest().to_string();

    // 原文件被替换不影响已入库的不可变对象（TOCTOU 防护）。
    std::fs::write(&pikg_path, b"tampered").unwrap();
    let reader = PikgReader::open_named(store.clone(), &obj_id, Some(&digest))
        .await
        .unwrap();
    assert_eq!(
        reader.inspection().app_doc_object_id,
        local.inspection().app_doc_object_id
    );
    reader.verify_all_contents().await.unwrap();
    let content = reader
        .inspection()
        .bundled_content_digests()
        .next()
        .unwrap()
        .to_string();
    reader.verify_package_archive(&content).await.unwrap();

    let result = PikgReader::open_named(store.clone(), &obj_id, Some(&"0".repeat(64))).await;
    assert!(matches!(result, Err(PikgError::InvalidPackage(_))));
    let chunk = ObjId::new(&{
        let body = store.get_object(&obj_id).await.unwrap();
        ndn_lib::load_named_obj::<FileObject>(&body)
            .unwrap()
            .content
    })
    .unwrap();
    assert!(PikgReader::open_named(store, &chunk, None).await.is_err());

    let _ = std::fs::remove_dir_all(&fixture.dir);
}

#[tokio::test]
async fn rejects_non_zip_and_missing_appdoc() {
    let dir = temp_dir("bad-magic");
    let not_zip = dir.join("fake.pikg");
    std::fs::write(&not_zip, b"this is not a zip file").unwrap();
    expect_invalid(PikgReader::open(&not_zip, None).await, "magic");

    // 有效 zip 但没有 APPDOC。
    let empty_zip = dir.join("empty.pikg");
    {
        use zip::write::SimpleFileOptions;
        let file = std::fs::File::create(&empty_zip).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        writer
            .start_file("assets/readme.txt", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"hi").unwrap();
        writer.finish().unwrap();
    }
    expect_invalid(PikgReader::open(&empty_zip, None).await, "APPDOC");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn rejects_path_traversal_and_symlink_entries() {
    let fixture = build_fixture();
    let pikg_path = build_valid_pikg(&fixture).await;

    // `..` 穿越。
    let bad = fixture.dir.join("traversal.pikg");
    rewrite_zip(
        &pikg_path,
        &bad,
        |_, bytes| Some(bytes),
        vec![("../escape.txt".to_string(), b"boom".to_vec())],
    );
    expect_invalid(PikgReader::open(&bad, None).await, "traversal");

    // 绝对路径。
    let bad = fixture.dir.join("absolute.pikg");
    rewrite_zip(
        &pikg_path,
        &bad,
        |_, bytes| Some(bytes),
        vec![("/etc/passwd".to_string(), b"boom".to_vec())],
    );
    expect_invalid(PikgReader::open(&bad, None).await, "absolute");

    // 反斜杠。
    let bad = fixture.dir.join("backslash.pikg");
    rewrite_zip(
        &pikg_path,
        &bad,
        |_, bytes| Some(bytes),
        vec![("a\\b.txt".to_string(), b"boom".to_vec())],
    );
    expect_invalid(PikgReader::open(&bad, None).await, "separators");

    // symlink entry。
    let bad = fixture.dir.join("symlink.pikg");
    {
        use zip::write::SimpleFileOptions;
        let mut archive = open_archive(&PikgSource::File(pikg_path.clone())).unwrap();
        let out = std::fs::File::create(&bad).unwrap();
        let mut writer = zip::ZipWriter::new(out);
        let options = SimpleFileOptions::default();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).unwrap();
            let name = String::from_utf8(entry.name_raw().to_vec()).unwrap();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            writer.start_file(name.as_str(), options).unwrap();
            writer.write_all(&bytes).unwrap();
        }
        writer
            .add_symlink("evil-link", "/etc/passwd", options)
            .unwrap();
        writer.finish().unwrap();
    }
    expect_invalid(PikgReader::open(&bad, None).await, "symlink");

    let _ = std::fs::remove_dir_all(&fixture.dir);
}

#[tokio::test]
async fn rejects_duplicate_entries() {
    let fixture = build_fixture();
    let pikg_path = build_valid_pikg(&fixture).await;

    // zip writer 自身拒绝重名，改为字节级补丁：先加一个同长度的占位
    // entry `APPDOC.jsoX`，再把它的名字（local header + central dir 两处）
    // 改写成 `APPDOC.json`，构造真正的重复 entry。
    let bad = fixture.dir.join("dup.pikg");
    rewrite_zip(
        &pikg_path,
        &bad,
        |_, bytes| Some(bytes),
        vec![("APPDOC.jsoX".to_string(), b"{}".to_vec())],
    );
    let mut bytes = std::fs::read(&bad).unwrap();
    let needle = b"APPDOC.jsoX";
    let replacement = b"APPDOC.json";
    let mut start = 0usize;
    let mut patched = 0;
    while let Some(pos) = bytes[start..]
        .windows(needle.len())
        .position(|window| window == needle)
    {
        let at = start + pos;
        bytes[at..at + needle.len()].copy_from_slice(replacement);
        start = at + needle.len();
        patched += 1;
    }
    assert!(patched >= 2, "expected name in local header + central dir");
    std::fs::write(&bad, &bytes).unwrap();

    expect_invalid(PikgReader::open(&bad, None).await, "duplicate");

    let _ = std::fs::remove_dir_all(&fixture.dir);
}

#[tokio::test]
async fn rejects_appdoc_pair_mismatch_and_schema_violations() {
    let fixture = build_fixture();
    let pikg_path = build_valid_pikg(&fixture).await;

    // 双 APPDOC 不一致：.jwt claims 是另一个文档。
    let other_owner = DID::from_str("did:bns:other").unwrap();
    let other_doc = AppDoc::builder(AppType::Web, "other-app", "9.9.9", "other", &other_owner)
        .web_pkg(
            SubPkgDesc::new("all.web.other-app.other.bns.did#9.9.9")
                .package_meta_object_id(ObjId::new_by_raw("pkg".to_string(), vec![9; 32])),
        )
        .build()
        .unwrap();
    let other_value = serde_json::to_value(&other_doc).unwrap();
    let (did, pem, _) = test_signer();
    let fake_jwt = sign_app_doc_jwt(&other_value, &did, &pem).unwrap();

    let bad = fixture.dir.join("pair-mismatch.pikg");
    rewrite_zip(
        &pikg_path,
        &bad,
        |_, bytes| Some(bytes),
        vec![(APPDOC_JWT_ENTRY.to_string(), fake_jwt.into_bytes())],
    );
    expect_invalid(
        PikgReader::open(&bad, None).await,
        "different canonical documents",
    );

    // @schema 错误。
    let bad = fixture.dir.join("bad-schema.pikg");
    rewrite_zip(
        &pikg_path,
        &bad,
        |name, bytes| {
            if name == PACKAGE_META_ENTRY {
                let mut value: Value = serde_json::from_slice(&bytes).unwrap();
                value["@schema"] = Value::String("buckyos.pikg.package-meta.v999".to_string());
                Some(serde_json::to_vec(&value).unwrap())
            } else {
                Some(bytes)
            }
        },
        vec![],
    );
    expect_invalid(PikgReader::open(&bad, None).await, "@schema");

    // app_doc_id 不一致。
    let bad = fixture.dir.join("bad-appdoc-id.pikg");
    rewrite_zip(
        &pikg_path,
        &bad,
        |name, bytes| {
            if name == PACKAGE_META_ENTRY {
                let mut value: Value = serde_json::from_slice(&bytes).unwrap();
                value["app_doc_id"] = Value::String(format!("appdoc:{}", "00".repeat(32)));
                Some(serde_json::to_vec(&value).unwrap())
            } else {
                Some(bytes)
            }
        },
        vec![],
    );
    expect_invalid(PikgReader::open(&bad, None).await, "app_doc_id");

    let _ = std::fs::remove_dir_all(&fixture.dir);
}

#[tokio::test]
async fn rejects_package_meta_objid_size_and_digest_corruption() {
    let fixture = build_fixture();
    let pikg_path = build_valid_pikg(&fixture).await;

    // Package Meta 内容被改（key 不再匹配重算 ObjId）。
    let bad = fixture.dir.join("bad-meta-objid.pikg");
    rewrite_zip(
        &pikg_path,
        &bad,
        |name, bytes| {
            if name == PACKAGE_META_ENTRY {
                let mut value: Value = serde_json::from_slice(&bytes).unwrap();
                let objects = value["package_objects"].as_object_mut().unwrap();
                for (_, meta) in objects.iter_mut() {
                    meta["version"] = Value::String("6.6.6".to_string());
                }
                Some(serde_json::to_vec(&value).unwrap())
            } else {
                Some(bytes)
            }
        },
        vec![],
    );
    expect_invalid(PikgReader::open(&bad, None).await, "recomputed obj id");

    // content_index size 撒谎（结构校验就应抓到，zip declared 不一致）。
    let bad = fixture.dir.join("bad-size.pikg");
    rewrite_zip(
        &pikg_path,
        &bad,
        |name, bytes| {
            if name == PACKAGE_META_ENTRY {
                let mut value: Value = serde_json::from_slice(&bytes).unwrap();
                let index = value["content_index"].as_object_mut().unwrap();
                for (_, entry) in index.iter_mut() {
                    entry["size"] = Value::from(123456u64);
                }
                Some(serde_json::to_vec(&value).unwrap())
            } else {
                Some(bytes)
            }
        },
        vec![],
    );
    expect_invalid(PikgReader::open(&bad, None).await, "size mismatch");

    // payload 内容被换：结构校验过（size 相同），Verify 必须抓 digest。
    let bad = fixture.dir.join("bad-digest.pikg");
    {
        let payload_size = std::fs::metadata(&fixture.payload_path).unwrap().len();
        let mut replaced = vec![0u8; payload_size as usize];
        replaced[0] = 0xAA;
        rewrite_zip(
            &pikg_path,
            &bad,
            move |name, bytes| {
                if name == "web.tar.gz" {
                    Some(replaced.clone())
                } else {
                    Some(bytes)
                }
            },
            vec![],
        );
    }
    let reader = PikgReader::open(&bad, None).await.unwrap();
    let digest = reader
        .inspection()
        .bundled_content_digests()
        .next()
        .unwrap()
        .to_string();
    let err = reader.verify_content(&digest).await.unwrap_err();
    assert!(err.to_string().contains("digest mismatch"), "{err}");

    // 缺 entry：content_index 指向不存在的路径。
    let bad = fixture.dir.join("missing-entry.pikg");
    rewrite_zip(
        &pikg_path,
        &bad,
        |name, bytes| {
            if name == "web.tar.gz" {
                None // 删除 payload
            } else {
                Some(bytes)
            }
        },
        vec![],
    );
    expect_invalid(PikgReader::open(&bad, None).await, "does not exist");

    let _ = std::fs::remove_dir_all(&fixture.dir);
}

/// The ZIP itself (T0-10): trailing bytes, other disks, other compression methods, a local header that says
/// something else than the central directory.
#[tokio::test]
async fn rejects_zip_structure_tricks() {
    let fixture = build_fixture();
    let pikg_path = build_valid_pikg(&fixture).await;
    let bytes = std::fs::read(&pikg_path).unwrap();
    let eocd = bytes.windows(4).rposition(|window| window == EOCD_SIG).unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = fixture.dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };

    let mut trailing = bytes.clone();
    trailing.extend_from_slice(b"junk");
    expect_invalid(PikgReader::open(&write("trailing.pikg", &trailing), None).await, "trailing data");

    let mut disks = bytes.clone();
    disks[eocd + 4] = 1;
    expect_invalid(PikgReader::open(&write("disks.pikg", &disks), None).await, "multi-disk");

    let mut counts = bytes.clone();
    counts[eocd + 8] = counts[eocd + 8].wrapping_add(1);
    expect_invalid(PikgReader::open(&write("counts.pikg", &counts), None).await, "counts disagree");

    // PACKAGE_META.json is deflated: say method 12 in both headers
    let mut method = bytes.clone();
    let name = PACKAGE_META_ENTRY.as_bytes();
    let mut patched = 0;
    for at in 0..method.len() - 4 {
        if method[at..at + 4] == ZIP_LOCAL_MAGIC && method.get(at + 30..at + 30 + name.len()) == Some(name) {
            method[at + 8] = 12;
            patched += 1;
        }
        if method[at..at + 4] == CENTRAL_DIR_SIG && method.get(at + 46..at + 46 + name.len()) == Some(name) {
            method[at + 10] = 12;
            patched += 1;
        }
    }
    assert_eq!(patched, 2);
    expect_invalid(PikgReader::open(&write("method.pikg", &method), None).await, "compression method");

    let mut local_name = bytes.clone();
    let at = local_name.windows(name.len()).position(|window| window == name).unwrap();
    local_name[at] = b'Q';
    expect_invalid(PikgReader::open(&write("local-name.pikg", &local_name), None).await, "disagrees");

    let _ = std::fs::remove_dir_all(&fixture.dir);
}

#[tokio::test]
async fn rejects_metadata_bomb() {
    let fixture = build_fixture();
    let pikg_path = build_valid_pikg(&fixture).await;

    // APPDOC.json 超过 1MiB。
    let bad = fixture.dir.join("appdoc-bomb.pikg");
    let mut huge =
        serde_json::to_vec(&serde_json::to_value(&fixture.app_doc).unwrap()).unwrap();
    huge.extend(std::iter::repeat(b' ').take((PIKG_MAX_APPDOC_BYTES + 10) as usize));
    rewrite_zip(
        &pikg_path,
        &bad,
        move |name, bytes| {
            if name == APPDOC_JSON_ENTRY {
                Some(huge.clone())
            } else {
                Some(bytes)
            }
        },
        vec![],
    );
    expect_invalid(PikgReader::open(&bad, None).await, "exceeds");

    let _ = std::fs::remove_dir_all(&fixture.dir);
}

#[tokio::test]
async fn copy_content_streams_and_validates() {
    let fixture = build_fixture();
    let pikg_path = build_valid_pikg(&fixture).await;
    let reader = PikgReader::open(&pikg_path, None).await.unwrap();
    let digest = reader
        .inspection()
        .bundled_content_digests()
        .next()
        .unwrap()
        .to_string();

    let dest = fixture.dir.join("materialized/web.tar.gz");
    reader.copy_content_to_file(&digest, &dest).await.unwrap();
    let copied_digest = sha256_file_hex(&dest).unwrap();
    assert_eq!(format!("sha256:{copied_digest}"), digest);

    let _ = std::fs::remove_dir_all(&fixture.dir);
}

#[test]
fn package_archive_rejects_absolute_parent_and_link_entries() {
    fn archive_with_raw_entry(name: &str) -> Vec<u8> {
        let encoder = GzEncoder::new(Vec::new(), Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_size(1);
        header.set_mode(0o644);
        header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        header.set_cksum();
        builder.append(&header, Cursor::new([1u8])).unwrap();
        let encoder = builder.into_inner().unwrap();
        encoder.finish().unwrap()
    }

    for name in ["/escape", "../escape", "C:/escape", "dir\\escape", "./index.html", "a//b", "a/./b"] {
        let archive = archive_with_raw_entry(name);
        assert!(validate_package_archive(Cursor::new(archive)).is_err(), "{name}");
    }
    assert!(validate_package_archive(Cursor::new(archive_with_raw_entry("a/b"))).is_ok());

    let encoder = GzEncoder::new(Vec::new(), Compression::default());
    let mut builder = tar::Builder::new(encoder);
    for _ in 0..2 {
        let mut header = tar::Header::new_gnu();
        header.set_size(1);
        header.set_mode(0o644);
        header.set_cksum();
        builder.append_data(&mut header, "twice.txt", Cursor::new([1u8])).unwrap();
    }
    let archive = builder.into_inner().unwrap().finish().unwrap();
    let err = validate_package_archive(Cursor::new(archive)).unwrap_err();
    assert!(err.to_string().contains("twice"), "{err}");

    let encoder = GzEncoder::new(Vec::new(), Compression::default());
    let mut builder = tar::Builder::new(encoder);
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Symlink);
    header.set_size(0);
    header.set_mode(0o777);
    header.set_cksum();
    builder
        .append_link(&mut header, "escape", "../../outside")
        .unwrap();
    let encoder = builder.into_inner().unwrap();
    let archive = encoder.finish().unwrap();
    assert!(validate_package_archive(Cursor::new(archive)).is_err());
}

#[test]
fn sub_pkg_name_rules() {
    assert!(validate_sub_pkg_name("amd64_docker_image").is_ok());
    assert!(validate_sub_pkg_name("web").is_ok());
    assert!(validate_sub_pkg_name("model.v1-x").is_ok());
    assert!(validate_sub_pkg_name("..").is_err());
    assert!(validate_sub_pkg_name("a/b").is_err());
    assert!(validate_sub_pkg_name("a\\b").is_err());
    assert!(validate_sub_pkg_name("").is_err());
    assert!(validate_sub_pkg_name("中文名").is_err());
}

async fn test_store(path: &Path) -> NamedDataMgr {
    use named_store::{NamedLocalStore, StoreLayout, StoreTarget};
    let local = NamedLocalStore::get_named_store_by_path(path.to_path_buf())
        .await
        .unwrap();
    let store_id = local.store_id().to_string();
    let store = NamedDataMgr::new();
    store
        .register_store(std::sync::Arc::new(tokio::sync::Mutex::new(local)))
        .await;
    store
        .add_layout(StoreLayout::new(
            1,
            vec![StoreTarget {
                store_id,
                device_did: String::new(),
                capacity: None,
                used: None,
                readonly: false,
                enabled: true,
                weight: 1,
            }],
            0,
            0,
        ))
        .await;
    store
}

async fn store_pikg(store: &NamedDataMgr, path: &Path) -> ObjId {
    use ndn_lib::StoreMode;
    use ndn_toolkit::{cacl_file_object, CheckMode};
    let (_, obj_id, _) = cacl_file_object(
        Some(store),
        path,
        &FileObject::default(),
        true,
        &CheckMode::ByFullHash,
        StoreMode::StoreInNamedMgr,
        None,
    )
    .await
    .unwrap();
    obj_id
}

fn mix_chunk(bytes: &[u8]) -> ChunkId {
    ChunkId::from_mix_hash_result(bytes.len() as u64, &Sha256::digest(bytes), ChunkType::Mix256)
}

/// An aiws bundle tree, plus `big.bin` ("hello world") stored as a chunk list of two chunks.
fn aiws_dir_content(dir: &Path, html: bool) -> PikgDirContent {
    let root = dir.join("tree");
    std::fs::create_dir_all(root.join("controls/kpi")).unwrap();
    let kind = if html { "html" } else { "declarative" };
    std::fs::write(
        root.join("aiws-manifest.json"),
        format!(r#"{{"manifest_version":5,"purpose":"aiws","controls":[{{"dir":"controls/kpi/","kind":"{kind}"}}],"workspace_templates":[]}}"#),
    )
    .unwrap();
    std::fs::write(root.join("controls/kpi/component.json"), b"{}").unwrap();
    std::fs::write(root.join("controls/kpi/index.html"), b"<p>kpi</p>").unwrap();
    std::fs::write(root.join("empty.txt"), b"").unwrap();
    let mut content = PikgDirContent::from_local_dir(&root, "aiws").unwrap();

    let mut list = Vec::new();
    for (index, part) in [&b"hello "[..], &b"world"[..]].iter().enumerate() {
        let path = dir.join(format!("part{index}"));
        std::fs::write(&path, part).unwrap();
        let chunk = mix_chunk(part);
        content
            .chunks
            .insert(chunk.to_string(), (path, 0, part.len() as u64));
        list.push(Value::String(chunk.to_string()));
    }
    let (list_id, list_text) = canonical_object(ndn_lib::OBJ_TYPE_CHUNK_LIST, &Value::Array(list)).unwrap();
    content.objects.insert(list_id.to_string(), list_text);
    let file = FileObject::new("big.bin".to_string(), 11, list_id.to_string());
    let (file_id, file_text) =
        canonical_object(ndn_lib::OBJ_TYPE_FILE, &serde_json::to_value(&file).unwrap()).unwrap();
    content.objects.insert(file_id.to_string(), file_text);

    let old_root = content.root.to_string();
    let mut root_value: Value = serde_json::from_str(&content.objects.remove(&old_root).unwrap()).unwrap();
    root_value["body"]["big.bin"] = Value::String(file_id.to_string());
    for field in ["total_size", "file_size"] {
        root_value[field] = Value::from(root_value[field].as_u64().unwrap() + 11);
    }
    root_value["file_count"] = Value::from(root_value["file_count"].as_u64().unwrap() + 1);
    let (root_id, root_text) = canonical_object(ndn_lib::OBJ_TYPE_DIR, &root_value).unwrap();
    content.objects.insert(root_id.to_string(), root_text);
    content.root = root_id;
    content.total_size += 11;
    content
}

async fn build_dir_pikg(dir: &Path, name: &str, app_type: AppType, content: &PikgDirContent) -> PathBuf {
    let owner = DID::from_str("did:bns:tester").unwrap();
    let sub = if app_type == AppType::Aiws { "aiws" } else { "web" };
    let mut meta = PackageMeta::new(&format!("all.{sub}.dir-pack.tester.bns.did"), "0.1.0", "tester", &owner, None);
    meta.size = content.total_size;
    meta.content = content.root.to_string();
    let meta_value = serde_json::to_value(&meta).unwrap();
    let (meta_obj_id, _) = build_named_object_by_json(ndn_lib::OBJ_TYPE_PKG, &meta_value);
    let mut desc = SubPkgDesc::new(&format!("all.{sub}.dir-pack.tester.bns.did#0.1.0"));
    desc.pkg_objid = Some(meta_obj_id);
    let builder = AppDoc::builder(app_type, "dir-pack", "0.1.0", "tester", &owner);
    let app_doc = if app_type == AppType::Aiws { builder.aiws_pkg(desc) } else { builder.web_pkg(desc) }
        .build()
        .unwrap();
    let path = dir.join(name);
    let (builder, _) = PikgBuilder::new()
        .app_doc(&app_doc)
        .unwrap()
        .add_package_meta_value(meta_value)
        .unwrap();
    builder
        .add_dir_content(sub, content.clone())
        .unwrap()
        .write_to(&path)
        .await
        .unwrap();
    path
}

/// A `model` App is installed by its identifier only: a `.pikg` carrying a model AppDoc is refused.
#[tokio::test]
async fn a_model_app_doc_in_a_pikg_is_rejected() {
    let dir = temp_dir("model-pikg");
    let tree = dir.join("weights");
    std::fs::create_dir_all(&tree).unwrap();
    std::fs::write(tree.join("tiny.gguf"), b"GGUF tiny weights").unwrap();
    let content = PikgDirContent::from_local_dir(&tree, crate::MODEL_SUB_PKG_KEY).unwrap();
    let owner = DID::from_str("did:bns:buckyos").unwrap();
    let mut meta = PackageMeta::new("all.model.tiny-q8-0.buckyos.bns.did", "1.0.0", "buckyos", &owner, None);
    meta.size = content.total_size;
    meta.content = content.root.to_string();
    let meta_value = serde_json::to_value(&meta).unwrap();
    let (meta_obj_id, _) = build_named_object_by_json(ndn_lib::OBJ_TYPE_PKG, &meta_value);
    let mut desc = SubPkgDesc::new("all.model.tiny-q8-0.buckyos.bns.did#1.0.0");
    desc.pkg_objid = Some(meta_obj_id);
    let app_doc = AppDoc::builder(AppType::Model, "tiny-q8-0", "1.0.0", "buckyos", &owner)
        .other_pkg(crate::MODEL_SUB_PKG_KEY, desc)
        .build()
        .unwrap();
    let path = dir.join("model.pikg");
    let (builder, _) = PikgBuilder::new().app_doc(&app_doc).unwrap().add_package_meta_value(meta_value).unwrap();
    builder.add_dir_content(crate::MODEL_SUB_PKG_KEY, content).unwrap().write_to(&path).await.unwrap();
    expect_invalid(PikgReader::open(&path, None).await, "has no .pikg file");
}

#[tokio::test]
async fn dir_sub_package_roundtrip() {
    let dir = temp_dir("dir-form");
    let content = aiws_dir_content(&dir, true);
    let path = build_dir_pikg(&dir, "dir.pikg", AppType::Aiws, &content).await;

    let reader = PikgReader::open(&path, None).await.unwrap();
    let root = content.root.to_string();
    let entry = reader.inspection().content_entry(&root).unwrap().clone();
    assert_eq!(entry.format, PIKG_CONTENT_FORMAT_DIR);
    assert_eq!(entry.path, format!("objects/{root}.json"));
    assert_eq!(entry.size, content.total_size);
    assert!(reader.is_dir_content("aiws"));
    assert!(reader.attached_object_ids().is_empty());
    reader.verify_all_contents().await.unwrap();
    reader.verify_package_archive(&root).await.unwrap();
    assert!(reader.copy_content_to_file(&root, &dir.join("out")).await.is_err());

    let files: Vec<String> = reader.dir_files("aiws").unwrap().into_iter().map(|file| file.path).collect();
    assert_eq!(
        files,
        ["aiws-manifest.json", "big.bin", "controls/kpi/component.json", "controls/kpi/index.html", "empty.txt"]
    );
    let read = |name: &'static str| reader.read_payload_file("aiws", name);
    assert_eq!(read("big.bin").await.unwrap().unwrap(), b"hello world");
    assert_eq!(read("./controls/kpi/index.html").await.unwrap().unwrap(), b"<p>kpi</p>");
    assert_eq!(read("empty.txt").await.unwrap().unwrap(), b"");
    assert!(read("controls").await.unwrap().is_none());
    assert!(read("missing.txt").await.unwrap().is_none());

    assert!(crate::pikg_trust::aiws_has_html_controls(&reader).await);
    let trust = crate::pikg_trust::assess_reader(&reader, crate::pikg_trust::PikgSourceKind::ZoneFile, "devtest", crate::PikgActorKind::Admin)
        .await
        .unwrap();
    assert_eq!(trust.security_level, crate::pikg_trust::PikgSecurityLevel::Unsigned);
    assert_eq!(trust.content_class, crate::pikg_trust::PikgContentClass::SandboxedCode);
    assert_eq!(trust.risk_level, crate::pikg_trust::PikgRiskLevel::Medium);
    let by_agent = crate::pikg_trust::assess_reader(&reader, crate::pikg_trust::PikgSourceKind::ZoneFile, "devtest", crate::PikgActorKind::Agent)
        .await
        .unwrap();
    assert_eq!((by_agent.risk_level, by_agent.counted_as_outside), (crate::pikg_trust::PikgRiskLevel::High, true));
    let no_html = build_dir_pikg(&dir, "no-html.pikg", AppType::Aiws, &aiws_dir_content(&dir.join("plain"), false)).await;
    let no_html = PikgReader::open(&no_html, None).await.unwrap();
    assert!(!crate::pikg_trust::aiws_has_html_controls(&no_html).await);

    // into a named store, twice; and the package itself read back from the store
    let store = test_store(&dir.join("store")).await;
    assert_eq!(reader.import_dir_content("aiws", &store).await.unwrap(), content.root);
    assert!(store.is_object_stored(&content.root, None).await.unwrap());
    assert_eq!(reader.import_dir_content("aiws", &store).await.unwrap(), content.root);
    let big = store.get_dir_child(&content.root, "big.bin").await.unwrap();
    let big: FileObject = ndn_lib::load_named_obj(&store.get_object(&big).await.unwrap()).unwrap();
    assert_eq!(big.size, 11);

    let obj_id = store_pikg(&store, &path).await;
    let named = PikgReader::open_named(store.clone(), &obj_id, Some(reader.pikg_digest()))
        .await
        .unwrap();
    named.verify_all_contents().await.unwrap();
    assert_eq!(named.read_payload_file("aiws", "big.bin").await.unwrap().unwrap(), b"hello world");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn dir_sub_package_rejections() {
    let dir = temp_dir("dir-reject");
    let content = aiws_dir_content(&dir, false);
    let path = build_dir_pikg(&dir, "dir.pikg", AppType::Aiws, &content).await;
    let last_chunk = mix_chunk(b"world").to_string();
    let html_file = {
        let reader = PikgReader::open(&path, None).await.unwrap();
        reader
            .dir_files("aiws")
            .unwrap()
            .into_iter()
            .find(|file| file.path == "controls/kpi/index.html")
            .unwrap()
            .file_obj_id
            .to_string()
    };
    let sub_dir = {
        let root: Value = serde_json::from_str(&content.objects[&content.root.to_string()]).unwrap();
        root["body"]["controls"].as_str().unwrap().to_string()
    };

    let bad = dir.join("missing-chunk.pikg");
    let chunk_entry = format!("{CHUNKS_PREFIX}{last_chunk}");
    rewrite_zip(&path, &bad, |name, bytes| (name != chunk_entry).then_some(bytes), vec![]);
    expect_invalid(PikgReader::open(&bad, None).await, "misses chunk");

    let bad = dir.join("extra-chunk.pikg");
    let stray = mix_chunk(b"stray").to_string();
    rewrite_zip(&path, &bad, |_, bytes| Some(bytes), vec![(format!("{CHUNKS_PREFIX}{stray}"), b"stray".to_vec())]);
    expect_invalid(PikgReader::open(&bad, None).await, "belongs to no dir sub package");

    let bad = dir.join("wrong-object.pikg");
    let object_entry = format!("{OBJECTS_PREFIX}{html_file}.json");
    rewrite_zip(&path, &bad, |name, bytes| {
        if name == object_entry {
            let mut value: Value = serde_json::from_slice(&bytes).unwrap();
            value["name"] = Value::String("other.html".to_string());
            Some(serde_json::to_vec(&value).unwrap())
        } else {
            Some(bytes)
        }
    }, vec![]);
    expect_invalid(PikgReader::open(&bad, None).await, "failed obj id recheck");

    let bad = dir.join("missing-object.pikg");
    let object_entry = format!("{OBJECTS_PREFIX}{sub_dir}.json");
    rewrite_zip(&path, &bad, |name, bytes| (name != object_entry).then_some(bytes), vec![]);
    expect_invalid(PikgReader::open(&bad, None).await, "misses object");

    let bad = dir.join("deflated-chunk.pikg");
    rewrite_zip_with(&path, &bad, |_, bytes| Some(bytes), vec![], true);
    expect_invalid(PikgReader::open(&bad, None).await, "must be stored");

    let bad = dir.join("unknown-format.pikg");
    rewrite_zip(&path, &bad, |name, bytes| {
        if name == PACKAGE_META_ENTRY {
            let mut value: Value = serde_json::from_slice(&bytes).unwrap();
            for (_, entry) in value["content_index"].as_object_mut().unwrap().iter_mut() {
                entry["format"] = Value::String("zip".to_string());
            }
            Some(serde_json::to_vec(&value).unwrap())
        } else {
            Some(bytes)
        }
    }, vec![]);
    expect_invalid(PikgReader::open(&bad, None).await, "unknown content format");

    // same length, other bytes: the structure holds, the content does not
    let bad = dir.join("tampered-chunk.pikg");
    rewrite_zip(&path, &bad, |name, bytes| {
        if name == chunk_entry {
            Some(b"WORLD".to_vec())
        } else {
            Some(bytes)
        }
    }, vec![]);
    let reader = PikgReader::open(&bad, None).await.unwrap();
    let err = reader.verify_all_contents().await.unwrap_err();
    assert!(err.to_string().contains("does not match its id"), "{err}");
    assert!(reader.read_payload_file("aiws", "big.bin").await.is_err());
    let store = test_store(&dir.join("store")).await;
    assert!(reader.import_dir_content("aiws", &store).await.is_err());
    assert!(!store.is_object_stored(&content.root, None).await.unwrap_or(false));
    // the store already holding the good chunk, or the whole dir, does not make the bad copy acceptable
    let seeded = test_store(&dir.join("seeded")).await;
    seeded.put_chunk(&mix_chunk(b"world"), b"world").await.unwrap();
    let err = reader.import_dir_content("aiws", &seeded).await.unwrap_err();
    assert!(err.to_string().contains("does not match its id"), "{err}");
    let good = PikgReader::open(&path, None).await.unwrap();
    good.import_dir_content("aiws", &seeded).await.unwrap();
    assert!(seeded.is_object_stored(&content.root, None).await.unwrap());
    assert!(reader.import_dir_content("aiws", &seeded).await.is_err());

    let web = build_dir_pikg(&dir, "web-dir.pikg", AppType::Web, &content).await;
    expect_invalid(PikgReader::open(&web, None).await, "only aiws packages");

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn entry_limits_and_unknown_entries() {
    let fixture = build_fixture();
    let pikg_path = build_valid_pikg(&fixture).await;

    let ok = fixture.dir.join("unknown-entry.pikg");
    rewrite_zip(&pikg_path, &ok, |_, bytes| Some(bytes), vec![("assets/readme.txt".to_string(), b"hi".to_vec())]);
    PikgReader::open(&ok, None).await.unwrap();

    let bad = fixture.dir.join("too-many.pikg");
    let extra = (0..PIKG_MAX_ENTRIES).map(|i| (format!("assets/{i}"), Vec::new())).collect();
    rewrite_zip(&pikg_path, &bad, |_, bytes| Some(bytes), extra);
    expect_invalid(PikgReader::open(&bad, None).await, "too many entries");

    // a dir package may go past 4096
    let tree = fixture.dir.join("many");
    std::fs::create_dir_all(&tree).unwrap();
    for i in 0..2100 {
        std::fs::write(tree.join(format!("f{i}.txt")), format!("file {i}")).unwrap();
    }
    let content = PikgDirContent::from_local_dir(&tree, "aiws").unwrap();
    let path = build_dir_pikg(&fixture.dir, "many.pikg", AppType::Aiws, &content).await;
    let reader = PikgReader::open(&path, None).await.unwrap();
    assert!(open_archive(&PikgSource::File(path.clone())).unwrap().len() > PIKG_MAX_ENTRIES);
    reader.verify_all_contents().await.unwrap();
    assert_eq!(reader.dir_files("aiws").unwrap().len(), 2100);

    let _ = std::fs::remove_dir_all(&fixture.dir);
}

#[tokio::test]
async fn attached_objects_are_checked_and_kept() {
    let fixture = build_fixture();
    let path = fixture.dir.join("attached.pikg");
    let proof = serde_json::json!({"content_id": "pkg:01", "curator": "did:bns:curator"});
    let (builder, proof_id) = PikgBuilder::new()
        .app_doc(&fixture.app_doc)
        .unwrap()
        .add_attached_object(ndn_lib::OBJ_TYPE_INCLUSION_PROOF, &proof)
        .unwrap();
    let (builder, _) = builder.add_package_meta_value(fixture.meta_value.clone()).unwrap();
    builder
        .add_payload_file("web", fixture.payload_path.clone())
        .unwrap()
        .write_to(&path)
        .await
        .unwrap();
    let reader = PikgReader::open(&path, None).await.unwrap();
    assert_eq!(reader.attached_object_ids(), vec![proof_id.clone()]);
    let body = reader.read_object(&proof_id).await.unwrap().unwrap();
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), proof);
    let plain = PikgReader::open(&build_valid_pikg(&fixture).await, None).await.unwrap();
    assert!(plain.attached_object_ids().is_empty());

    let bad = fixture.dir.join("tampered-attached.pikg");
    let entry = format!("{OBJECTS_PREFIX}{}.json", proof_id.to_string());
    rewrite_zip(&path, &bad, |name, bytes| {
        if name == entry { Some(br#"{"content_id":"pkg:02"}"#.to_vec()) } else { Some(bytes) }
    }, vec![]);
    expect_invalid(PikgReader::open(&bad, None).await, "failed obj id recheck");

    let bad = fixture.dir.join("misnamed-object.pikg");
    rewrite_zip(&path, &bad, |_, bytes| Some(bytes), vec![("objects/proof.json".to_string(), b"{}".to_vec())]);
    expect_invalid(PikgReader::open(&bad, None).await, "not named by an object id");

    let _ = std::fs::remove_dir_all(&fixture.dir);
}

#[tokio::test]
async fn html_controls_in_a_tar_gz_aiws_package() {
    let dir = temp_dir("aiws-html");
    let owner = DID::from_str("did:bns:tester").unwrap();
    for (html, expect) in [(true, crate::pikg_trust::PikgContentClass::SandboxedCode), (false, crate::pikg_trust::PikgContentClass::NoCode)] {
        let kind = if html { "html" } else { "composite" };
        let manifest = format!(r#"{{"manifest_version":5,"purpose":"aiws","controls":[{{"kind":"{kind}"}}],"workspace_templates":[]}}"#);
        let payload = make_tar_gz(&dir, &format!("aiws-{kind}.tar.gz"), &[("aiws-manifest.json", manifest.as_bytes())]);
        let mut meta = PackageMeta::new("all.aiws.kpi.tester.bns.did", "0.1.0", "tester", &owner, None);
        meta.size = std::fs::metadata(&payload).unwrap().len();
        meta.content = format!("sha256:{}", sha256_file_hex(&payload).unwrap());
        let meta_value = serde_json::to_value(&meta).unwrap();
        let (meta_obj_id, _) = build_named_object_by_json(ndn_lib::OBJ_TYPE_PKG, &meta_value);
        let mut desc = SubPkgDesc::new("all.aiws.kpi.tester.bns.did#0.1.0");
        desc.pkg_objid = Some(meta_obj_id);
        let app_doc = AppDoc::builder(AppType::Aiws, "kpi", "0.1.0", "tester", &owner).aiws_pkg(desc).build().unwrap();
        let path = dir.join(format!("{kind}.pikg"));
        let (builder, _) = PikgBuilder::new().app_doc(&app_doc).unwrap().add_package_meta_value(meta_value).unwrap();
        builder.add_payload_file("aiws", payload).unwrap().write_to(&path).await.unwrap();
        let reader = PikgReader::open(&path, None).await.unwrap();
        let trust = crate::pikg_trust::assess_reader(&reader, crate::pikg_trust::PikgSourceKind::Message, "devtest", crate::PikgActorKind::Admin).await.unwrap();
        assert_eq!(trust.content_class, expect);
        let risk = if html { crate::pikg_trust::PikgRiskLevel::High } else { crate::pikg_trust::PikgRiskLevel::Low };
        assert_eq!(trust.risk_level, risk);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The packages the build puts into rootfs (preinstalled Apps, Jarvis, aiws packages) and the samples the tests
/// ship open and verify; build outputs not built yet are skipped.
#[tokio::test]
async fn repository_packages_open_and_verify() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut checked = Vec::new();
    for dir in [
        "rootfs/data/cache",
        "rootfs/libexec/buckyos-agent/aiws-packages",
        "apps/jarvis_agent/dapp_dist",
        "apps/sys_test/dapp_dist",
        "apps/text_editor/dapp_dist",
        "../test/skills_pikg_sample/dapp_dist",
    ] {
        let Ok(entries) = std::fs::read_dir(root.join(dir)) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("pikg") {
                continue;
            }
            let reader = PikgReader::open(&path, None)
                .await
                .unwrap_or_else(|err| panic!("{}: {err}", path.display()));
            reader
                .verify_all_contents()
                .await
                .unwrap_or_else(|err| panic!("{}: {err}", path.display()));
            let digests: Vec<String> = reader.inspection().package_meta.content_index.keys().cloned().collect();
            for digest in digests {
                reader
                    .verify_package_archive(&digest)
                    .await
                    .unwrap_or_else(|err| panic!("{}: {err}", path.display()));
            }
            checked.push(path.display().to_string());
        }
    }
    eprintln!("checked {} packages: {checked:?}", checked.len());
}

/// The shared vectors (F6): every package `vectors.json` lists opens and verifies, or is rejected, as it says.
#[tokio::test]
async fn shared_vectors() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test/app_installer_test/pikg_samples/vectors");
    let listing = base.join("vectors.json");
    let Ok(text) = std::fs::read_to_string(&listing) else {
        eprintln!("skipped: {} does not exist yet", listing.display());
        return;
    };
    let doc: Value = serde_json::from_str(&text).unwrap();
    let vectors = doc.get("vectors").unwrap_or(&doc).as_array().expect("vectors.json lists vectors").clone();
    assert!(!vectors.is_empty());
    let missing: Vec<&str> = vectors
        .iter()
        .filter_map(|vector| vector["file"].as_str())
        .filter(|file| !base.join(file).exists())
        .collect();
    if !missing.is_empty() {
        eprintln!("skipped: vectors not generated yet ({} missing, e.g. {})", missing.len(), missing[0]);
        return;
    }
    let mut failures = Vec::new();
    for vector in vectors {
        let file = vector["file"].as_str().unwrap();
        let expect = vector["expect"].as_str().unwrap();
        let result = match PikgReader::open(&base.join(file), None).await {
            Ok(reader) => reader.verify_all_contents().await.map(|_| reader),
            Err(err) => Err(err),
        };
        match (expect, result) {
            ("accept", Ok(reader)) => {
                let inspection = reader.inspection();
                if let Some(app_type) = vector["app_type"].as_str() {
                    let actual = serde_json::to_value(inspection.app_doc.get_app_type()).unwrap();
                    if actual != app_type {
                        failures.push(format!("{file}: app_type {actual}, expected {app_type}"));
                    }
                }
                if let Some(signed) = vector["signed"].as_bool() {
                    if inspection.signature.is_some() != signed {
                        failures.push(format!("{file}: signed is {}", inspection.signature.is_some()));
                    }
                }
                if let Some(did) = vector["signer_did"].as_str() {
                    if inspection.signature.as_ref().map(|s| s.signer_did.as_str()) != Some(did) {
                        failures.push(format!("{file}: signer is not {did}"));
                    }
                }
                if let Some(key) = vector["public_key"].as_str() {
                    if inspection.signature.as_ref().map(|s| s.public_key.as_str()) != Some(key) {
                        failures.push(format!("{file}: signing key is not {key}"));
                    }
                }
                if let Some(id) = vector["app_doc_object_id"].as_str() {
                    if inspection.app_doc_object_id.to_string() != id {
                        failures.push(format!("{file}: app_doc_object_id {}", inspection.app_doc_object_id.to_string()));
                    }
                }
                if let Some(digest) = vector["pikg_digest"].as_str() {
                    if digest.strip_prefix("sha256:").unwrap_or(digest) != inspection.pikg_digest {
                        failures.push(format!("{file}: pikg_digest {}", inspection.pikg_digest));
                    }
                }
                let attached: Vec<String> = reader.attached_object_ids().iter().map(ObjId::to_string).collect();
                let expected_attached: Option<Vec<String>> = match vector.get("attached_objects") {
                    Some(list) => Some(serde_json::from_value(list.clone()).unwrap()),
                    None if file == "attached-object.pikg" => Some({
                        let mut archive = open_archive(&PikgSource::File(base.join(file))).unwrap();
                        let mut ids: Vec<String> = (0..archive.len())
                            .filter_map(|index| {
                                let name = archive.by_index_raw(index).unwrap().name().to_string();
                                name.strip_prefix(OBJECTS_PREFIX)?.strip_suffix(".json").map(str::to_string)
                            })
                            .collect();
                        ids.sort();
                        ids
                    }),
                    None => None,
                };
                if let Some(expected) = expected_attached {
                    if attached != expected {
                        failures.push(format!("{file}: attached objects {attached:?}, expected {expected:?}"));
                    }
                }
                if file == "attached-object.pikg" && attached.is_empty() {
                    failures.push(format!("{file}: no attached object found"));
                }
                // a dir sub package rebuilt here from its files has the id `buckyos pikg build` gave it
                for entry in inspection.package_meta.content_index.values() {
                    if entry.format != PIKG_CONTENT_FORMAT_DIR {
                        continue;
                    }
                    let tree = temp_dir("vector-tree");
                    for dir_file in reader.dir_files(&entry.sub_pkg_name).unwrap() {
                        let bytes = reader.read_payload_file(&entry.sub_pkg_name, &dir_file.path).await.unwrap().unwrap();
                        let path = tree.join(&dir_file.path);
                        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                        std::fs::write(path, bytes).unwrap();
                    }
                    let rebuilt = PikgDirContent::from_local_dir(&tree, &entry.sub_pkg_name).unwrap();
                    if rebuilt.root.to_string() != entry.digest {
                        failures.push(format!("{file}: rebuilt dir is {}, the package says {}", rebuilt.root.to_string(), entry.digest));
                    }
                    let _ = std::fs::remove_dir_all(&tree);
                }
            }
            ("reject", Err(_)) => {}
            ("accept", Err(err)) => failures.push(format!("{file}: rejected: {err}")),
            ("reject", Ok(_)) => failures.push(format!("{file}: accepted, expected a rejection ({})", vector["stage"])),
            (other, _) => failures.push(format!("{file}: unknown expectation {other}")),
        }
    }
    assert!(failures.is_empty(), "vector mismatches:\n{}", failures.join("\n"));
}

fn base64_url_encode(data: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}
