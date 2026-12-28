//! Private user settings (Feed Preferences, Topics, collectors, profile).

use crate::audience::AudienceSpec;
use crate::db::{get_setting, set_setting, Conn};
use crate::error::{HsError, HsResult};
use crate::Station;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MuteRule {
    Person { did: String, name: String },
    Group {
        #[serde(rename = "groupId")]
        group_id: String,
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterRule {
    pub id: String,
    pub enabled: bool,
    /// `ai_full` / `ai_assisted` / `low_quality`; all must hold.
    pub conditions: Vec<String>,
    pub accept_inferred: bool,
    pub min_confidence: f64,
    /// `show` / `hide` when the condition is unknown (not classified).
    pub unknown: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Topic {
    pub id: String,
    pub name: String,
    pub tags: Vec<String>,
    pub subscribed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CollectorRef {
    pub did: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Profile {
    pub name: String,
    pub bio: String,
    #[serde(default)]
    pub featured: Vec<String>,
}

/// Which version of the BuckyOS HomeStation publishing agreement the user accepted (L3).
/// The UI asks before publishing; the service does not refuse without it (Agents publish too).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TermsAcceptance {
    pub version: u32,
    pub accepted_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UserSettings {
    // 待确认（TODO §13）：正文、评论、转发的默认受众，临时为公开
    pub default_audience: AudienceSpec,
    pub like_notice_shown: bool,
    pub mute_rules: Vec<MuteRule>,
    pub filter_rules: Vec<FilterRule>,
    pub topics: Vec<Topic>,
    /// Preset, replaceable collectors (§14.3): submission targets and cold-start sources.
    pub collectors: Vec<CollectorRef>,
    pub comments_open: bool,
    pub profile: Profile,
    /// `latest` or `last_position` (§9.2).
    pub reading_start: String,
    pub terms: Option<TermsAcceptance>,
    /// AI Threads (`th-…`), each with its own reading list.
    pub threads: Vec<crate::rules::Thread>,
    /// Reading rules: mechanical conditions (plus an optional scan) putting Inbox objects in a list.
    pub rules: Vec<crate::rules::ListRule>,
    /// A quote-forward of a capture may carry its full text (K11), space in `published` permitting.
    pub forward_full_text: bool,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            default_audience: AudienceSpec::Public,
            like_notice_shown: false,
            mute_rules: Vec::new(),
            filter_rules: vec![
                FilterRule {
                    id: "rule-ai-full".into(),
                    enabled: true,
                    conditions: vec!["ai_full".into()],
                    accept_inferred: true,
                    min_confidence: 0.8,
                    unknown: "show".into(),
                },
                FilterRule {
                    id: "rule-ai-assisted-low".into(),
                    enabled: false,
                    conditions: vec!["ai_assisted".into(), "low_quality".into()],
                    accept_inferred: true,
                    min_confidence: 0.6,
                    unknown: "show".into(),
                },
            ],
            topics: Vec::new(),
            collectors: Vec::new(),
            comments_open: true,
            profile: Profile::default(),
            reading_start: "latest".into(),
            terms: None,
            threads: Vec::new(),
            rules: Vec::new(),
            forward_full_text: true,
        }
    }
}

const KEY: &str = "user_settings";

pub fn load(conn: &Conn) -> HsResult<UserSettings> {
    Ok(match get_setting(conn, KEY)? {
        Some(value) => serde_json::from_str(&value).map_err(|e| {
            HsError::Internal(buckyos_api::completed_install::pre_release_data(
                "HomeStation user settings",
                e,
                "the current settings format",
            ))
        })?,
        None => UserSettings::default(),
    })
}

pub fn save(conn: &Conn, settings: &UserSettings) -> HsResult<()> {
    set_setting(conn, KEY, &serde_json::to_string(settings)?)
}

impl Station {
    pub async fn settings(&self) -> HsResult<UserSettings> {
        self.db.call(|c| load(c)).await
    }

    pub async fn update_settings(&self, f: impl FnOnce(&mut UserSettings) + Send + 'static) -> HsResult<UserSettings> {
        let result = self
            .db
            .call(move |c| {
                let mut settings = load(c)?;
                f(&mut settings);
                save(c, &settings)?;
                Ok(settings)
            })
            .await?;
        self.bump(&["prefs"]);
        Ok(result)
    }

    /// Read, change and save the settings at once; nothing is saved when `f` fails.
    pub async fn edit_settings<T: Send + 'static>(&self, f: impl FnOnce(&mut UserSettings) -> HsResult<T> + Send + 'static) -> HsResult<T> {
        let result = self
            .db
            .call(move |c| {
                let tx = c.transaction()?;
                let mut settings = load(&tx)?;
                let out = f(&mut settings)?;
                save(&tx, &settings)?;
                tx.commit()?;
                Ok(out)
            })
            .await?;
        self.bump(&["prefs"]);
        Ok(result)
    }

    pub async fn profile_name(&self) -> String {
        match self.settings().await {
            Ok(s) if !s.profile.name.is_empty() => s.profile.name,
            _ => self.cfg.owner_name.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_settings_are_refused_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::db::Db::open(&dir.path().join("homestation-main.db")).unwrap().for_owner("alice");
        let stored = r#"{"defaultAudience":"everyone"}"#;
        db.with(|c| set_setting(c, KEY, stored)).unwrap();
        let error = db.with(|c| load(c)).unwrap_err().to_string();
        assert!(error.contains(buckyos_api::completed_install::PRE_RELEASE_DATA_HINT), "{error}");
        assert_eq!(db.with(|c| get_setting(c, KEY)).unwrap().as_deref(), Some(stored));
    }
}
