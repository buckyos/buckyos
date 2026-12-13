use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use config_feed::publish::{build_folder, check_lock, sign_folder, update_lock, verify_folder};
use config_feed::{
    parse_local_test_document, system_clock, PublisherKey, PublisherTrust, TrustTable, DEFAULT_CHANNEL,
    MAX_PUBLISHER_TRUST,
};

#[derive(Parser)]
#[command(
    name = "config-feed",
    about = "Build, sign and verify config_feed publish folders"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Update feed.lock.json: new iat only for items whose content changed.
    Lock { dir: PathBuf },
    /// Check feed.lock.json against the directory without changing it.
    CheckLock { dir: PathBuf },
    /// Write items/ and an unsigned snapshot under <out>/<namespace>/; the layout's
    /// compat_version N above 1 puts the snapshot under v<N>/<channel>/.
    Build {
        dir: PathBuf,
        #[arg(long, default_value = DEFAULT_CHANNEL)]
        channel: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// Sign the unsigned snapshot of <namespace>/<channel> (compat version 1) or
    /// <namespace>/v<N>/<channel> into snapshot.jwt.
    Sign {
        feed_root: PathBuf,
        #[arg(long)]
        namespace: String,
        #[arg(long, default_value = DEFAULT_CHANNEL)]
        channel: String,
        /// Compatibility version of the stream.
        #[arg(long, default_value_t = config_feed::BASE_COMPAT_VERSION)]
        compat: u32,
        #[arg(long)]
        key: PathBuf,
        #[arg(long)]
        kid: String,
        #[arg(long)]
        publisher: String,
        #[arg(long, default_value_t = config_feed::publish::DEFAULT_EXP_DAYS)]
        exp_days: u64,
    },
    /// Verify every snapshot in a publish folder with the client rules.
    Verify {
        feed_root: PathBuf,
        /// {"publishers": [...]} (system/publisher_trust or etc/config_feed/local.json format).
        #[arg(long)]
        trust: PathBuf,
    },
    /// Generate an Ed25519 key and print the publisher entry for etc/config_feed/local.json.
    Keygen {
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        did: String,
        #[arg(long)]
        kid: String,
        #[arg(long, default_value_t = 50)]
        trust: i32,
        /// The namespace the trust is for. `*` also covers `local-models` (input of the inference engines) and
        /// `pikg` (software package signatures).
        #[arg(long, default_value = "aicc")]
        domain: String,
    },
}

fn run(cli: Cli) -> Result<(), String> {
    let now = system_clock()();
    match cli.command {
        Command::Lock { dir } => {
            let changes = update_lock(&dir, now).map_err(|e| e.to_string())?;
            if changes.is_empty() {
                println!("lock unchanged");
            }
            for key in &changes.added {
                println!("added   {key}");
            }
            for key in &changes.changed {
                println!("changed {key}");
            }
            for key in &changes.removed {
                println!("removed {key}");
            }
            Ok(())
        }
        Command::CheckLock { dir } => match check_lock(&dir) {
            Ok(()) => {
                println!("lock is up to date");
                Ok(())
            }
            Err(problems) => Err(problems.join("\n")),
        },
        Command::Build { dir, channel, out } => {
            let report = build_folder(&dir, &channel, &out).map_err(|e| e.to_string())?;
            println!(
                "{}/{} (compat version {}): {} items ({} new files), unsigned snapshot at {}",
                report.namespace,
                report.channel,
                report.compat_version,
                report.items,
                report.written,
                report.unsigned_snapshot.display()
            );
            Ok(())
        }
        Command::Sign {
            feed_root,
            namespace,
            channel,
            compat,
            key,
            kid,
            publisher,
            exp_days,
        } => {
            let key = name_lib::load_private_key(&key).map_err(|e| e.to_string())?;
            let report = sign_folder(
                &feed_root, &namespace, &channel, compat, &key, &kid, &publisher, exp_days, now,
            )
            .map_err(|e| e.to_string())?;
            println!(
                "signed {} ({} items, iat {}, exp {})",
                report.snapshot.display(),
                report.items,
                report.iat,
                report.exp
            );
            Ok(())
        }
        Command::Verify { feed_root, trust } => {
            let text = std::fs::read_to_string(&trust)
                .map_err(|e| format!("read {}: {e}", trust.display()))?;
            let doc = parse_local_test_document(&text).map_err(|e| e.to_string())?;
            let table = TrustTable::new(doc.publishers);
            for warning in table.warnings() {
                eprintln!("warning: {warning}");
            }
            let report = verify_folder(&feed_root, &table, now);
            for snapshot in &report.snapshots {
                println!(
                    "ok {}/{} publisher {} iat {} exp {}{} ({} items)",
                    snapshot.namespace,
                    config_feed::stream_path(snapshot.compat_version, &snapshot.channel),
                    snapshot.publisher,
                    snapshot.iat,
                    snapshot.exp,
                    if snapshot.expired { " EXPIRED" } else { "" },
                    snapshot.items
                );
            }
            for warning in &report.warnings {
                eprintln!("warning: {warning}");
            }
            if report.is_ok() {
                Ok(())
            } else {
                Err(report.errors.join("\n"))
            }
        }
        Command::Keygen {
            out,
            did,
            kid,
            trust,
            domain,
        } => {
            if out.exists() {
                return Err(format!("{} already exists", out.display()));
            }
            let (pem, jwk) = name_lib::generate_ed25519_key_pair();
            let entry = keygen_entry(did, kid, &domain, trust, jwk)?;
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            write_private_key(&out, &pem)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&entry).map_err(|e| e.to_string())?
            );
            eprintln!("private key written to {}", out.display());
            Ok(())
        }
    }
}

