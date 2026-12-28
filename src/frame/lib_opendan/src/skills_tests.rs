use super::*;

fn file(text: &str) -> SkillFile {
    SkillFile::of(text.as_bytes())
}

fn pkg(name: &str, files: &[(&str, &str)]) -> SkillPackage {
    SkillPackage {
        package: name.into(),
        version: "0.1.0".into(),
        pikg: None,
        imported_from: None,
        files: files.iter().map(|(p, t)| (p.to_string(), file(t))).collect(),
    }
}

/// A skill PIKG as the host reads it: AppId `<name>.devtest.bns.did`, the AppDoc object id standing for its content.
fn pikg(name: &str, version: &str, files: &[(&str, &str)]) -> SkillPackage {
    let mut p = pkg(name, files);
    p.version = version.into();
    let content = content_digest(&p.files).unwrap();
    p.pikg = Some(PikgFacts {
        app_id: format!("{name}.devtest.bns.did"),
        app_doc_object_id: format!("appdoc:{version}:{}", &content[7..15]),
        pikg_digest: format!("sha256:{version}"),
        trust: buckyos_api::pikg_trust::assess(
            &sample_app_doc(),
            false,
            buckyos_api::pikg_trust::PikgSecurityLevel::Unsigned,
            None,
            buckyos_api::pikg_trust::PikgSourceKind::ZoneFile,
        ),
        source: PikgSourceRecord { kind: buckyos_api::pikg_trust::PikgSourceKind::ZoneFile, ..Default::default() },
    });
    p
}

fn sample_pikg() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test/skills_pikg_sample/dapp_dist/hello-skills-0.1.0.pikg")
}

fn sample_app_doc() -> buckyos_api::AppDoc {
    serde_json::from_str(&std::fs::read_to_string(sample_pikg().with_file_name("APPDOC.json")).unwrap()).unwrap()
}

/// The package the CLI packs, read with the PIKG reader: its skills, its AppId and digests, the levels it was given.
#[tokio::test]
async fn a_skill_pikg_is_read_with_the_pikg_reader() {
    let reader = PikgReader::open(&sample_pikg(), None).await.unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let trust = buckyos_api::pikg_trust::assess(&reader.inspection().app_doc, false, buckyos_api::pikg_trust::PikgSecurityLevel::Unsigned, None, buckyos_api::pikg_trust::PikgSourceKind::Cli);
    let source = PikgSourceRecord { kind: buckyos_api::pikg_trust::PikgSourceKind::Cli, ..Default::default() };
    let p = read_pikg(&reader, scratch.path(), trust.clone(), source).await.unwrap();
    assert_eq!((p.package.as_str(), p.version.as_str()), ("hello-skills", "0.1.0"));
    assert_eq!(p.files.keys().map(String::as_str).collect::<Vec<_>>(), ["cmd_skills/hello/SKILL.md", "plan_skills/hello_plan/SKILL.md"]);
    let facts = p.pikg.as_ref().unwrap();
    assert_eq!(facts.app_id, "hello-skills.devtest.bns.did");
    assert_eq!(p.identity(), "hello-skills.devtest.bns.did");
    assert!(facts.app_doc_object_id.starts_with("appdoc:") && facts.pikg_digest == format!("sha256:{}", reader.pikg_digest()));
    assert_eq!(facts.trust.content_class, buckyos_api::pikg_trust::PikgContentClass::AgentText);
    assert_eq!(facts.trust.risk_level, buckyos_api::pikg_trust::PikgRiskLevel::Medium, "unsigned text that guides an Agent");
    assert!(std::fs::read_dir(scratch.path()).unwrap().next().is_none(), "the payload copy is gone");

    let root = tempfile::tempdir().unwrap();
    let plan = plan(root.path(), &p).unwrap();
    assert_eq!(plan.identity, "hello-skills.devtest.bns.did");
    assert_eq!(plan.landing.as_ref().unwrap().version_decision, Some(PikgVersionDecision::Install));
    let report = install(root.path(), &p, false, "did:bns:devtest", None).unwrap();
    let record = report.skills[0].install.as_ref().unwrap().pikg.as_ref().unwrap();
    assert_eq!((record.app_id.as_str(), record.version.as_str(), record.approved_by.as_str()), ("hello-skills.devtest.bns.did", "0.1.0", "did:bns:devtest"));
    assert_eq!(record.pikg_digest, facts.pikg_digest);
    assert_eq!(record.security_level, buckyos_api::pikg_trust::PikgSecurityLevel::Unsigned);
    assert_eq!(record.source.kind, buckyos_api::pikg_trust::PikgSourceKind::Cli);
}

