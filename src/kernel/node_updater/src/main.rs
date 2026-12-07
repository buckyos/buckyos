mod backup;
mod preflight;
mod readers;
mod transaction;
#[cfg(windows)]
mod windows_permissions;

use anyhow::{ensure, Context, Result};
use buckyos_api::completed_install::{target_build, CompletedInstall, COMPLETED_INSTALL_FILE};
use clap::{Parser, ValueEnum};
use serde::Serialize;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Mode {
    Interactive,
    Silent,
}

#[derive(Parser)]
#[command(
    about = "Check, migrate, back up and restore local BuckyOS Desktop stores",
    after_help = "--version prints the target build. --identity prints its platform, SDK floor, and reader schemas as JSON."
)]
enum Command {
    Preflight(Args),
    Migrate(Args),
    /// Record that the installed service payload completed installation successfully.
    RecordInstall {
        #[arg(long)]
        root: PathBuf,
        #[arg(long)]
        target_build: String,
    },
    /// The node's state, owner and unfinished operations.
    Status(Common),
    /// Copy the node's data into a new backup directory under --dest.
    Export(ExportArgs),
    /// Read a backup and tell whether this node can restore it.
    Inspect(InspectArgs),
    /// Restore a backup into this empty node.
    Import(ImportArgs),
    /// Return this node to a newly installed, unactivated state.
    Reset(ResetArgs),
    /// Request every published address a backup lists, after a restore.
    Verify(VerifyArgs),
}

#[derive(clap::Args)]
struct Common {
    #[arg(long)]
    root: PathBuf,
    /// Defaults to $BUCKYOS_SECURITY_ROOT, then <root>/security.
    #[arg(long)]
    security_root: Option<PathBuf>,
    /// Defaults to the edition in <root>/etc/product.json.
    #[arg(long)]
    profile: Option<String>,
    #[arg(long)]
    result: PathBuf,
}

#[derive(clap::Args)]
struct ExportArgs {
    #[command(flatten)]
    common: Common,
    #[arg(long)]
    dest: PathBuf,
    #[arg(long, default_value = "full", value_parser = ["full"])]
    level: String,
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    stop: bool,
    #[arg(long)]
    leave_stopped: bool,
    #[arg(long)]
    exported_by: Option<String>,
    #[arg(long)]
    no_validate: bool,
}

#[derive(clap::Args)]
struct InspectArgs {
    #[arg(long)]
    backup: PathBuf,
    #[arg(long)]
    root: Option<PathBuf>,
    #[arg(long)]
    security_root: Option<PathBuf>,
    #[arg(long)]
    profile: Option<String>,
    #[arg(long)]
    deep: bool,
    #[arg(long)]
    result: PathBuf,
}

#[derive(clap::Args)]
struct ImportArgs {
    #[command(flatten)]
    common: Common,
    #[arg(long)]
    backup: PathBuf,
    #[arg(long, required_unless_present = "skip_owner_check")]
    owner_proof: Option<PathBuf>,
    #[arg(long, conflicts_with = "owner_proof")]
    skip_owner_check: bool,
    /// The device document signed again by the owner, when inspect returns `device_doc`.
    #[arg(long)]
    device_doc: Option<PathBuf>,
    #[arg(long)]
    stop: bool,
    #[arg(long)]
    start_after: bool,
    #[arg(long)]
    mode: Mode,
}

#[derive(clap::Args)]
struct ResetArgs {
    #[command(flatten)]
    common: Common,
    #[arg(long)]
    identity_backup: Option<PathBuf>,
    #[arg(long)]
    stop: bool,
    #[arg(long)]
    start_after: bool,
    #[arg(long)]
    mode: Mode,
    #[arg(long)]
    yes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Via {
    Local,
    Public,
}

#[derive(clap::Args)]
struct VerifyArgs {
    #[arg(long)]
    backup: PathBuf,
    #[arg(long)]
    via: Via,
    #[arg(long)]
    root: Option<PathBuf>,
    /// An extra root certificate (PEM) to trust, for a Zone under a test CA.
    #[arg(long)]
    ca: Option<PathBuf>,
    #[arg(long, default_value_t = 300)]
    wait_secs: u64,
    #[arg(long)]
    result: PathBuf,
}

#[derive(clap::Args)]
struct Args {
    #[arg(long)]
    root: PathBuf,
    #[arg(long)]
    target_build: String,
    #[arg(long)]
    mode: Mode,
    #[arg(long)]
    profile: String,
    #[arg(long)]
    security_root: PathBuf,
    #[arg(long)]
    result: PathBuf,
}

#[derive(Serialize)]
struct Report {
    status: &'static str,
    target_build: &'static str,
    phase: &'static str,
    recovery: &'static str,
    module: String,
    area: String,
    reason: String,
    source_build: Option<String>,
    changed_areas: usize,
    /// With `unsupported_schema` on an installed node: what its user has to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    advice: Option<Advice>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    incompatible_apps: Vec<String>,
    #[serde(flatten)]
    extra: serde_json::Map<String, serde_json::Value>,
}

impl Report {
    fn new() -> Self {
        Self {
            status: "migration_failed",
            target_build: target_build(),
            phase: "validate",
            recovery: "unchanged",
            module: "node-updater".into(),
            area: String::new(),
            reason: String::new(),
            source_build: None,
            changed_areas: 0,
            advice: None,
            incompatible_apps: Vec::new(),
            extra: serde_json::Map::new(),
        }
    }
}

/// ver0 is the first official release and converts nothing: data it cannot read
/// was written either before it or by a later BuckyOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Advice {
    UninstallPreRelease,
    UpgradeBuckyos,
}

