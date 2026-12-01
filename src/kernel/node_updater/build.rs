use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::Path,
};
use toml::value::Datetime;

#[derive(Deserialize)]
struct Registry {
    review: Review,
    reader: Vec<Reader>,
    audited_sources: BTreeMap<String, String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Review {
    commit: String,
    date: Datetime,
    changed: Datetime,
    conclusion: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reader {
    id: String,
    owner: String,
    rust: String,
    areas: Vec<String>,
    depends: Vec<String>,
    audit: Vec<String>,
    schema: String,
    library: String,
    /// Import conversion for a restore into a different root or host system.
    #[serde(default)]
    convert: Option<String>,
}

mod registry_paths;

/// `apps.buckyos.modules` (program files) and `data_paths` from bucky_project.yaml.
fn project_paths(text: &str) -> (Vec<String>, Vec<String>) {
    let mut section = Vec::<(usize, String)>::new();
    let (mut modules, mut data) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let body = line.split(" #").next().unwrap().trim_end();
        if body.trim().is_empty() || body.trim_start().starts_with('#') {
            continue;
        }
        let item = body.trim();
        // A list item may sit at the indentation of its key.
        let indent = body.len() - body.trim_start().len() + usize::from(item.starts_with("- "));
        while section.last().is_some_and(|(i, _)| *i >= indent) {
            section.pop();
        }
        let path: Vec<&str> = section.iter().map(|(_, k)| k.as_str()).collect();
        if path == ["apps", "buckyos", "modules"] {
            let (_, value) = item.split_once(':').expect("module entry");
            modules.push(value.trim().to_string());
            continue;
        }
        if path == ["apps", "buckyos", "data_paths"] {
            data.push(item.strip_prefix("- ").expect("data path entry").trim().to_string());
            continue;
        }
        if let Some(key) = item.strip_suffix(':') {
            section.push((indent, key.to_string()));
        } else if let Some((key, rest)) = item.split_once(':') {
            if rest.trim().is_empty() {
                section.push((indent, key.to_string()));
            }
        }
    }
    assert!(
        modules.iter().any(|m| m == "bin/node-updater/") && data.iter().any(|d| d == "data/"),
        "unexpected bucky_project.yaml layout"
    );
    (modules, data)
}

fn seeds(rootfs: &Path, relative: &str, programs: &[String], out: &mut Vec<String>) {
    let path = rootfs.join(relative.trim_end_matches('/'));
    let covered = |rel: &str| {
        programs
            .iter()
            .any(|p| rel == p.trim_end_matches('/') || rel.starts_with(p.as_str()))
    };
    if path.is_file() {
        if !covered(relative) {
            out.push(relative.to_string());
        }
    } else if path.is_dir() {
        let mut names: Vec<_> = fs::read_dir(&path)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n != "__pycache__")
            .collect();
        names.sort();
        for name in names {
            let rel = format!("{}/{name}", relative.trim_end_matches('/'));
            if !covered(&rel) && !covered(&format!("{rel}/")) {
                seeds(rootfs, &rel, programs, out);
            }
        }
    }
}

fn write_project_paths(out: &Path) {
    println!("cargo:rerun-if-changed=../../bucky_project.yaml");
    let (modules, data) = project_paths(&fs::read_to_string("../../bucky_project.yaml").unwrap());
    let rootfs = Path::new("../../rootfs");
    let mut files = Vec::new();
    for d in &data {
        if !d.starts_with("logs") {
            seeds(rootfs, d, &modules, &mut files);
        }
    }
    let mut code = format!(
        "pub const PROGRAM_PATHS: &[&str] = &{modules:?};\npub const INSTALL_SEED_DIRS: &[&str] = &{:?};\npub const INSTALL_SEEDS: &[(&str, &[u8])] = &[\n",
        data.iter().filter(|d| d.ends_with('/')).collect::<Vec<_>>()
    );
    for f in files {
        let source = rootfs.join(&f).canonicalize().unwrap();
        println!("cargo:rerun-if-changed={}", source.display());
        code += &format!("    ({f:?}, include_bytes!({:?})),\n", source.display().to_string());
    }
    code += "];\n";
    fs::write(out.join("project_paths.rs"), code).unwrap();
}