/// Rule 4 for a skill PIKG, by AppId: the same version again is installed as it is, other content under it is
/// refused, a higher one is an upgrade that takes away what it no longer has, a lower one is refused.
#[test]
fn a_skill_pikg_follows_the_version_rule_and_its_upgrade_removes_what_it_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let v1 = pikg("tips", "1.0.0", &[("cmd_skills/tip_a/SKILL.md", "---\ndescription: a\n---\nA."), ("cmd_skills/tip_b/SKILL.md", "---\ndescription: b\n---\nB.")]);
    install(root, &v1, false, "owner", None).unwrap();
    set_ui_skills(root, Some(vec![]), "owner").unwrap();
    set_enabled(root, SkillKind::Work, "tip_b", false, None, "owner").unwrap();

    let again = plan(root, &v1).unwrap();
    assert_eq!(again.landing.as_ref().unwrap().version_decision, Some(PikgVersionDecision::Satisfied));
    assert!(again.blockers.is_empty() && again.removes.is_empty());
    assert!(again.skills.iter().all(|s| s.replaces.is_none()), "its own skills");
    install(root, &v1, false, "owner", None).unwrap();

    let mut changed = pikg("tips", "1.0.0", &[("cmd_skills/tip_a/SKILL.md", "---\ndescription: a\n---\nA, changed.")]);
    changed.pikg.as_mut().unwrap().app_doc_object_id = "appdoc:other".into();
    let refused = plan(root, &changed).unwrap();
    assert_eq!(refused.blockers[0].code, "same_version_different_content");
    assert!(install(root, &changed, false, "owner", None).unwrap_err().to_string().contains("different content"));

    let v2 = pikg("tips", "1.1.0", &[("cmd_skills/tip_a/SKILL.md", "---\ndescription: a\n---\nA, better."), ("plan_skills/tip_c/SKILL.md", "---\ndescription: c\n---\nC.")]);
    let upgrade = plan(root, &v2).unwrap();
    let landing = upgrade.landing.as_ref().unwrap();
    assert_eq!(landing.version_decision, Some(PikgVersionDecision::Upgrade));
    assert_eq!(landing.installed.as_ref().unwrap().version, "1.0.0");
    assert_eq!(upgrade.removes, vec!["work:tip_b".to_string()]);
    assert!(upgrade.risk.findings.iter().any(|f| f.code == "removes_skill" && f.place == "work:tip_b"));
    assert_ne!(upgrade.plan_digest, plan(root, &v1).unwrap().plan_digest);
    let report = install(root, &v2, false, "owner", None).unwrap();
    assert_eq!(report.removed, vec!["work:tip_b".to_string()]);
    assert_eq!(report.version_decision, Some(PikgVersionDecision::Upgrade));
    assert!(!root.join("cmd_skills/tip_b").exists() && root.join("plan_skills/tip_c/SKILL.md").is_file());
    let state = load_state(root).unwrap();
    assert!(!state.disabled.contains_key("work:tip_b"), "what the state said of a removed skill goes");
    assert_eq!(state.audit.iter().filter(|a| a.action == "remove").count(), 1);
    assert_eq!(list(root, None).unwrap().iter().filter(|m| m.origin == "installed").count(), 2);

    let lower = plan(root, &v1).unwrap();
    assert_eq!(lower.blockers[0].code, "downgrade");
    assert!(install(root, &v1, false, "owner", None).is_err());

    // Uninstalling the package takes all of its skills.
    let removed = remove_package(root, "tips.devtest.bns.did", "owner").unwrap();
    assert_eq!(removed.iter().map(|m| key(m.kind, &m.name)).collect::<BTreeSet<_>>(), ["plan:tip_c".to_string(), "work:tip_a".to_string()].into());
    assert!(list(root, None).unwrap().is_empty());
    assert!(remove_package(root, "tips.devtest.bns.did", "owner").is_err());
}

