use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let apps_dir = manifest_dir.join("model_apps").join("apps");
    println!("cargo:rerun-if-changed={}", manifest_dir.join("model_apps").display());
    let mut entries = Vec::new();
    if let Ok(dir) = fs::read_dir(&apps_dir) {
        for entry in dir {
            let file = entry.expect("model_apps entry").path();
            let name = file.file_name().unwrap().to_string_lossy().to_string();
            if name.ends_with(".model_app.json") {
                entries.push(format!("apps/{name}"));
            }
        }
    }
    entries.sort();
    let mut generated = String::from("pub(crate) const PREINSTALLED_MODEL_APPS: &[(&str, &[u8])] = &[\n");
    for relative in entries {
        generated.push_str(&format!(
            "    ({relative:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/model_apps/{relative}\"))),\n"
        ));
    }
    generated.push_str("];\n");
    let output = Path::new(&env::var("OUT_DIR").expect("out dir")).join("model_apps.rs");
    fs::write(output, generated).expect("write model_apps manifest");
}
