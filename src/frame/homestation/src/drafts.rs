//! Drafts and scheduled publishing (P4, P5). A draft is the composer's input, possibly
//! incomplete, kept in the user's `settings` as `draft:<id>`. Every object it references stays
//! bound in the user's `published` bucket at `drafts/<id>/<n>` while the draft exists, so it
//! outlives the 7-day `scratch` binding of the upload. A scheduled draft is published by the
//! delivery loop with the draft's own publish key once its time has come.

use crate::db::{get_setting, set_setting};
use crate::error::{bad, HsError, HsResult};
use crate::objects::{bucket_err, get_object};
use crate::protocol::*;
use crate::publish::{ContentInput, PublishInput, PublishTaskRow, Schedule, TaskSource};
use crate::{new_id, now_ms, Station};
use buckyos_api::HOMESTATION_BUCKET_PUBLISHED;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const DRAFT_PREFIX: &str = "draft:";
/// Published this much after the planned time counts as late (`delayed`).
const LATE_MS: i64 = 60_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub id: String,
    /// `post` or `article`.
    pub mode: String,
    pub input: Value,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_at: Option<i64>,
    /// `draft`, `scheduled` or `failed`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The intent key it publishes with: the same key never makes a second post.
    pub publish_key: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftInput {
    pub mode: String,
    #[serde(default)]
    pub input: Value,
    #[serde(default)]
    pub schedule_at: Option<i64>,
}

fn load(conn: &crate::db::Conn, id: &str) -> HsResult<Option<Draft>> {
    Ok(get_setting(conn, &format!("{DRAFT_PREFIX}{id}"))?.and_then(|v| serde_json::from_str(&v).ok()))
}

fn store(conn: &crate::db::Conn, draft: &Draft) -> HsResult<()> {
    set_setting(conn, &format!("{DRAFT_PREFIX}{}", draft.id), &serde_json::to_string(draft)?)
}