/// The publisher entry `keygen` prints: the new key, trusted `trust` for `domain` only.
fn keygen_entry(did: String, kid: String, domain: &str, trust: i32, jwk: serde_json::Value) -> Result<PublisherTrust, String> {
    if trust > MAX_PUBLISHER_TRUST {
        return Err(format!("trust must be at most {MAX_PUBLISHER_TRUST}"));
    }
    if domain.trim().is_empty() {
        return Err("domain must not be empty".to_string());
    }
    let jwk = serde_json::from_value(jwk).map_err(|e| e.to_string())?;
    let entry = PublisherTrust {
        did,
        keys: vec![PublisherKey { kid, jwk }],
        trust: [(domain.to_string(), trust)].into_iter().collect(),
    };
    entry.validate().map_err(|e| e.to_string())?;
    Ok(entry)
}

#[cfg(unix)]
fn write_private_key(path: &std::path::Path, pem: &str) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("create {}: {e}", path.display()))?;
    file.write_all(pem.as_bytes()).map_err(|e| e.to_string())
}

#[cfg(not(unix))]
fn write_private_key(path: &std::path::Path, pem: &str) -> Result<(), String> {
    std::fs::write(path, pem).map_err(|e| format!("write {}: {e}", path.display()))
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keygen_args(extra: &[&str]) -> Command {
        let mut args = vec![
            "config-feed",
            "keygen",
            "--out",
            "/tmp/unused.pem",
            "--did",
            "did:web:acme.example",
            "--kid",
            "did:web:acme.example#feed-1",
        ];
        args.extend_from_slice(extra);
        Cli::try_parse_from(args).unwrap().command
    }

    #[test]
    fn keygen_trusts_only_aicc_unless_told_otherwise() {
        let jwk = serde_json::json!({"kty": "OKP", "crv": "Ed25519", "x": "11qYAYKxCrfVS_7TyWQHOg7hcvPapiMlrwIaaPcHURo"});
        let Command::Keygen { did, kid, trust, domain, .. } = keygen_args(&[]) else { unreachable!() };
        let entry = keygen_entry(did, kid, &domain, trust, jwk.clone()).unwrap();
        assert_eq!(entry.trust.into_iter().collect::<Vec<_>>(), vec![("aicc".to_string(), 50)]);

        let Command::Keygen { did, kid, trust, domain, .. } = keygen_args(&["--domain", "local-models", "--trust", "60"]) else { unreachable!() };
        let entry = keygen_entry(did, kid, &domain, trust, jwk).unwrap();
        assert_eq!(entry.trust.into_iter().collect::<Vec<_>>(), vec![("local-models".to_string(), 60)]);
    }
}
