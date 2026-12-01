//! Personal voices (notepads/aicc-audio-tts-personal-voice-todo.md): one row
//! per issued `voice_ref`. The voice itself lives on the device; the row binds
//! the reference to its owner, the model and the device that extracted it.

use super::*;

pub(super) const VOICE_SCHEMA: &str = include_str!("voice.sql");

/// Where a voice is in its life. Only `Active` voices are usable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VoiceState {
    /// Being registered: not yet published, and removed if registration fails.
    Pending,
    Active,
    /// Deleted by its owner; the device has not yet confirmed the removal.
    Revoked,
    /// Deleted and removed from the device. Kept so the reference is never reused.
    Deleted,
}

impl VoiceState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Active => "active",
            Self::Revoked => "revoked",
            Self::Deleted => "deleted",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "pending" => Self::Pending,
            "active" => Self::Active,
            "revoked" => Self::Revoked,
            "deleted" => Self::Deleted,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VoiceRecord {
    pub voice_ref: String,
    pub tenant_id: String,
    pub user_id: String,
    pub name: Option<String>,
    pub exact_model: String,
    pub provider_instance_name: String,
    pub provider_model_id: String,
    pub model_driver_id: String,
    /// The model version the voice features belong to.
    pub origin_model_id: String,
    /// `scheme://host:port` of the device that holds the voice.
    pub device_origin: String,
    /// The name the device stores the voice under.
    pub backend_voice: String,
    pub state: VoiceState,
    pub created_at_ms: i64,
    pub revoked_at_ms: Option<i64>,
}

fn voice_from_row(row: &AnyRow) -> StorageResult<VoiceRecord> {
    let state: String = row.try_get("state")?;
    Ok(VoiceRecord {
        voice_ref: row.try_get("voice_ref")?,
        tenant_id: row.try_get("tenant_id")?,
        user_id: row.try_get("user_id")?,
        name: row.try_get("name")?,
        exact_model: row.try_get("exact_model")?,
        provider_instance_name: row.try_get("provider_instance_name")?,
        provider_model_id: row.try_get("provider_model_id")?,
        model_driver_id: row.try_get("model_driver_id")?,
        origin_model_id: row.try_get("origin_model_id")?,
        device_origin: row.try_get("device_origin")?,
        backend_voice: row.try_get("backend_voice")?,
        state: VoiceState::parse(&state)
            .ok_or_else(|| StorageError::InvalidRecord(format!("unknown voice state {state}")))?,
        created_at_ms: row.try_get("created_at_ms")?,
        revoked_at_ms: row.try_get("revoked_at_ms")?,
    })
}

impl AiccStorage {
    /// Records a registration about to start. Fails if the reference or the
    /// device-side name was ever used.
    pub(crate) async fn insert_pending_voice(&self, record: &VoiceRecord) -> StorageResult<()> {
        let sql = self.sql(
            "INSERT INTO aicc_voice
             (voice_ref,tenant_id,user_id,name,exact_model,provider_instance_name,provider_model_id,
              model_driver_id,origin_model_id,device_origin,backend_voice,state,created_at_ms,revoked_at_ms)
             VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,NULL)",
        );
        sqlx::query(&sql)
            .bind(&record.voice_ref)
            .bind(&record.tenant_id)
            .bind(&record.user_id)
            .bind(record.name.as_deref())
            .bind(&record.exact_model)
            .bind(&record.provider_instance_name)
            .bind(&record.provider_model_id)
            .bind(&record.model_driver_id)
            .bind(&record.origin_model_id)
            .bind(&record.device_origin)
            .bind(&record.backend_voice)
            .bind(VoiceState::Pending.as_str())
            .bind(record.created_at_ms)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Publishes a registered voice. `false` if it is no longer pending.
    pub(crate) async fn activate_voice(&self, voice_ref: &str) -> StorageResult<bool> {
        let sql = self.sql("UPDATE aicc_voice SET state=? WHERE voice_ref=? AND state=?");
        let result = sqlx::query(&sql)
            .bind(VoiceState::Active.as_str())
            .bind(voice_ref)
            .bind(VoiceState::Pending.as_str())
            .execute(&self.pool)
            .await?;
        Ok(result.rows_affected() == 1)
    }