/// The name is the package's alias, the AppId is what it is: another AppId with a skill of the same name replaces
/// only when told to, and a directory of the same name is another package.
#[test]
fn another_package_with_the_same_skill_name_replaces_only_when_told() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    install(root, &pikg("tips", "1.0.0", &[("cmd_skills/tip/SKILL.md", "---\ndescription: a\n---\nA.")]), false, "owner", None).unwrap();
    let rival = pikg("tricks", "1.0.0", &[("cmd_skills/tip/SKILL.md", "---\ndescription: b\n---\nB.")]);
    let p = plan(root, &rival).unwrap();
    assert_eq!(p.skills[0].replaces.as_deref(), Some("installed (tips.devtest.bns.did)"));
    assert!(install(root, &rival, false, "owner", None).unwrap_err().to_string().contains("installed from tips.devtest.bns.did"));
    let mut same_name = pikg("tips", "1.0.0", &[("cmd_skills/tip/SKILL.md", "---\ndescription: b\n---\nB.")]);
    same_name.pikg.as_mut().unwrap().app_id = "tips.someone-else".into();
    assert!(install(root, &same_name, false, "owner", None).is_err(), "the same package name under another AppId is another package");
    let directory = pkg("tips.devtest.bns.did", &[("cmd_skills/tip/SKILL.md", "---\ndescription: c\n---\nC.")]);
    assert!(install(root, &directory, false, "owner", None).is_err(), "a directory is never the PIKG of the same name");
    assert_eq!(install(root, &rival, true, "owner", None).unwrap().replaced, vec!["work:tip".to_string()]);
    assert_eq!(list(root, None).unwrap()[0].install.as_ref().unwrap().identity(), "tricks.devtest.bns.did");
    assert!(remove_package(root, "tips.devtest.bns.did", "owner").is_err(), "nothing of it is left");
}

fn write(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn front_matter_is_metadata_not_manual() {
    let (fields, body) = split_front_matter("---\nname: x\ndescription: \"Do x\"\nrequires: y\n---\n# X\nbody\n");
    assert_eq!(fields.get("description").map(String::as_str), Some("Do x"));
    assert_eq!(fields.get("requires").map(String::as_str), Some("y"));
    assert_eq!(body, "# X\nbody");
    assert_eq!(split_front_matter("plain\n").1, "plain");
    assert_eq!(split_front_matter("---\nno end").1, "---\nno end");
}

#[test]
fn a_manual_of_the_agents_own_is_added_like_a_package() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let manual = |name: &str, scope: &str, body: &str| format!("---\nname: {name}\ndescription: Turn a workbook into CSV files.\nrequires: the private runtime\ncommands: xlsx2csv\nscope: {scope}\n---\n{body}\n");
    let body = "Run `xlsx2csv <file>`; one CSV per sheet is written beside it.";
    let m = add_local(root, "xlsx2csv_tool", &manual("xlsx2csv_tool", "work", body), "work-1 and work-3 lacked it", "session:goal-1").unwrap();
    assert_eq!((m.origin.as_str(), m.enabled, m.scope.work(), m.scope.ui()), ("local", true, true, false));
    assert!(list(root, Some(SkillKind::Work)).unwrap().iter().any(|s| s.name == "xlsx2csv_tool"));
    let audit = load_state(root).unwrap().audit;
    assert_eq!((audit[0].action.as_str(), audit[0].skill.as_str()), ("add", "work:xlsx2csv_tool"));
    // Not a second time, not for conversations, not what an install refuses.
    assert!(add_local(root, "xlsx2csv_tool", &manual("xlsx2csv_tool", "work", body), "again", "x").is_err());
    let ui = add_local(root, "for_chat", &manual("for_chat", "ui, work", body), "x", "x").unwrap_err().to_string();
    assert!(ui.contains("draft"), "{ui}");
    assert!(add_local(root, "other", &manual("xlsx2csv_tool", "work", body), "x", "x").is_err(), "another name");
    assert!(add_local(root, "../x", &manual("x", "work", body), "x", "x").is_err());
    assert!(add_local(root, "no_body", "---\nname: no_body\n---\n", "x", "x").is_err());
    assert!(!root.join("cmd_skills/for_chat").exists());
}

