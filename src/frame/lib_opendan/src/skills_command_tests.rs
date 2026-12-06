use super::*;
use buckyos_api::{ExtToolsCatalogEntry, ExtToolsCommand, ExtToolsManifest, ExtToolsRequire};

fn entry(id: &str, version: &str, commands: &[&str], requires: &[&str]) -> ExtToolsCatalogEntry {
    ExtToolsCatalogEntry {
        manifest: ExtToolsManifest {
            object_extensions: None,
            schema: buckyos_api::EXT_TOOLS_MANIFEST_SCHEMA.to_string(),
            id: id.to_string(),
            version: version.to_string(),
            requires: requires.iter().map(|r| ExtToolsRequire { id: r.to_string(), version: "*".to_string() }).collect(),
            conflicts: vec![],
            provides: commands.iter().map(|c| ExtToolsCommand { command: c.to_string(), version_probe: format!("{c} -v"), smoke: None, needs: vec![] }).collect(),
            platforms: vec!["linux-x86_64".to_string()],
            size_bytes: BTreeMap::new(),
            license: String::new(),
            desc: String::new(),
            online: vec![],
        },
        pikg_digest: format!("sha256:{id}{version}"),
        content_id: format!("file:{id}{version}"),
        app_id: String::new(),
        app_doc_object_id: String::new(),
        seed: false,
        record: None,
    }
}

fn found(entries: &[(&str, ProvidedBy)]) -> BTreeMap<String, ResolvedCommand> {
    entries.iter().map(|(n, by)| (n.to_string(), ResolvedCommand { path: format!("/x/{n}"), version: None, provided_by: *by, stub: false })).collect()
}

fn commands(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| n.to_string()).collect()
}

#[test]
fn a_skill_is_ready_from_any_source_and_says_whose_it_is() {
    let none = BTreeMap::new();
    let status = commands_status(&commands(&["ffmpeg"]), &found(&[("ffmpeg", ProvidedBy::Exttools)]), &[], &none);
    assert_eq!(status.state, SkillCommandsState::Ready);
    assert_eq!(status.commands["ffmpeg"].provided_by, Some(ProvidedBy::Exttools));
    let status = commands_status(&commands(&["ffmpeg", "jq"]), &found(&[("ffmpeg", ProvidedBy::System), ("jq", ProvidedBy::Exttools)]), &[], &none);
    assert_eq!(status.state, SkillCommandsState::ReadySystem, "the owner's own ffmpeg counts");
    let status = commands_status(&commands(&["mine"]), &found(&[("mine", ProvidedBy::Agent)]), &[], &none);
    assert_eq!(status.state, SkillCommandsState::Ready);
    let mut stubbed = found(&[("ffmpeg", ProvidedBy::Exttools)]);
    stubbed.get_mut("ffmpeg").unwrap().stub = true;
    assert_eq!(commands_status(&commands(&["ffmpeg"]), &stubbed, &[], &none).state, SkillCommandsState::Partial, "a stub is not a command");
    // the browser's launcher is there, the browser is not downloaded yet: wait for it, do not offer the package again
    let mut browser = found(&[("chromium", ProvidedBy::Exttools), ("agent-browser", ProvidedBy::Exttools)]);
    browser.get_mut("chromium").unwrap().stub = true;
    let status = commands_status(&commands(&["agent-browser", "chromium"]), &browser, &[], &none);
    assert_eq!(status.state, SkillCommandsState::Partial);
    assert!(status.recommended_packages.is_empty() && status.no_package.is_empty(), "{status:?}");
    assert_eq!(status.waiting_online, vec![WaitingOnline { package: "ext-core".into(), item: "chromium".into(), commands: vec!["chromium".into()] }]);
    // no launcher at all: the package is what is missing
    let status = commands_status(&commands(&["chromium"]), &BTreeMap::new(), &[], &none);
    assert!(status.waiting_online.is_empty());
    assert_eq!(status.no_package, vec!["chromium".to_string()]);
}