fn all(conn: &crate::db::Conn) -> HsResult<Vec<Draft>> {
    let mut stmt = conn.prepare("SELECT value FROM settings WHERE owner=?1 AND key LIKE 'draft:%'")?;
    let rows = stmt.query_map(params![conn.owner], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows.iter().filter_map(|v| serde_json::from_str(v).ok()).collect())
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// What can be checked of an incomplete input: sizes, and that what it references was registered.
fn check_partial(conn: &crate::db::Conn, content: &ContentInput, input: &Value) -> HsResult<()> {
    if content.text.trim().chars().count() > crate::publish::MAX_TEXT_CHARS {
        return Err(bad("homestation.validation.textTooLong"));
    }
    if content.attachments.len() > FEED_MAX_MEDIA_PARTS {
        return Err(bad("homestation.validation.tooManyAttachments"));
    }
    if let Some(article) = &content.article {
        if article.title.chars().count() > 120 || article.summary.chars().count() > 280 {
            return Err(bad("homestation.validation.articleTitle"));
        }
        if article.markdown.chars().count() > crate::publish::MAX_ARTICLE_CHARS {
            return Err(bad("homestation.validation.articleTooLong"));
        }
        if article.images.len() > crate::publish::MAX_ARTICLE_IMAGES {
            return Err(bad("homestation.validation.tooManyAttachments"));
        }
    }
    crate::publish::validate_tag_input(&content.tags)?;
    crate::publish::validate_mention_input(&content.mentions)?;
    if let Some(status) = crate::publish::user_status_of(&content.user_status) {
        validate_feed_user_status(&status).map_err(|_| bad("homestation.validation.statusTooLong"))?;
    }
    if let Some(audience) = input.get("audience").filter(|a| !a.is_null()) {
        let audience: crate::audience::AudienceSpec = serde_json::from_value(audience.clone()).map_err(|e| bad(format!("draft audience: {e}")))?;
        audience.validate().map_err(bad)?;
    }
    for id in content.objects() {
        let registered = get_object(conn, &id)?.is_some_and(|o| matches!(o.obj_type.as_str(), OBJ_TYPE_FILE | OBJ_TYPE_DIR));
        if !registered {
            return Err(HsError::Unavailable("attachment_not_registered".into()));
        }
    }
    Ok(())
}

impl Station {
    /// `drafts.save`: a new draft without `id`. Setting `scheduleAt` needs a complete input.
    pub async fn save_draft(&self, id: Option<String>, draft: DraftInput) -> HsResult<Draft> {
        if draft.mode != "post" && draft.mode != "article" {
            return Err(bad("draft mode is post or article"));
        }
        let content: ContentInput = serde_json::from_value(draft.input.clone()).map_err(|e| bad(format!("draft input: {e}")))?;
        let input = draft.input.clone();
        let content2 = content.clone();
        self.db.call(move |c| check_partial(c, &content2, &input)).await?;
        if draft.schedule_at.is_some() {
            self.check_complete(&draft.input).await?;
        }
        if let Some(id) = &id {
            if !valid_id(id) {
                return Err(bad("invalid draft id"));
            }
        }
        let lookup = id.clone();
        let existing = match lookup {
            Some(id) => Some(self.db.call(move |c| load(c, &id)).await?.ok_or_else(|| HsError::NotFound("homestation.drafts.notFound".into()))?),
            None => None,
        };
        let now = now_ms();
        let id = id.unwrap_or_else(|| new_id("d"));
        let record = Draft {
            id: id.clone(),
            mode: draft.mode,
            input: draft.input,
            created_at: existing.as_ref().map_or(now, |d| d.created_at),
            updated_at: now,
            schedule_at: draft.schedule_at,
            state: if draft.schedule_at.is_some() { "scheduled".into() } else { "draft".into() },
            error: None,
            publish_key: existing.map_or_else(|| format!("draft-{id}"), |d| d.publish_key),
        };
        self.bind_draft(&id, &content.objects()).await?;
        let saved = record.clone();
        self.db.call(move |c| store(c, &saved)).await?;
        self.bump(&["drafts"]);
        self.wake.delivery.notify_one();
        Ok(record)
    }

    /// A draft input that would publish as it is.
    async fn check_complete(&self, input: &Value) -> HsResult<PublishInput> {
        let input: PublishInput = serde_json::from_value(input.clone()).map_err(|e| bad(format!("draft input: {e}")))?;
        self.check_publish_input(&input).await?;
        Ok(input)
    }

    pub async fn list_drafts(&self) -> HsResult<Vec<Draft>> {
        let mut drafts = self.db.call(|c| all(c)).await?;
        drafts.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
        Ok(drafts)
    }

    pub async fn get_draft(&self, id: &str) -> HsResult<Option<Draft>> {
        let id = id.to_string();
        self.db.call(move |c| load(c, &id)).await
    }

    pub async fn delete_draft(&self, id: &str) -> HsResult<()> {
        if !valid_id(id) {
            return Err(bad("invalid draft id"));
        }
        let key = format!("{DRAFT_PREFIX}{id}");
        self.db.call(move |c| Ok(c.execute("DELETE FROM settings WHERE key=?1 AND owner=?2", params![key, c.owner])?)).await?;
        self.bind_draft(id, &[]).await?;
        self.bump(&["drafts"]);
        Ok(())
    }

    /// `drafts.publish` and the scheduled run: publishes with the draft's own key; the draft
    /// goes once the post is out, a failure stays on the draft.
    pub async fn publish_draft(&self, id: &str, schedule: Option<Schedule>) -> HsResult<PublishTaskRow> {
        let draft = self.get_draft(id).await?.ok_or_else(|| HsError::NotFound("homestation.drafts.notFound".into()))?;
        let input = match self.check_complete(&draft.input).await {
            Ok(input) => input,
            Err(e) => {
                self.fail_draft(&draft, e.message()).await?;
                return Err(e);
            }
        };
        let row = self.run_task(&draft.publish_key, TaskSource::Input(input), schedule).await?;
        match row.stage.as_str() {
            "published" => self.delete_draft(id).await?,
            "failed" => self.fail_draft(&draft, row.error.as_deref().unwrap_or("publish failed")).await?,
            _ => {}
        }
        Ok(row)
    }

    /// Marks the draft failed, unless it is gone (published meanwhile).
    async fn fail_draft(&self, draft: &Draft, error: &str) -> HsResult<()> {
        let (id, error) = (draft.id.clone(), error.to_string());
        self.db
            .call(move |c| {
                if let Some(mut failed) = load(c, &id)? {
                    failed.state = "failed".into();
                    failed.error = Some(error);
                    store(c, &failed)?;
                }
                Ok(())
            })
            .await?;
        self.bump(&["drafts"]);
        Ok(())
    }

    /// Scheduled drafts whose time has come, published now with `iat` = now. Missed while the
    /// station was down they go out right after start, marked `delayed`.
    pub async fn publish_due_drafts(&self) -> HsResult<usize> {
        let now = now_ms();
        let due: Vec<Draft> = self
            .db
            .call(move |c| Ok(all(c)?.into_iter().filter(|d| d.state == "scheduled" && d.schedule_at.is_some_and(|at| at <= now)).collect()))
            .await?;
        let mut published = 0;
        for draft in due {
            let scheduled_at = draft.schedule_at.unwrap_or(now);
            let schedule = Schedule { scheduled_at, delayed: now_ms() - scheduled_at > LATE_MS };
            let error = match self.publish_draft(&draft.id, Some(schedule)).await {
                Ok(row) if row.stage == "published" => {
                    published += 1;
                    continue;
                }
                Ok(row) if row.stage == "failed" => row.error.unwrap_or_else(|| "publish failed".into()),
                Ok(_) => {
                    let error = "publishing did not finish".to_string();
                    self.fail_draft(&draft, &error).await?;
                    error
                }
                Err(e) => e.message().to_string(),
            };
            let title = draft.input.get("text").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map(|t| t.chars().take(60).collect::<String>());
            let message = match title {
                Some(t) => format!("“{t}”: {error}"),
                None => error,
            };
            let query = buckyos_api::notify_query(&[("draft", &draft.id)]);
            self.notify_event(&self.notice_text("draft_failed", &[]).await, &message, &format!("draft-failed:{}:{scheduled_at}", draft.id),
                Some("home.draft.failed"), format!("/homestation?{query}")).await;
        }
        Ok(published)
    }

    /// When the next scheduled draft is due, for the delivery loop's wait.
    pub async fn next_draft_due(&self) -> Option<i64> {
        self.db.call(|c| Ok(all(c)?.into_iter().filter(|d| d.state == "scheduled").filter_map(|d| d.schedule_at).min())).await.ok().flatten()
    }

    /// Binds the draft's objects at `drafts/<id>/<n>` in `published`; what it no longer references goes.
    async fn bind_draft(&self, id: &str, objects: &[String]) -> HsResult<()> {
        let bucket = self.bucket(HOMESTATION_BUCKET_PUBLISHED)?;
        let prefix = format!("drafts/{id}/");
        let wanted: Vec<(String, String)> = objects.iter().enumerate().map(|(n, obj)| (format!("{prefix}{n}"), normalize_obj_id(obj))).collect();
        let client = self.store.buckets().await?;
        for key in self.bound_keys(&bucket, &prefix).await? {
            if !wanted.iter().any(|(k, _)| k == &key) {
                client.delete(&bucket, &key, None).await.map_err(bucket_err)?;
            }
        }
        for (key, obj) in &wanted {
            self.store.bind(&bucket, key, obj, None).await?;
        }
        Ok(())
    }
}
