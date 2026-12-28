//! The restore acceptance list (TODO §3.11): built offline at export from the
//! services' own data, requested after a restore by `node_updater verify`.
use super::scope::Layout;
use super::*;
use buckyos_api::backup_checklist::{ChecklistItem, ChecklistSource};
use std::collections::BTreeMap;
use std::sync::Arc;

type Lister = (
    &'static str,
    fn(&Path) -> Result<Vec<PathBuf>>,
    fn(&ChecklistSource) -> Result<Vec<ChecklistItem>>,
);

fn listers() -> Vec<Lister> {
    vec![
        (
            "nfs-server",
            nfs_server::backup_checklist::checklist_databases,
            nfs_server::backup_checklist::checklist,
        ),
        (
            "homestation",
            homestation::backup_checklist::checklist_databases,
            homestation::backup_checklist::checklist,
        ),
        (
            "aiworkspace",
            aiworkspace_store::backup_checklist::checklist_databases,
            aiworkspace_store::backup_checklist::checklist,
        ),
    ]
}

/// Copy each lister's databases (with their journals) to a private directory and
/// list the published addresses. A lister that fails costs its category, not the export.
pub fn build_checklist(layout: &Layout, zone_host: &str, now: u64, warnings: &mut Vec<String>) -> Result<Vec<ChecklistItem>> {
    let copies = tempfile::tempdir()?;
    let mut items = Vec::new();
    for (name, databases, list) in listers() {
        let listed = (|| -> Result<Vec<ChecklistItem>> {
            for rel in databases(&layout.root)? {
                let from = layout.root.join(&rel);
                if !from.is_file() {
                    continue;
                }
                let to = copies.path().join(&rel);
                fs::create_dir_all(to.parent().unwrap())?;
                fs::copy(&from, &to)?;
                for ext in ["-wal", "-journal"] {
                    let mut side = from.clone().into_os_string();
                    side.push(ext);
                    let side = PathBuf::from(side);
                    if side.is_file() {
                        let mut dest = to.clone().into_os_string();
                        dest.push(ext);
                        fs::copy(&side, PathBuf::from(dest))?;
                    }
                }
            }
            list(&ChecklistSource {
                root: &layout.root,
                copies: copies.path(),
                zone_host,
                now,
            })
        })();
        match listed {
            Ok(mut found) => items.append(&mut found),
            Err(e) => warnings.push(format!("{name}: published addresses not listed: {e:#}")),
        }
    }
    Ok(items)
}

pub struct Args {
    pub backup: PathBuf,
    pub local: bool,
    pub ca: Option<PathBuf>,
    pub wait_secs: u64,
}

#[derive(Default, serde::Serialize)]
struct Category {
    total: u64,
    passed: u64,
    skipped: u64,
    failed: Vec<Value>,
}

fn host_of(url: &str) -> Option<String> {
    reqwest::Url::parse(url).ok()?.host_str().map(str::to_string)
}

fn pointer_matches(body: &[u8], json: &BTreeMap<String, Value>) -> Result<(), String> {
    if json.is_empty() {
        return Ok(());
    }
    let value: Value = serde_json::from_slice(body).map_err(|e| format!("not JSON: {e}"))?;
    for (pointer, expected) in json {
        let got = value.pointer(pointer).cloned().unwrap_or(Value::Null);
        if &got != expected {
            return Err(format!("{pointer} is {got}, expected {expected}"));
        }
    }
    Ok(())
}

async fn check(client: &reqwest::Client, item: &ChecklistItem) -> Result<(), String> {
    let response = client.get(&item.url).send().await.map_err(|e| format!("{e}"))?;
    let status = response.status().as_u16();
    let accepted = if item.expect.status.is_empty() {
        vec![200]
    } else {
        item.expect.status.clone()
    };
    if !accepted.contains(&status) {
        return Err(format!("HTTP {status}"));
    }
    let body = response.bytes().await.map_err(|e| format!("{e}"))?;
    if let (200, Some(size)) = (status, item.expect.size) {
        if body.len() as u64 != size {
            return Err(format!("{} bytes, expected {size}", body.len()));
        }
    }
    pointer_matches(&body, &item.expect.json)
}