fn main() {
    println!("cargo:rerun-if-changed=readers.toml");
    let reg: Registry = toml::from_str(&fs::read_to_string("readers.toml").unwrap()).unwrap();
    let commit = |revision: &str| {
        revision.len() == 40
            && revision
                .bytes()
                .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
    };
    assert!(
        commit(&reg.review.commit) && reg.audited_sources.values().all(|r| commit(r)),
        "reviewed repositories need full commit IDs"
    );
    assert!(
        reg.review.changed.date.is_some()
            && reg.review.changed.date <= reg.review.date.date
            && !reg.review.conclusion.trim().is_empty(),
        "the review needs its date, the date of the last change and a conclusion"
    );
    let cargo: toml::Table = toml::from_str(&fs::read_to_string("Cargo.toml").unwrap()).unwrap();
    // A clean workspace resolves the branch dependencies again. Report a new
    // dependency revision even when the format owners have no in-repo changes.
    println!("cargo:rerun-if-changed=../../Cargo.lock");
    let lock: toml::Table =
        toml::from_str(&fs::read_to_string("../../Cargo.lock").unwrap()).unwrap();
    let mut source_revisions = BTreeMap::new();
    for (repo, audited) in &reg.audited_sources {
        let url = format!("git+https://github.com/buckyos/{repo}.git");
        let revisions: BTreeSet<_> = lock["package"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|package| package.get("source")?.as_str())
            .filter_map(|source| source.split_once('#'))
            .filter(|(location, _)| location.split('?').next() == Some(url.as_str()))
            .map(|(_, revision)| revision)
            .collect();
        if revisions.len() != 1 || !revisions.contains(audited.as_str()) {
            println!("cargo:warning=Review Desktop reader formats for {repo}, audited {audited}, resolved git revisions {revisions:?}");
        }
        source_revisions.insert(repo, revisions);
    }
    let out = env::var_os("OUT_DIR").unwrap();
    write_project_paths(Path::new(&out));
    fs::write(
        Path::new(&out).join("format_sources.json"),
        serde_json::to_vec(&source_revisions).unwrap(),
    )
    .unwrap();
    fs::write(
        Path::new(&out).join("review.json"),
        serde_json::to_vec(&serde_json::json!({
            "commit": reg.review.commit,
            "date": reg.review.date.to_string(),
            "changed": reg.review.changed.to_string(),
        }))
        .unwrap(),
    )
    .unwrap();
    let mut schemas = std::collections::BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut owned: Vec<String> = Vec::new();
    let mut code =
        String::from("fn run_registered(ctx: &mut Context<'_>) -> Result<(), Failure> {\n");
    let mut conversions = String::from(
        "pub fn run_conversions(ctx: &mut crate::backup::convert::Convert<'_>) -> anyhow::Result<()> {\n",
    );
    for r in reg.reader {
        assert!(
            !r.owner.is_empty()
                && !r.schema.is_empty()
                && !r.areas.is_empty()
                && !r.audit.is_empty()
        );
        assert!(
            r.depends.iter().all(|d| seen.contains(d)),
            "{} has unknown, cyclic or unordered dependencies",
            r.id
        );
        assert!(seen.insert(r.id.clone()), "duplicate reader {}", r.id);
        assert!(
            r.library == "node_updater"
                || cargo["dependencies"]
                    .as_table()
                    .unwrap()
                    .contains_key(&r.library),
            "unlinked reader library {}",
            r.library
        );
        schemas.insert(r.id.clone(), r.schema);
        for a in r.areas {
            assert!(
                !owned.iter().any(|b| registry_paths::overlaps(&a, b)),
                "duplicate ownership: {a}"
            );
            owned.push(a);
        }
        for p in r.audit {
            if let Some((repo, source)) = p.split_once(':') {
                assert!(
                    reg.audited_sources.contains_key(repo),
                    "undeclared format source {repo}"
                );
                assert!(source.starts_with("src/") && !source.contains(".."));
                continue;
            }
            let path = Path::new("../..").join(p);
            assert!(path.is_file(), "missing audit source {}", path.display());
            println!("cargo:rerun-if-changed={}", path.display());
        }
        assert!(r
            .rust
            .split("::")
            .all(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_lowercase() || c == b'_')));
        code += &format!("ctx.run({:?}, {})?;\n", r.id, r.rust);
        if let Some(convert) = &r.convert {
            assert!(
                convert.split("::").all(|s| !s.is_empty()
                    && s.bytes().all(|c| c.is_ascii_lowercase() || c == b'_')),
                "invalid conversion path for {}",
                r.id
            );
            conversions += &format!("ctx.run({:?}, crate::backup::convert::{convert})?;\n", r.id);
        }
    }
    conversions += "Ok(())\n}\n";
    fs::write(
        Path::new(&env::var_os("OUT_DIR").unwrap()).join("schemas.json"),
        serde_json::to_vec(&schemas).unwrap(),
    )
    .unwrap();
    code += "Ok(())\n}\n";
    code += &conversions;
    fs::write(
        Path::new(&env::var_os("OUT_DIR").unwrap()).join("readers.rs"),
        code,
    )
    .unwrap();
}