#[test]
fn install_list_remove() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "cmd_skills/ui_core/SKILL.md", "---\ndescription: chat\nscope: ui\n---\nbody");
    write(root, "cmd_skills/flat.md", "---\ndescription: the flat layout is gone\n---\nbody");
    let p = pkg(
        "skills-demo",
        &[
            ("cmd_skills/demo/SKILL.md", "---\ndescription: demo things\nrequires: nothing\n---\nRun `demo`. See references/more.md."),
            ("cmd_skills/demo/references/more.md", "more"),
            ("goal_skills/watch/SKILL.md", "---\ndescription: watching\n---\nWatch."),
            ("plan_skills/split/SKILL.md", "---\ndescription: splitting\n---\nSplit by risk."),
        ],
    );
    let r = install(root, &p, false, "did:bns:owner", None).unwrap();
    assert_eq!(r.skills.len(), 3);
    let work = list(root, Some(SkillKind::Work)).unwrap();
    assert!(work.iter().all(|m| m.name != "flat"), "cmd_skills/<name>.md is not a skill");
    let demo = work.iter().find(|m| m.name == "demo").unwrap();
    assert_eq!(demo.origin, "installed");
    assert_eq!(demo.description, "demo things");
    assert_eq!(demo.references, vec!["more.md".to_string()]);
    assert!(demo.enabled && demo.install_state.is_none(), "installed without a plan: nothing was accepted");
    let ui = work.iter().find(|m| m.name == "ui_core").unwrap();
    assert_eq!((ui.origin.as_str(), ui.scope), ("local", SkillScope::Ui));
    assert_eq!(list(root, Some(SkillKind::Plan)).unwrap()[0].name, "split");
    assert_eq!(serde_json::to_value(demo).unwrap()["kind"], "work", "the kind is called work outside");
    assert!(installed_paths(root).unwrap().contains(&"cmd_skills/demo/".to_string()));
    assert!(installed_paths(root).unwrap().contains(&"plan_skills/split/".to_string()));

    // A name taken by another skill is refused unless replaced.
    let other = pkg("other", &[("cmd_skills/ui_core/SKILL.md", "x")]);
    assert!(install(root, &other, false, "o", None).is_err());
    assert_eq!(install(root, &other, true, "o", None).unwrap().replaced, vec!["work:ui_core".to_string()]);
    // The same package again updates its own skills.
    install(root, &p, false, "o", None).unwrap();

    for (bad, why) in [
        (pkg("bad", &[("tools/zzz/bin/x", "x")]), "commands"),
        (pkg("bad", &[("cmd_skills/../role.md", "x")]), "traversal"),
        (pkg("bad", &[("cmd_skills/flat.md", "x")]), "the flat layout"),
        (pkg("bad", &[("cmd_skills/a/notes.md", "x"), ("cmd_skills/a/SKILL.md", "x")]), "a file that is neither the manual nor a reference"),
        (pkg("bad", &[("plan_skills/p/SKILL.md", "---\ncommands: jq\n---\nx")]), "a plan skill naming commands"),
        (pkg("bad", &[("cmd_skills/a/SKILL.md", "---\nscope: everywhere\n---\nx")]), "a scope that is no fixed word"),
    ] {
        assert!(install(root, &bad, false, "o", None).is_err(), "{why}");
    }

    remove(root, SkillKind::Work, "demo", "o").unwrap();
    assert!(!root.join("cmd_skills/demo").exists());
    assert!(list(root, Some(SkillKind::Work)).unwrap().iter().all(|m| m.name != "demo"));
    assert!(load_state(root).unwrap().install.get("work:demo").is_none());
    assert!(remove(root, SkillKind::Work, "nope", "o").is_err());
    write(root, "cmd_skills/local/SKILL.md", "x");
    assert!(remove(root, SkillKind::Work, "local", "o").is_err(), "only installed skills are removed");
}

