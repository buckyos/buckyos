use serde::{Deserialize, Serialize};
use std::fs::{self, Metadata};
use std::io;
use std::path::Path;

pub const COMPLETED_INSTALL_FILE: &str = "etc/.last-buckyos-install.json";

/// What a user is told when data on disk predates the first official release (ver0).
pub const PRE_RELEASE_DATA_HINT: &str = "Incompatible data: it was written by a pre-release build of BuckyOS. Uninstall BuckyOS completely, including its data, then install the official release.";

/// The error for persisted data in a format ver0 does not read.
pub fn pre_release_data(area: impl std::fmt::Display, found: impl std::fmt::Display, expected: impl std::fmt::Display) -> String {
    format!("{area}: found {found}, expected {expected}. {PRE_RELEASE_DATA_HINT}")
}

/// Decodes `raw`, a JSON object whose string field `schema` must be `schema`; anything else is [`pre_release_data`].
pub fn decode_marked_json<T: serde::de::DeserializeOwned>(area: impl std::fmt::Display, raw: &str, schema: &str) -> Result<T, String> {
    let unreadable = |found: String| pre_release_data(&area, found, schema);
    let value: serde_json::Value = serde_json::from_str(raw).map_err(|e| unreadable(format!("invalid JSON ({e})")))?;
    match value.get("schema").and_then(serde_json::Value::as_str) {
        Some(found) if found == schema => {}
        Some(found) => return Err(unreadable(format!("schema '{found}'"))),
        None => return Err(unreadable("no schema".to_string())),
    }
    serde_json::from_value(value).map_err(|e| unreadable(format!("an unknown layout ({e})")))
}

#[derive(Debug, Deserialize, Serialize)]
enum Schema {
    #[serde(rename = "buckyos.completed_install.v1")]
    V1,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CompletedInstall {
    schema: Schema,
    pub target_build: String,
    pub runtime_build: String,
    pub completed_at: u64,
}

impl CompletedInstall {
    pub fn new(completed_at: u64) -> Self {
        Self {
            schema: Schema::V1,
            target_build: target_build().to_owned(),
            runtime_build: runtime_build().to_owned(),
            completed_at,
        }
    }
}

/// Installation packages identify a build by version and build date. The runtime
/// also displays optional branch, commit and channel details.
fn package_build(version: &str) -> Option<&str> {
    let (base, date) = version.split_once("+build")?;
    let digits = date.bytes().take_while(u8::is_ascii_digit).count();
    (!base.is_empty() && digits > 0).then(|| &version[..version.len() - date.len() + digits])
}

pub fn target_build() -> &'static str {
    package_build(runtime_build()).expect("BuckyOS build version")
}

pub fn runtime_build() -> &'static str {
    let (version, _) = buckyos_kit::get_version()
        .rsplit_once(" (")
        .expect("BuckyOS release channel");
    version
}

pub(crate) fn is_link(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

/// Returns None until an installer has published a completion receipt at this root.
pub fn read(root: &Path) -> io::Result<Option<CompletedInstall>> {
    let path = root.join(COMPLETED_INSTALL_FILE);
    for dir in [root, path.parent().unwrap()] {
        match fs::symlink_metadata(dir) {
            Ok(meta) if meta.is_dir() && !is_link(&meta) => {}
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid install directory {}", dir.display()),
                ))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        }
    }
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = match options.open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.is_file() || is_link(&meta) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a regular install receipt",
        ));
    }
    let receipt: CompletedInstall = serde_json::from_reader(file)?;
    if package_build(&receipt.runtime_build) != Some(receipt.target_build.as_str())
        || receipt.runtime_build.chars().any(char::is_whitespace)
        || receipt.completed_at == 0
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid completed install build or timestamp",
        ));
    }
    Ok(Some(receipt))
}

#[cfg(test)]
mod marked_settings_tests {
    use super::PRE_RELEASE_DATA_HINT;
    use crate::*;

    fn written_by_this_build_and_nothing_else<T: serde::Serialize + Default>(parse: impl Fn(&str) -> std::result::Result<T, String>, schema: &str) {
        let written = serde_json::to_value(T::default()).unwrap();
        assert_eq!(written["schema"], schema);
        assert!(parse(&written.to_string()).is_ok(), "{schema}");
        let mut unmarked = written.clone();
        unmarked.as_object_mut().unwrap().remove("schema");
        let mut older = written.clone();
        older["schema"] = serde_json::json!("buckyos.settings.v0");
        let mut unknown = written.clone();
        unknown["retired"] = serde_json::json!(true);
        for old in [unmarked, older, unknown, serde_json::json!("not an object")] {
            let error = parse(&old.to_string()).err().unwrap_or_else(|| panic!("{schema} read {old}"));
            assert!(error.contains(PRE_RELEASE_DATA_HINT), "{error}");
        }
    }

    #[test]
    fn service_settings_read_only_in_the_layout_this_build_writes() {
        written_by_this_build_and_nothing_else(AiWorkspaceSettings::parse, AIWORKSPACE_SETTINGS_SCHEMA);
        written_by_this_build_and_nothing_else(NfsServerSettings::parse, NFS_SERVER_SETTINGS_SCHEMA);
        written_by_this_build_and_nothing_else(HomeStationSettings::parse, HOMESTATION_SETTINGS_SCHEMA);
        written_by_this_build_and_nothing_else(MsgCenterSettings::parse, MSG_CENTER_SETTINGS_SCHEMA);
        written_by_this_build_and_nothing_else(ZoneGatewaySettings::parse, ZONE_GATEWAY_SETTINGS_SCHEMA);
        written_by_this_build_and_nothing_else(LocalModelsSettings::parse, LOCAL_MODELS_SETTINGS_SCHEMA);
        written_by_this_build_and_nothing_else(|raw| ModelRuntimeSettings::parse("ood1", raw), MODEL_RUNTIME_SETTINGS_SCHEMA);
    }

    #[test]
    fn nested_settings_refuse_fields_they_do_not_know() {
        let mut aiworkspace = serde_json::to_value(AiWorkspaceSettings::default()).unwrap();
        aiworkspace["wish"]["retired"] = serde_json::json!(true);
        assert!(AiWorkspaceSettings::parse(&aiworkspace.to_string()).unwrap_err().contains(PRE_RELEASE_DATA_HINT));
        let msg_center = serde_json::json!({
            "schema": MSG_CENTER_SETTINGS_SCHEMA,
            "telegram_tunnel": {"enabled": true, "bindings": [{"owner_did": "did:bns:alice", "bot_token": "t", "chat_id": 1}]},
        });
        assert!(MsgCenterSettings::parse(&msg_center.to_string()).unwrap_err().contains(PRE_RELEASE_DATA_HINT));
        let mut local_models = serde_json::to_value(LocalModelsSettings::default()).unwrap();
        local_models["models"]["qwen"] = serde_json::json!({"engine": "llama.cpp", "pinned": true});
        assert!(LocalModelsSettings::parse(&local_models.to_string()).unwrap_err().contains(PRE_RELEASE_DATA_HINT));
    }
}