fn client(hosts: &[String], local: bool, ca: Option<&Path>) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::limited(3));
    if local {
        let addr: std::net::SocketAddr = "127.0.0.1:443".parse()?;
        for host in hosts {
            builder = builder.resolve(host, addr);
        }
    }
    if let Some(ca) = ca {
        builder = builder.add_root_certificate(reqwest::Certificate::from_pem(&fs::read(ca)?)?);
    }
    Ok(builder.build()?)
}

pub fn run(args: &Args, report: &mut crate::Report, ui: &Ui) -> Result<()> {
    let backup = super::inspect::locate(&args.backup)?;
    let (manifest, _) = super::inspect::check_backup(&backup, false)?;
    report.extra.insert("via".into(), if args.local { "local" } else { "public" }.into());
    report.extra.insert("unavailable_here".into(), json!([]));
    let list: Value = read_json(&backup.join(CHECKLIST)).unwrap_or(json!({"items": []}));
    let items: Vec<ChecklistItem> = serde_json::from_value(list["items"].clone()).context("verify/checklist.json")?;
    let mut hosts: Vec<String> = items.iter().filter_map(|i| host_of(&i.url)).collect();
    hosts.push(manifest.zone.hostname.clone());
    hosts.sort();
    hosts.dedup();
    let client = client(&hosts, args.local, args.ca.as_deref())?;
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    // Services start one after another: request until everything answers as
    // expected or the wait is over, then keep the last answers.
    let results = runtime.block_on(async {
        ui.phase("wait");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(args.wait_secs);
        let mut out: BTreeMap<usize, Result<(), String>> = BTreeMap::new();
        let mut pending: Vec<usize> = (0..items.len()).filter(|i| items[*i].expect.available).collect();
        loop {
            ui.phase("request");
            let limit = Arc::new(tokio::sync::Semaphore::new(16));
            let mut set = tokio::task::JoinSet::new();
            for &i in &pending {
                let (client, limit, item) = (client.clone(), limit.clone(), items[i].clone());
                set.spawn(async move {
                    let _permit = limit.acquire().await;
                    (i, check(&client, &item).await)
                });
            }
            while let Some(done) = set.join_next().await {
                if let Ok((i, r)) = done {
                    out.insert(i, r);
                }
            }
            pending.retain(|i| out.get(i).is_some_and(Result::is_err));
            if pending.is_empty() || std::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        }
        out
    });
    let mut categories: BTreeMap<String, Category> = BTreeMap::new();
    for c in ["share", "public", "ndn", "homestation", "aiws"] {
        categories.insert(c.into(), Category::default());
    }
    let mut failed = 0usize;
    let mut warnings = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let name = serde_json::to_value(item.category)?.as_str().unwrap_or_default().to_string();
        let c = categories.entry(name).or_default();
        c.total += 1;
        if !item.expect.available {
            c.skipped += 1;
            continue;
        }
        match results.get(&i) {
            Some(Ok(())) => c.passed += 1,
            other => {
                let reason = match other {
                    Some(Err(r)) => r.clone(),
                    _ => "not requested".into(),
                };
                // The public cache may have been evicted before the export.
                if item.expect.note.as_deref() == Some("public cache") {
                    c.skipped += 1;
                    warnings.push(format!("{}: {reason} (public cache)", item.url));
                    continue;
                }
                failed += 1;
                c.failed.push(json!({"url": item.url, "label": item.label, "reason": reason}));
            }
        }
    }
    report.extra.insert("categories".into(), serde_json::to_value(&categories)?);
    report.extra.insert("warnings".into(), warnings.into());
    if failed > 0 {
        return Err(refuse(
            "verify_failed",
            format!("{failed} of {} published addresses are not available", items.len()),
        ));
    }
    Ok(())
}