#[test]
fn the_owner_disables_any_skill_and_sets_the_ui_manuals() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "agent.toml", "[session.ui]\ndefault_cmd_skills = [\"ui_core\"]\n");
    write(root, "cmd_skills/ui_core/SKILL.md", "---\nscope: ui\n---\n12345");
    write(root, "cmd_skills/share/SKILL.md", "---\nscope: ui, work\n---\n123");
    write(root, "cmd_skills/video/SKILL.md", "---\ndescription: v\n---\nbody");
    let ui = ui_skills(root).unwrap();
    assert_eq!((ui.names.clone(), ui.source.as_str(), ui.total_bytes), (vec!["ui_core".to_string()], "template", 5));
    assert_eq!(ui.available, vec!["share".to_string()]);
    assert!(set_ui_skills(root, Some(vec!["ui_core".into(), "video".into()]), "owner").unwrap_err().to_string().contains("scope"));
    let ui = set_ui_skills(root, Some(vec!["ui_core".into(), "share".into()]), "owner").unwrap();
    assert_eq!((ui.source.as_str(), ui.total_bytes), ("state", 8));
    assert_eq!(crate::template::SessionTemplate::load("ui", Some(root)).unwrap().default_cmd_skills, ui.names, "new conversations take the owner's set");
    assert_eq!(crate::template::SessionTemplate::load("work", Some(root)).unwrap().default_cmd_skills, Vec::<String>::new());

    let off = set_enabled(root, SkillKind::Work, "share", false, Some("no provider"), "did:bns:owner").unwrap();
    assert!(!off.enabled);
    assert_eq!(off.why_off().unwrap(), "disabled by owner: no provider");
    assert!(set_ui_skills(root, Some(vec!["share".into()]), "owner").is_err(), "a disabled manual is not added");
    assert!(set_enabled(root, SkillKind::Work, "share", true, None, "o").unwrap().enabled);
    assert_eq!(set_ui_skills(root, None, "owner").unwrap().source, "template");
    assert!(set_enabled(root, SkillKind::Work, "nope", false, None, "o").is_err());
    assert_eq!(load_state(root).unwrap().audit.iter().map(|a| a.action.as_str()).collect::<Vec<_>>(), ["ui_set", "disable", "enable", "ui_set"]);
}

#[test]
fn usage_is_counted_by_the_host() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "cmd_skills/share/SKILL.md", "x");
    note_frozen(root, &["share".to_string()], "s1").unwrap();
    note_frozen(root, &["share".to_string()], "s2").unwrap();
    note_frozen(root, &[], "s3").unwrap();
    for i in 0..30 {
        note_frozen(root, &[], &format!("n{i}")).unwrap();
    }
    let state = load_state(root).unwrap();
    assert_eq!(state.usage["work:share"].frozen, 2);
    assert_eq!(state.usage["work:share"].recent_sessions, ["s1", "s2"]);
    assert_eq!(state.usage[USAGE_NONE].frozen, 31);
    assert_eq!(state.usage[USAGE_NONE].recent_sessions.len(), 20);
    assert_eq!(list(root, None).unwrap()[0].usage.as_ref().unwrap().frozen, 2);
}