#[test]
fn what_is_missing_points_at_the_package_needing_the_least() {
    let none = BTreeMap::new();
    let core = entry("ext-core", "1.0.0", &["python3"], &[]);
    let media_old = entry("ext-media", "1.0.0", &["ffmpeg"], &["ext-core"]);
    let media = entry("ext-media", "1.2.0", &["ffmpeg", "ffprobe"], &["ext-core"]);
    let standalone = entry("ext-ffmpeg", "3.0.0", &["ffmpeg"], &[]);
    let catalog = vec![core.clone(), media_old, media];
    let status = commands_status(&commands(&["ffmpeg", "ffprobe", "blender"]), &BTreeMap::new(), &catalog, &none);
    assert_eq!(status.state, SkillCommandsState::Partial);
    assert_eq!(status.recommended_packages.len(), 1);
    let package = &status.recommended_packages[0];
    assert_eq!((package.id.as_str(), package.version.as_str()), ("ext-media", "1.2.0"), "the newest version");
    assert_eq!(package.requires_chain, vec!["ext-core".to_string()]);
    assert_eq!(package.provides, commands(&["ffmpeg", "ffprobe"]));
    assert_eq!(status.no_package, commands(&["blender"]), "no package has it: the owner brings it");

    let mut with_standalone = catalog.clone();
    with_standalone.push(standalone);
    let status = commands_status(&commands(&["ffmpeg"]), &BTreeMap::new(), &with_standalone, &none);
    assert_eq!(status.recommended_packages[0].id, "ext-ffmpeg", "nothing else to enable");
}

#[test]
fn a_manual_names_its_commands_in_its_front_matter() {
    let meta = skill_meta(SkillKind::Work, "x", "---\nname: x\ncommands: ffmpeg, ffprobe , ../evil, magick\n---\nbody\n");
    assert_eq!(meta.commands, commands(&["ffmpeg", "ffprobe", "magick"]));
    assert!(skill_meta(SkillKind::Work, "x", "---\nname: x\n---\nbody\n").commands.is_empty());
}

#[test]
fn only_a_command_a_check_looked_for_is_known_to_be_missing() {
    let mut caps = RuntimeCaps::default();
    assert!(known_missing_commands(&commands(&["ffmpeg"]), &caps).is_empty(), "no check yet");
    caps.baseline_check = Some(BaselineCheck { checked_at_ms: 1, level: buckyos_api::RuntimeBaseline::Standard, ok: true, missing: vec![], unmanaged: vec![], resolved: found(&[("jq", ProvidedBy::System)]), ext: None, error: None });
    assert_eq!(known_missing_commands(&commands(&["ffmpeg", "jq", "blender"]), &caps), commands(&["ffmpeg"]), "ffmpeg was looked for, blender was not");
    caps.tools_check = Some(ToolsCheck { checked_at_ms: 1, present: vec![], missing: vec![], resolved: found(&[("blender", ProvidedBy::System)]), error: None });
    assert_eq!(known_missing_commands(&commands(&["blender"]), &caps), Vec::<String>::new());
}

#[test]
fn a_skill_is_text_only() {
    let root = std::env::temp_dir().join(format!("skills-text-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let mut pkg = SkillPackage { package: "p".to_string(), version: "1".to_string(), ..Default::default() };
    pkg.files.insert("cmd_skills/s/SKILL.md".to_string(), SkillFile::of(b"---\nname: s\n---\nbody\n"));
    for path in ["tools/s/bin/mytool", "tools/s/install.toml"] {
        pkg.files.insert(path.to_string(), SkillFile::of(b"#!/bin/sh\n"));
        let error = install(&root, &pkg, false, "t", None).unwrap_err().to_string();
        assert!(error.contains("text only") && error.contains("extension package"), "{error}");
        assert_eq!(lint_package(&pkg)[0].code, "invalid_package");
        pkg.files.remove(path);
    }
    pkg.files.insert("cmd_skills/s/references/logo.bin".to_string(), SkillFile::of(&[0xff, 0xfe, 0x00]));
    assert!(install(&root, &pkg, false, "t", None).unwrap_err().to_string().contains("not UTF-8 text"));
    pkg.files.remove("cmd_skills/s/references/logo.bin");
    assert!(install(&root, &pkg, false, "t", None).is_ok());
    assert!(!root.join("tools").exists());
    let _ = std::fs::remove_dir_all(&root);
}