impl Advice {
    fn of(root: &Path, source_build: Option<&str>) -> Self {
        let installed = buckyos_api::completed_install::read(root)
            .ok()
            .flatten()
            .map(|receipt| receipt.target_build);
        if newer_build(installed.as_deref()) {
            Self::UpgradeBuckyos
        } else {
            Self::of_build(source_build)
        }
    }

    fn of_build(source_build: Option<&str>) -> Self {
        if newer_build(source_build) {
            Self::UpgradeBuckyos
        } else {
            Self::UninstallPreRelease
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::UninstallPreRelease => buckyos_api::completed_install::PRE_RELEASE_DATA_HINT,
            Self::UpgradeBuckyos => {
                "This data was written by a newer BuckyOS. Install that version or a later one."
            }
        }
    }
}

fn build_number(build: &str) -> Option<(Vec<u64>, u64)> {
    let (version, rest) = build.split_once('+').unwrap_or((build, ""));
    let v = version
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<Vec<u64>>>()?;
    let digits = rest.trim_start_matches("build");
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    let b = digits[..end].parse().unwrap_or(0);
    Some((v, b))
}

/// Whether `build` names a later build than this updater's own.
fn newer_build(build: Option<&str>) -> bool {
    match (build.and_then(build_number), build_number(target_build())) {
        (Some(source), Some(local)) => source > local,
        _ => false,
    }
}

// Resolve explicitly supplied roots, including a security directory that hasn't
// been created yet. All discovered descendants must stay inside these roots.
fn absolute_root(path: &Path) -> Result<PathBuf> {
    ensure!(
        path.is_absolute(),
        "root must be absolute: {}",
        path.display()
    );
    ensure!(
        !path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir)),
        "unexpected '..' in root"
    );
    for existing in path.ancestors() {
        if transaction::metadata(existing)?.is_some() {
            let canonical = existing.canonicalize()?;
            let remaining = path.strip_prefix(existing)?;
            // Joining an empty path can append a separator. A database must
            // retain its filename so a suffix such as "-wal" stays on the file.
            return Ok(if remaining.as_os_str().is_empty() {
                canonical
            } else {
                canonical.join(remaining)
            });
        }
    }
    anyhow::bail!("cannot resolve {}", path.display())
}

fn run(args: &Args, migrate: bool, report: &mut Report) -> Result<()> {
    // Until we know whether an earlier migrate was interrupted, keep services stopped.
    if migrate {
        report.recovery = "incomplete";
    }
    ensure!(
        args.target_build == target_build(),
        "target package {} requires a different updater ({} supplied)",
        args.target_build,
        target_build()
    );
    ensure!(
        matches!(args.profile.as_str(), "full" | "lite"),
        "unknown Desktop edition {}",
        args.profile
    );
    let root = absolute_root(&args.root)?;
    // An installer commonly inherits paths such as /var/... on macOS. Resolve
    // system aliases above the installation, while retaining checks on its own
    // security directory and any explicitly supplied external leaf.
    if let Ok(relative) = args.security_root.strip_prefix(&args.root) {
        transaction::validate_path(&root.join(relative))?;
    } else if let Some(parent) = args.security_root.parent() {
        let leaf = args
            .security_root
            .file_name()
            .context("invalid external security directory")?;
        transaction::validate_path(&absolute_root(parent)?.join(leaf))?;
    }
    let security = absolute_root(&args.security_root)?;
    ensure!(
        !root.starts_with(&security),
        "security directory cannot contain the installation root"
    );
    // The shared identity functions resolve these once per process.
    std::env::set_var("BUCKYOS_ROOT", &root);
    std::env::set_var("BUCKYOS_SECURITY_ROOT", &security);
    if migrate {
        report.area = root.display().to_string();
        report.phase = "recover";
        let store = transaction::Store::open(&root, &security)?;
        store.recover(target_build())?;
        report.recovery = "unchanged";
        report.phase = "prepare";
        let work = store.work()?;
        let prepared = readers::prepare(&root, &security, work.path()).map_err(|e| {
            report.module = e.module;
            report.area = e.area;
            if e.unsupported {
                report.status = "unsupported_schema";
                report.advice = Some(Advice::of(&root, e.source_build.as_deref()));
            }
            report.source_build = e.source_build;
            anyhow::anyhow!(e.reason)
        })?;
        report.source_build = prepared.source_build;
        let changes = prepared.changes;
        report.phase = "apply";
        store
            .apply(&changes, work.path(), target_build())
            .map_err(|e| {
                if let Some(area) = e.cause.downcast_ref::<transaction::DataArea>() {
                    report.area = area.0.display().to_string();
                    if let Some(owner) = prepared.owners.get(&area.0) {
                        report.module = owner.to_string();
                    }
                }
                report.recovery = e.recovery;
                e.cause
            })?;
        report.changed_areas = changes.len();
        report.recovery = "committed";
    } else {
        report.phase = "preflight";
        report.module = "app-loader".into();
        report.area = "installed AppDocs".into();
        report.incompatible_apps = preflight::installed_conflicts(&root)?;
        preflight::decide(&report.incompatible_apps, args.mode, preflight::ask)?;
    }
    report.status = "success";
    Ok(())
}

