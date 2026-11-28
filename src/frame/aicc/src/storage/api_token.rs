//! AICC API Tokens (doc/aicc/aicc_user_policy.md §8): one row per token,
//! keeping only the sha256 of its secret.

use super::*;
use buckyos_api::ApiTokenKind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ApiTokenRecord {
    pub token_id: String,
    pub kind: ApiTokenKind,
    pub group_id: Option<String>,
    pub owner_user_id: Option<String>,
    pub name: String,
    /// Lowercase hex sha256 of the secret part of the key.
    pub secret_hash: String,
    pub created_by: String,
    pub created_at_ms: i64,
    pub expires_at_ms: Option<i64>,
    pub revoked_at_ms: Option<i64>,
    pub last_used_at_ms: Option<i64>,
}

fn token_from_row(row: &AnyRow) -> StorageResult<ApiTokenRecord> {
    let kind: String = row.try_get("kind")?;
    Ok(ApiTokenRecord {
        token_id: row.try_get("token_id")?,
        kind: ApiTokenKind::parse(&kind)
            .ok_or_else(|| StorageError::InvalidRecord(format!("unknown API token kind {kind}")))?,
        group_id: row.try_get("group_id")?,
        owner_user_id: row.try_get("owner_user_id")?,
        name: row.try_get("name")?,
        secret_hash: row.try_get("secret_hash")?,
        created_by: row.try_get("created_by")?,
        created_at_ms: row.try_get("created_at_ms")?,
        expires_at_ms: row.try_get("expires_at_ms")?,
        revoked_at_ms: row.try_get("revoked_at_ms")?,
        last_used_at_ms: row.try_get("last_used_at_ms")?,
    })
}

impl AiccStorage {
    pub(crate) async fn insert_api_token(&self, record: &ApiTokenRecord) -> StorageResult<()> {
        let sql = self.sql(
            "INSERT INTO aicc_api_token
             (token_id,kind,group_id,owner_user_id,name,secret_hash,created_by,created_at_ms,
              expires_at_ms,revoked_at_ms,last_used_at_ms)
             VALUES (?,?,?,?,?,?,?,?,?,NULL,NULL)",
        );
        sqlx::query(&sql)
            .bind(&record.token_id)
            .bind(record.kind.as_str())
            .bind(record.group_id.as_deref())
            .bind(record.owner_user_id.as_deref())
            .bind(&record.name)
            .bind(&record.secret_hash)
            .bind(&record.created_by)
            .bind(record.created_at_ms)
            .bind(record.expires_at_ms)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn api_token(&self, token_id: &str) -> StorageResult<Option<ApiTokenRecord>> {
        let sql = self.sql("SELECT * FROM aicc_api_token WHERE token_id=?");
        sqlx::query(&sql)
            .bind(token_id)
            .fetch_optional(&self.pool)
            .await?
            .as_ref()
            .map(token_from_row)
            .transpose()
    }

    /// Every token, oldest first.
    pub(crate) async fn api_tokens(&self) -> StorageResult<Vec<ApiTokenRecord>> {
        sqlx::query("SELECT * FROM aicc_api_token ORDER BY created_at_ms, token_id")
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(token_from_row)
            .collect()
    }

    /// Marks the token revoked (once); the row as stored afterwards.
    pub(crate) async fn revoke_api_token(
        &self,
        token_id: &str,
        now_ms: i64,
    ) -> StorageResult<Option<ApiTokenRecord>> {
        let sql = self.sql(
            "UPDATE aicc_api_token SET revoked_at_ms=? WHERE token_id=? AND revoked_at_ms IS NULL",
        );
        sqlx::query(&sql)
            .bind(now_ms)
            .bind(token_id)
            .execute(&self.pool)
            .await?;
        self.api_token(token_id).await
    }

    pub(crate) async fn touch_api_token(&self, token_id: &str, now_ms: i64) -> StorageResult<()> {
        let sql = self.sql("UPDATE aicc_api_token SET last_used_at_ms=? WHERE token_id=?");
        sqlx::query(&sql)
            .bind(now_ms)
            .bind(token_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn tokens_round_trip_and_revoke_once() {
        let dir = tempfile::tempdir().unwrap();
        let connection = format!("sqlite://{}?mode=rwc", dir.path().join("aicc.db").display());
        let storage = AiccStorage::open(&connection, RdbBackend::Sqlite).await.unwrap();
        let record = ApiTokenRecord {
            token_id: "0123456789abcdef".into(),
            kind: ApiTokenKind::Group,
            group_id: Some("peers".into()),
            owner_user_id: None,
            name: "zone-a".into(),
            secret_hash: "00".repeat(32),
            created_by: "admin".into(),
            created_at_ms: 10,
            expires_at_ms: Some(1_000),
            revoked_at_ms: None,
            last_used_at_ms: None,
        };
        storage.insert_api_token(&record).await.unwrap();
        assert_eq!(storage.api_token("0123456789abcdef").await.unwrap(), Some(record.clone()));
        assert!(storage.insert_api_token(&record).await.is_err());
        storage.touch_api_token("0123456789abcdef", 20).await.unwrap();
        let revoked = storage.revoke_api_token("0123456789abcdef", 30).await.unwrap().unwrap();
        assert_eq!((revoked.revoked_at_ms, revoked.last_used_at_ms), (Some(30), Some(20)));
        let again = storage.revoke_api_token("0123456789abcdef", 40).await.unwrap().unwrap();
        assert_eq!(again.revoked_at_ms, Some(30));
        assert_eq!(storage.api_tokens().await.unwrap().len(), 1);
        assert_eq!(storage.api_token("ffffffffffffffff").await.unwrap(), None);
    }
}