    /// Drops a registration that never completed and whose device copy is gone.
    pub(crate) async fn remove_pending_voice(&self, voice_ref: &str) -> StorageResult<()> {
        let sql = self.sql("DELETE FROM aicc_voice WHERE voice_ref=? AND state=?");
        sqlx::query(&sql)
            .bind(voice_ref)
            .bind(VoiceState::Pending.as_str())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn voice(&self, voice_ref: &str) -> StorageResult<Option<VoiceRecord>> {
        let sql = self.sql("SELECT * FROM aicc_voice WHERE voice_ref=?");
        sqlx::query(&sql)
            .bind(voice_ref)
            .fetch_optional(&self.pool)
            .await?
            .as_ref()
            .map(voice_from_row)
            .transpose()
    }

    /// The owner's usable voices, oldest first.
    pub(crate) async fn active_voices(
        &self,
        tenant_id: &str,
        user_id: &str,
    ) -> StorageResult<Vec<VoiceRecord>> {
        let sql = self.sql(
            "SELECT * FROM aicc_voice WHERE tenant_id=? AND user_id=? AND state=?
             ORDER BY created_at_ms, voice_ref",
        );
        sqlx::query(&sql)
            .bind(tenant_id)
            .bind(user_id)
            .bind(VoiceState::Active.as_str())
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(voice_from_row)
            .collect()
    }

    /// The owner revokes the voice: from here on the reference never works
    /// again. Returns the row afterwards, or `None` when it is not the
    /// caller's (or was never published).
    pub(crate) async fn revoke_voice(
        &self,
        voice_ref: &str,
        tenant_id: &str,
        user_id: &str,
        now_ms: i64,
    ) -> StorageResult<Option<VoiceRecord>> {
        let sql = self.sql(
            "UPDATE aicc_voice SET state=?, revoked_at_ms=?
             WHERE voice_ref=? AND tenant_id=? AND user_id=? AND state=?",
        );
        sqlx::query(&sql)
            .bind(VoiceState::Revoked.as_str())
            .bind(now_ms)
            .bind(voice_ref)
            .bind(tenant_id)
            .bind(user_id)
            .bind(VoiceState::Active.as_str())
            .execute(&self.pool)
            .await?;
        Ok(self.voice(voice_ref).await?.filter(|record| {
            record.tenant_id == tenant_id
                && record.user_id == user_id
                && record.state != VoiceState::Pending
        }))
    }

    /// The device confirmed the voice is gone.
    pub(crate) async fn mark_voice_device_cleared(&self, voice_ref: &str) -> StorageResult<()> {
        let sql = self.sql("UPDATE aicc_voice SET state=? WHERE voice_ref=? AND state=?");
        sqlx::query(&sql)
            .bind(VoiceState::Deleted.as_str())
            .bind(voice_ref)
            .bind(VoiceState::Revoked.as_str())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Voices whose device copy still has to be removed: revoked ones, and
    /// registrations that stopped before `pending_before_ms`.
    pub(crate) async fn voices_to_clean(
        &self,
        pending_before_ms: i64,
    ) -> StorageResult<Vec<VoiceRecord>> {
        let sql = self.sql(
            "SELECT * FROM aicc_voice WHERE state=? OR (state=? AND created_at_ms<?)
             ORDER BY created_at_ms, voice_ref",
        );
        sqlx::query(&sql)
            .bind(VoiceState::Revoked.as_str())
            .bind(VoiceState::Pending.as_str())
            .bind(pending_before_ms)
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(voice_from_row)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(voice_ref: &str, backend: &str) -> VoiceRecord {
        VoiceRecord {
            voice_ref: voice_ref.into(),
            tenant_id: "alice".into(),
            user_id: "alice".into(),
            name: Some("Me".into()),
            exact_model: "qwen3-tts@local".into(),
            provider_instance_name: "local".into(),
            provider_model_id: "qwen3-tts".into(),
            model_driver_id: "qwen".into(),
            origin_model_id: "qwen3-tts-12hz-1.7b-base".into(),
            device_origin: "http://127.0.0.1:8091".into(),
            backend_voice: backend.into(),
            state: VoiceState::Pending,
            created_at_ms: 10,
            revoked_at_ms: None,
        }
    }

    #[tokio::test]
    async fn a_voice_is_published_revoked_once_and_kept_as_a_tombstone() {
        let dir = tempfile::tempdir().unwrap();
        let connection = format!("sqlite://{}?mode=rwc", dir.path().join("aicc.db").display());
        let storage = AiccStorage::open(&connection, RdbBackend::Sqlite)
            .await
            .unwrap();
        let voice = record("vref_a", "aicc_a");
        storage.insert_pending_voice(&voice).await.unwrap();
        // Not usable, not listed, not revocable while pending.
        assert!(storage
            .active_voices("alice", "alice")
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            storage
                .revoke_voice("vref_a", "alice", "alice", 20)
                .await
                .unwrap(),
            None
        );
        // The device-side name and the reference are never reused.
        assert!(storage
            .insert_pending_voice(&record("vref_b", "aicc_a"))
            .await
            .is_err());
        assert!(storage
            .insert_pending_voice(&record("vref_a", "aicc_b"))
            .await
            .is_err());

        assert!(storage.activate_voice("vref_a").await.unwrap());
        assert!(!storage.activate_voice("vref_a").await.unwrap());
        assert_eq!(
            storage.active_voices("alice", "alice").await.unwrap().len(),
            1
        );
        // Someone else cannot revoke it.
        assert_eq!(
            storage
                .revoke_voice("vref_a", "bob", "bob", 20)
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            storage.voice("vref_a").await.unwrap().unwrap().state,
            VoiceState::Active
        );

        let revoked = storage
            .revoke_voice("vref_a", "alice", "alice", 30)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(revoked.state, VoiceState::Revoked);
        assert_eq!(revoked.revoked_at_ms, Some(30));
        assert!(storage
            .active_voices("alice", "alice")
            .await
            .unwrap()
            .is_empty());
        assert_eq!(storage.voices_to_clean(0).await.unwrap().len(), 1);
        storage.mark_voice_device_cleared("vref_a").await.unwrap();
        assert!(storage.voices_to_clean(0).await.unwrap().is_empty());
        // Deleting again answers with the tombstone and never reactivates it.
        let again = storage
            .revoke_voice("vref_a", "alice", "alice", 40)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(again.state, VoiceState::Deleted);
        assert_eq!(again.revoked_at_ms, Some(30));
        assert!(!storage.activate_voice("vref_a").await.unwrap());
    }

    #[tokio::test]
    async fn an_unfinished_registration_is_cleaned_and_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let connection = format!("sqlite://{}?mode=rwc", dir.path().join("aicc.db").display());
        let storage = AiccStorage::open(&connection, RdbBackend::Sqlite)
            .await
            .unwrap();
        storage
            .insert_pending_voice(&record("vref_a", "aicc_a"))
            .await
            .unwrap();
        assert!(storage.voices_to_clean(10).await.unwrap().is_empty());
        assert_eq!(storage.voices_to_clean(11).await.unwrap().len(), 1);
        storage.remove_pending_voice("vref_a").await.unwrap();
        assert_eq!(storage.voice("vref_a").await.unwrap(), None);
    }
}