fn record_install(root: &Path, expected: &str) -> Result<()> {
    ensure!(
        expected == target_build(),
        "installed updater {} does not match target {expected}",
        target_build()
    );
    let meta = std::fs::symlink_metadata(root)?;
    ensure!(
        meta.is_dir() && !meta.is_symlink(),
        "expected an installed root directory"
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "reparse point at {}",
            root.display()
        );
    }
    let path = absolute_root(root)?.join(COMPLETED_INSTALL_FILE);
    transaction::validate_path(&path)?;
    if let Some(meta) = transaction::metadata(&path)? {
        ensure!(
            meta.is_file(),
            "expected a regular install receipt at {}",
            path.display()
        );
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    ensure!(now > 0, "invalid installation timestamp");
    transaction::write_install_receipt(&path, &CompletedInstall::new(now))
        .with_context(|| format!("record completed installation at {}", path.display()))
}

fn layout(root: &Path, security: Option<&Path>, profile: Option<&str>) -> Result<backup::scope::Layout> {
    if let Some(p) = profile {
        ensure!(matches!(p, "full" | "lite"), "unknown Desktop edition {p}");
    }
    let root = absolute_root(root)?;
    let security = match security {
        Some(s) => s.to_path_buf(),
        None => std::env::var_os("BUCKYOS_SECURITY_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| root.join("security")),
    };
    let security = absolute_root(&security)?;
    ensure!(
        !root.starts_with(&security),
        "security directory cannot contain the installation root"
    );
    std::env::set_var("BUCKYOS_ROOT", &root);
    std::env::set_var("BUCKYOS_SECURITY_ROOT", &security);
    backup::scope::Layout::new(root, security)
}

fn common(c: &Common) -> Result<backup::scope::Layout> {
    layout(&c.root, c.security_root.as_deref(), c.profile.as_deref())
}

fn run_backup(command: &Command, report: &mut Report, ui: &backup::Ui) -> Result<()> {
    report.module = "node-updater".into();
    report.recovery = "unchanged";
    match command {
        Command::Status(c) => backup::status::run(&common(c)?, report),
        Command::Export(a) => backup::export::run(
            &common(&a.common)?,
            &backup::export::Args {
                dest: a.dest.clone(),
                level: backup::Level::Full,
                dry_run: a.dry_run,
                stop: a.stop,
                leave_stopped: a.leave_stopped,
                exported_by: a.exported_by.clone(),
                no_validate: a.no_validate,
            },
            report,
            ui,
        ),
        Command::Inspect(a) => {
            let layout = match &a.root {
                Some(root) => Some(layout(root, a.security_root.as_deref(), a.profile.as_deref())?),
                None => None,
            };
            backup::inspect::run(
                &backup::inspect::Args {
                    backup: absolute_root(&a.backup)?,
                    layout,
                    deep: a.deep,
                },
                report,
                ui,
            )
        }
        Command::Import(a) => backup::import::run(
            &common(&a.common)?,
            &backup::import::Args {
                backup: absolute_root(&a.backup)?,
                owner_proof: a.owner_proof.clone(),
                device_doc: a.device_doc.clone(),
                skip_owner_check: a.skip_owner_check,
                stop: a.stop,
                start_after: a.start_after,
            },
            report,
            ui,
        ),
        Command::Reset(a) => backup::reset::run(
            &common(&a.common)?,
            &backup::reset::Args {
                identity_backup: a.identity_backup.clone(),
                stop: a.stop,
                start_after: a.start_after,
                interactive: a.mode == Mode::Interactive,
                yes: a.yes,
            },
            report,
            ui,
        ),
        Command::Verify(a) => backup::verify::run(
            &backup::verify::Args {
                backup: absolute_root(&a.backup)?,
                local: a.via == Via::Local,
                ca: a.ca.clone(),
                wait_secs: a.wait_secs,
            },
            report,
            ui,
        ),
        _ => unreachable!(),
    }
}

fn result_path(command: &Command) -> Option<&Path> {
    Some(match command {
        Command::Status(c) => &c.result,
        Command::Export(a) => &a.common.result,
        Command::Inspect(a) => &a.result,
        Command::Import(a) => &a.common.result,
        Command::Reset(a) => &a.common.result,
        Command::Verify(a) => &a.result,
        _ => return None,
    })
}

fn main() -> ExitCode {
    let flags: Vec<_> = std::env::args_os().skip(1).collect();
    if flags.len() == 1 && flags[0] == "--version" {
        println!("{}", target_build());
        return ExitCode::SUCCESS;
    }
    if flags.len() == 1 && flags[0] == "--identity" {
        if let Err(reason) = buckyos_api::check_app_sdk(None, buckyos_api::MINIMUM_APP_SDK) {
            eprintln!("Invalid release SDK floor: {reason}");
            return ExitCode::FAILURE;
        }
        let schemas: serde_json::Value =
            serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/schemas.json")))
                .expect("built reader registry");
        let sources: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("OUT_DIR"),
            "/format_sources.json"
        )))
        .expect("linked format sources");
        let review: serde_json::Value =
            serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/review.json")))
                .expect("reviewed registry");
        let arch = match std::env::consts::ARCH {
            "aarch64" => "arm64",
            "x86_64" => "amd64",
            a => a,
        };
        println!(
            "{}",
            json!({"target_build": target_build(), "platform": format!("{arch}-{}", std::env::consts::OS), "minimum_app_sdk": buckyos_api::MINIMUM_APP_SDK, "schemas": schemas, "format_sources": sources, "review": review})
        );
        return ExitCode::SUCCESS;
    }
    let command = Command::parse();
    if let Some(result) = result_path(&command) {
        let result = &std::path::absolute(result).unwrap_or_else(|_| result.to_path_buf());
        let cancellable = matches!(command, Command::Export(_) | Command::Import(_));
        let ui = backup::Ui::new(cancellable);
        let mut report = Report::new();
        report.status = "success";
        if let Err(err) = run_backup(&command, &mut report, &ui) {
            match err.downcast_ref::<backup::Refusal>() {
                Some(refusal) => {
                    report.status = refusal.status;
                    report.extra.extend(refusal.extra.clone());
                }
                None => report.status = "migration_failed",
            }
            report.reason = format!("{err:#}");
            eprintln!("{}: {}", report.status, report.reason);
            if report.status == "unsupported_schema" {
                // A backup carries the build that made it; local data carries its own.
                let source = report.source_build.clone().or_else(|| {
                    report.extra.get("backup")?["source"]["build"].as_str().map(String::from)
                });
                let advice = Advice::of_build(source.as_deref());
                eprintln!("{}", advice.hint());
                report.advice = Some(advice);
            }
        }
        report.phase = ui.last_phase();
        if let Err(err) = transaction::write_json(result, &report)
            .with_context(|| format!("write result {}", result.display()))
        {
            eprintln!("{err:#}");
            return ExitCode::FAILURE;
        }
        return if report.status == "success" {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let (args, migrate) = match command {
        Command::Migrate(args) => (args, true),
        Command::Preflight(args) => (args, false),
        Command::RecordInstall { root, target_build } => {
            if let Err(err) = record_install(&root, &target_build) {
                eprintln!("record-install: {err:#}");
                return ExitCode::FAILURE;
            }
            return ExitCode::SUCCESS;
        }
        _ => unreachable!(),
    };
    let mut report = Report::new();
    if let Err(err) = run(&args, migrate, &mut report) {
        report.reason = format!("{err:#}");
        eprintln!("{} ({}): {}", report.phase, report.area, report.reason);
        if let Some(advice) = report.advice {
            eprintln!("{}", advice.hint());
        }
    }
    if let Err(err) = transaction::write_json(&args.result, &report)
        .with_context(|| format!("write result {}", args.result.display()))
    {
        eprintln!("{err:#}");
        return ExitCode::FAILURE;
    }
    if report.status == "success" {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::build_number;

    #[test]
    fn a_ci_build_number_is_compared_by_its_date() {
        let ci = build_number("0.7.0+build261105.main.e6a07ed77176").unwrap();
        assert_eq!(ci, (vec![0, 7, 0], 261105));
        assert!(ci < build_number("0.7.0+build261210").unwrap());
        assert!(build_number("0.7.0+build261220.main.0123abcd").unwrap() > build_number("0.7.0+build261210").unwrap());
    }
}
