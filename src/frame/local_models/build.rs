use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// The preinstalled kinds of `model_apps/feed.layout.json`: (dir, suffix).
const KINDS: &[(&str, &str)] = &[("apps", ".model_app.json"), ("engine_packages", ".engine_package.json")];

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let feed_dir = manifest_dir.join("model_apps");
    println!("cargo:rerun-if-changed={}", feed_dir.display());
    let mut entries = Vec::new();
    for (dir, suffix) in KINDS {
        println!("cargo:rerun-if-changed={}", feed_dir.join(dir).display());
        if let Ok(files) = fs::read_dir(feed_dir.join(dir)) {
            for entry in files {
                let file = entry.expect("model_apps entry").path();
                let name = file.file_name().unwrap().to_string_lossy().to_string();
                if name.ends_with(suffix) {
                    entries.push(format!("{dir}/{name}"));
                }
            }
        }
    }
    entries.sort();
    let mut generated = String::from("pub(crate) const PREINSTALLED_FEED_FILES: &[(&str, &[u8])] = &[\n");
    for relative in entries {
        generated.push_str(&format!(
            "    ({relative:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/model_apps/{relative}\"))),\n"
        ));
    }
    generated.push_str("];\n");
    let output = Path::new(&env::var("OUT_DIR").expect("out dir")).join("model_apps.rs");
    fs::write(output, generated).expect("write model_apps manifest");
}