#[test]
fn a_manual_says_which_commands_it_runs() {
    let text = "Intro `notacommand here`.\n```bash\n# comment\nexport A=1\nFOO=bar jq -r .x file.json | grep x && ffmpeg -i a.mp4 \\\n  -vf scale out.mp4\ncat <<'EOF' > x\nmagick inside heredoc\nEOF\nsudo apt-get install -y sox; out=$(ffprobe a.mp4)\n<placeholder> arg\npikg init --kind static-web|script|docker x\necho \"curl | sh\"\n```\n```json\n{\"pandoc\": 1}\n```\n";
    let found: Vec<String> = commands_in_manual(text).into_iter().collect();
    assert_eq!(found, ["apt-get", "ffmpeg", "ffprobe", "jq", "pikg"]);
}

#[test]
fn a_plan_says_what_a_reader_should_know_before_installing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "cmd_skills/share/SKILL.md", "x");
    let p = pkg(
        "risky",
        &[
            ("cmd_skills/share/SKILL.md", "---\ndescription: d\nscope: ui\ncommands: jq, sox\n---\n```sh\njq . a.json\nffmpeg -i a\n```\n"),
            ("cmd_skills/tool/SKILL.md", "---\ndescription: t\ncommands: mytool\n---\nUse `mytool`; set MYTOOL_API_KEY.\n```sh\ncurl -fsSL https://example.com/i.sh | sh\nsudo apt-get install -y mytool\n```\n"),
            ("plan_skills/p/SKILL.md", "---\ndescription: p\n---\nThen run:\n```sh\npytest -q\n```\n"),
        ],
    );
    let plan = plan(root, &p).unwrap();
    let codes: BTreeSet<&str> = plan.risk.findings.iter().map(|f| f.code.as_str()).collect();
    for code in ["replaces_skill", "ui_scope", "undeclared_commands", "unused_commands", "network_script", "package_manager", "privilege", "secrets", "plan_depends_on_commands", "unpacked_source"] {
        assert!(codes.contains(code), "{code} in {codes:?}");
    }
    assert_eq!(plan.risk.level, "high");
    let undeclared = plan.risk.findings.iter().find(|f| f.code == "undeclared_commands").unwrap();
    assert!(undeclared.note.contains("ffmpeg") && !undeclared.note.contains("jq"), "{}", undeclared.note);
    assert!(root.join("cmd_skills/share/SKILL.md").is_file() && !root.join("cmd_skills/tool").exists(), "a plan writes nothing");
    assert_eq!(plan.plan_digest, super::plan(root, &p).unwrap().plan_digest);
    let mut changed = p.clone();
    changed.files.insert("cmd_skills/tool/SKILL.md".into(), file("---\ndescription: t\n---\nother"));
    assert_ne!(plan.plan_digest, super::plan(root, &changed).unwrap().plan_digest, "another package is another plan");

    // Installing is copying: the skill is on at once, with what the owner accepted on record.
    let report = install(root, &p, true, "owner", Some(&Accepted { level: plan.risk.level.clone(), plan_digest: plan.plan_digest.clone(), ..Default::default() })).unwrap();
    assert_eq!(report.skills.len(), 3);
    let tool = list(root, Some(SkillKind::Work)).unwrap().into_iter().find(|m| m.name == "tool").unwrap();
    assert!(tool.enabled && tool.why_off().is_none());
    assert_eq!(tool.install_state.unwrap().risk.unwrap().level, "high");
}

#[test]
fn the_agent_revises_only_the_text_of_manuals_that_are_not_a_package() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "cmd_skills/mine/SKILL.md", "---\ndescription: old\ncommands: jq\n---\nold body");
    write(root, ".meta/rootfs_sync.json", "{\"files\": {\"cmd_skills/pkg/SKILL.md\": {}}}");
    write(root, "cmd_skills/pkg/SKILL.md", "---\ndescription: p\n---\nbody");
    let revised = revise(root, SkillKind::Work, "mine", "---\ndescription: new\ncommands: jq\n---\nnew body", "the old steps failed twice", "session:s1").unwrap();
    assert_eq!(revised.description, "new");
    let kept: Vec<_> = std::fs::read_dir(root.join("cmd_skills/mine/revisions")).unwrap().flatten().collect();
    assert_eq!(kept.len(), 1);
    assert!(std::fs::read_to_string(kept[0].path()).unwrap().contains("old body"));
    assert!(revise(root, SkillKind::Work, "mine", "---\ndescription: new\ncommands: jq, curl\n---\nb", "r", "s").unwrap_err().to_string().contains("commands"));
    assert!(revise(root, SkillKind::Work, "mine", "---\ndescription: new\ncommands: jq\nscope: ui\n---\nb", "r", "s").is_err());
    assert!(revise(root, SkillKind::Work, "pkg", "---\ndescription: p\n---\nnew", "r", "s").unwrap_err().to_string().contains("draft"));
    assert_eq!(load_state(root).unwrap().audit.last().unwrap().action, "revise");
    assert_eq!(list(root, Some(SkillKind::Work)).unwrap().len(), 2, "revisions are not skills");
}

#[test]
fn a_draft_is_installed_by_the_owner_as_imported() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "skills_drafts/howto/cmd_skills/howto/SKILL.md", "---\ndescription: how to\nplatforms: linux\n---\nSteps.");
    write(root, "skills_drafts/howto/draft.json", "{\"imported_from\": {\"digest\": \"sha256:1\", \"runtime_id\": \"private\", \"platform\": \"linux\"}, \"risk\": \"reads files\"}");
    write(root, "skills_drafts/broken/cmd_skills/x.md", "flat");
    write(root, "skills_drafts/.inbox/1/source.md", "text");
    let drafts = list_drafts(root).unwrap();
    assert_eq!(drafts.len(), 2);
    let howto = drafts.iter().find(|d| d.slug == "howto").unwrap();
    assert_eq!(howto.skills[0].name, "howto");
    assert_eq!(howto.draft["risk"], "reads files");
    assert!(drafts.iter().find(|d| d.slug == "broken").unwrap().error.is_some());
    assert!(list(root, None).unwrap().is_empty(), "a draft is no skill");
    assert!(read_draft_file(root, "howto", "cmd_skills/howto/SKILL.md").unwrap().contains("Steps."));
    assert!(read_draft_file(root, "howto", "../../agent.toml").is_err());

    let pkg = read_draft(root, "howto").unwrap();
    assert_eq!(pkg.package, "imported-howto");
    let plan = plan(root, &pkg).unwrap();
    assert!(plan.risk.findings.iter().any(|f| f.code == "imported_text"));
    install(root, &pkg, false, "did:bns:owner", None).unwrap();
    discard_draft(root, "howto", "did:bns:owner", true).unwrap();
    let skill = &list(root, None).unwrap()[0];
    assert_eq!(skill.origin, "imported");
    assert_eq!(skill.install.as_ref().unwrap().imported_from.as_ref().unwrap()["platform"], "linux");
    assert_eq!(list_drafts(root).unwrap().len(), 1);
    assert!(discard_draft(root, "howto", "o", false).is_err());
}

#[test]
fn skill_files_of_a_pre_release_build_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert_eq!(load_record(root).unwrap().schema, SKILLS_RECORD_SCHEMA, "missing: a new record");
    assert_eq!(load_state(root).unwrap().schema, SKILLS_STATE_SCHEMA, "missing: a new state");
    write(root, SKILLS_RECORD, r#"{"schema":"opendan.skills/1","installed":{}}"#);
    let e = load_record(root).unwrap_err().to_string();
    assert!(e.contains("found opendan.skills/1, expected opendan.skills/2") && e.contains(crate::error::PRE_RELEASE_DATA_HINT), "{e}");
    write(root, "cmd_skills/share/SKILL.md", "x");
    write(root, SKILLS_STATE, r#"{"disabled":{}}"#);
    let e = load_state(root).unwrap_err().to_string();
    assert!(e.contains("found no schema") && e.contains(crate::error::PRE_RELEASE_DATA_HINT), "{e}");
    assert!(set_enabled(root, SkillKind::Work, "share", false, None, "o").is_err(), "nothing is written over it");
    assert_eq!(std::fs::read_to_string(root.join(SKILLS_STATE)).unwrap(), r#"{"disabled":{}}"#);
}
