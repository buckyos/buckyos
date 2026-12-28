//! The evaluator consumes the join of definitions and assignments. The original
//! subject-based API keeps a stable assignment id when its definition changes.
use super::*;
use buckyos_api::{PolicyAssignment, PolicyCatalog, PolicyDefinition};
type Tx<'a> = sqlx::Transaction<'a, Any>;

const APPLIED: &str = "SELECT a.assignment_id AS policy_id,a.source,a.subject,d.body_json,d.enabled,
    a.version,a.created_by,a.created_at_ms,a.updated_by,a.updated_at_ms FROM aicc_policy_assignment a
    JOIN aicc_policy_definition d ON d.policy_id=a.policy_id";

fn source_of(row: &AnyRow, key: &str) -> StorageResult<PolicySource> {
    let value: String = row.try_get(key)?;
    PolicySource::parse(&value).ok_or(StorageError::InvalidRecord(value))
}

fn check_version(expected: Option<u64>, actual: Option<u64>) -> Result<(), PolicyWriteError> {
    if expected == actual {
        return Ok(());
    }
    match actual {
        None => Err(PolicyWriteError::NotFound),
        Some(actual) => Err(PolicyWriteError::VersionConflict {
            expected: expected.unwrap_or(0),
            actual,
        }),
    }
}

impl AiccStorage {
    /// The default policies of a new Zone: every user type but Limited sees every
    /// Provider, present and future, for free. Written once with the schema;
    /// afterwards they are ordinary policies.
    pub(in crate::storage) async fn seed_default_policies(&self, tx: &mut Tx<'_>) -> StorageResult<()> {
        let body = serde_json::to_string(&PolicyBody {
            all_providers: Some(true),
            price_coefficient: Some(0.0),
            ..PolicyBody::default()
        })?;
        for subject in ["type:admin", "type:user"] {
            let id = new_policy_id("pol_", subject);
            sqlx::query(&self.sql("INSERT INTO aicc_policy_definition
                (policy_id,name,source,body_json,enabled,version,implicit,created_by)
                VALUES (?,?,'admin',?,1,1,1,'system')"))
                .bind(&id).bind(subject).bind(&body)
                .execute(&mut **tx).await?;
            sqlx::query(&self.sql("INSERT INTO aicc_policy_assignment
                (assignment_id,policy_id,source,subject,version,created_by,created_at_ms,updated_by,updated_at_ms)
                VALUES (?,?,'admin',?,1,'system',0,'system',0)"))
                .bind(&id).bind(&id).bind(subject)
                .execute(&mut **tx).await?;
        }
        Ok(())
    }

    pub(crate) async fn policies(&self) -> StorageResult<Vec<AiccPolicy>> {
        sqlx::query(&format!(
            "{APPLIED} ORDER BY a.created_at_ms,a.subject,a.source"
        ))
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(policy_from_row)
        .collect()
    }

    pub(crate) async fn policy(&self, assignment_id: &str) -> StorageResult<Option<AiccPolicy>> {
        sqlx::query(&self.sql(&format!("{APPLIED} WHERE a.assignment_id=?")))
            .bind(assignment_id)
            .fetch_optional(&self.pool)
            .await?
            .as_ref()
            .map(policy_from_row)
            .transpose()
    }

    pub(crate) async fn policy_catalog(&self) -> StorageResult<PolicyCatalog> {
        let rows = sqlx::query("SELECT d.*,a.subject,a.source AS assignment_source,a.version AS assignment_version
            FROM aicc_policy_definition d LEFT JOIN aicc_policy_assignment a ON a.policy_id=d.policy_id
            ORDER BY d.name,d.policy_id,a.subject,a.source").fetch_all(&self.pool).await?;
        let mut catalog = PolicyCatalog::default();
        for row in rows {
            let policy_id: String = row.try_get("policy_id")?;
            if catalog
                .definitions
                .last()
                .is_none_or(|d| d.policy_id != policy_id)
            {
                catalog.definitions.push(PolicyDefinition {
                    policy_id: policy_id.clone(),
                    name: row.try_get("name")?,
                    source: source_of(&row, "source")?,
                    body: serde_json::from_str(&row.try_get::<String, _>("body_json")?)?,
                    enabled: row.try_get::<i64, _>("enabled")? != 0,
                    version: from_i64(row.try_get("version")?)?,
                    created_by: row.try_get("created_by")?,
                    assignable: None,
                    editable: false,
                });
            }
            if let Some(subject) = row.try_get::<Option<String>, _>("subject")? {
                catalog.assignments.push(PolicyAssignment {
                    policy_id,
                    subject: PolicySubject::parse(&subject)
                        .ok_or(StorageError::InvalidRecord(subject))?,
                    source: source_of(&row, "assignment_source")?,
                    version: from_i64(row.try_get("assignment_version")?)?,
                    editable: false,
                });
            }
        }
        Ok(catalog)
    }

    pub(crate) async fn catalog_revision(&self) -> StorageResult<u64> {
        self.state_value(POLICY_REVISION_KEY).await
    }

    // Share the same write lock with the subject-based API and token issuance.
    // Reject a write if the snapshot used to validate its references changed.
    pub(in crate::storage) async fn catalog_write(
        &self,
        revision: Option<u64>,
        now: i64,
    ) -> Result<Tx<'_>, PolicyWriteError> {
        let mut tx = self.pool.begin().await?;
        let next = self.bump_state(&mut tx, POLICY_REVISION_KEY, now).await?;
        if let Some(expected) = revision {
            check_version(Some(expected), Some(next - 1))?;
        }
        Ok(tx)
    }

    async fn put_definition(
        &self,
        tx: &mut Tx<'_>,
        def: &PolicyDefinition,
        implicit: bool,
    ) -> Result<(), PolicyWriteError> {
        sqlx::query(&self.sql("INSERT INTO aicc_policy_definition
            (policy_id,name,source,body_json,enabled,version,implicit,created_by) VALUES (?,?,?,?,?,?,?,?)
            ON CONFLICT(policy_id) DO UPDATE SET name=excluded.name,body_json=excluded.body_json,
             enabled=excluded.enabled,version=excluded.version,implicit=excluded.implicit"))
            .bind(&def.policy_id).bind(&def.name).bind(def.source.as_str()).bind(serde_json::to_string(&def.body)?)
            .bind(i64::from(def.enabled)).bind(to_i64(def.version)?).bind(i64::from(implicit)).bind(&def.created_by)
            .execute(&mut **tx).await?;
        Ok(())
    }

    pub(crate) async fn save_definition(
        &self,
        def: &PolicyDefinition,
        revision: u64,
        operator: &str,
        now: i64,
    ) -> Result<(), PolicyWriteError> {
        let mut tx = self.catalog_write(Some(revision), now).await?;
        self.put_definition(&mut tx, def, false).await?;
        sqlx::query(&self.sql("UPDATE aicc_policy_assignment SET version=version+1, updated_by=?, updated_at_ms=? WHERE policy_id=?"))
            .bind(operator).bind(now).bind(&def.policy_id).execute(&mut *tx).await?;
        self.audit_tx(
            &mut tx,
            "definition",
            &def.policy_id,
            "save",
            operator,
            None,
            Some(serde_json::to_value(def)?),
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn remove_definition(
        &self,
        id: &str,
        revision: u64,
        operator: &str,
        now: i64,
    ) -> Result<(), PolicyWriteError> {
        let mut tx = self.catalog_write(Some(revision), now).await?;
        let references: i64 = sqlx::query_scalar(
            &self.sql("SELECT COUNT(*) FROM aicc_policy_assignment WHERE policy_id=?"),
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if references > 0 {
            return Err(PolicyWriteError::InUse);
        }
        sqlx::query(&self.sql("DELETE FROM aicc_policy_definition WHERE policy_id=?"))
            .bind(id)
            .execute(&mut *tx)
            .await?;
        self.audit_tx(
            &mut tx,
            "definition",
            id,
            "delete",
            operator,
            None,
            None,
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn cleanup_implicit(&self, tx: &mut Tx<'_>, id: &str) -> StorageResult<()> {
        sqlx::query(&self.sql(
            "DELETE FROM aicc_policy_definition WHERE policy_id=? AND implicit=1
            AND NOT EXISTS (SELECT 1 FROM aicc_policy_assignment WHERE policy_id=?)",
        ))
        .bind(id)
        .bind(id)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }

    pub(in crate::storage) async fn write_assignment(
        &self,
        tx: &mut Tx<'_>,
        assignment: &PolicyAssignment,
        id: &str,
        operator: &str,
        now: i64,
    ) -> Result<(), PolicyWriteError> {
        let subject = assignment.subject.to_string();
        sqlx::query(&self.sql("INSERT INTO aicc_policy_assignment
            (assignment_id,policy_id,source,subject,version,created_by,created_at_ms,updated_by,updated_at_ms)
            VALUES (?,?,?,?,?,?,?,?,?) ON CONFLICT(source,subject) DO UPDATE SET
            policy_id=excluded.policy_id,version=excluded.version,updated_by=excluded.updated_by,updated_at_ms=excluded.updated_at_ms"))
            .bind(id).bind(&assignment.policy_id).bind(assignment.source.as_str()).bind(&subject)
            .bind(to_i64(assignment.version)?).bind(operator).bind(now).bind(operator).bind(now).execute(&mut **tx).await?;
        self.audit_tx(
            tx,
            "assignment",
            id,
            "apply",
            operator,
            None,
            Some(serde_json::to_value(assignment)?),
            now,
        )
        .await?;
        Ok(())
    }

    pub(crate) async fn save_assignment(
        &self,
        assignment: &PolicyAssignment,
        revision: u64,
        operator: &str,
        now: i64,
    ) -> Result<(), PolicyWriteError> {
        let mut tx = self.catalog_write(Some(revision), now).await?;
        let existing: Option<String> =
            sqlx::query_scalar(&self.sql(
                "SELECT assignment_id FROM aicc_policy_assignment WHERE source=? AND subject=?",
            ))
            .bind(assignment.source.as_str())
            .bind(assignment.subject.to_string())
            .fetch_optional(&mut *tx)
            .await?;
        let id = existing.unwrap_or_else(|| new_policy_id("as_", &assignment.subject.to_string()));
        self.write_assignment(&mut tx, assignment, &id, operator, now)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub(in crate::storage) async fn drop_assignment(
        &self,
        tx: &mut Tx<'_>,
        id: &str,
        operator: &str,
        now: i64,
    ) -> Result<(), PolicyWriteError> {
        let row = sqlx::query(&self.sql(&format!("{APPLIED} WHERE a.assignment_id=?")))
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;
        let before = serde_json::to_value(policy_from_row(&row)?)?;
        sqlx::query(&self.sql("DELETE FROM aicc_policy_assignment WHERE assignment_id=?"))
            .bind(id)
            .execute(&mut **tx)
            .await?;
        self.audit_tx(
            tx,
            "policy",
            id,
            "delete",
            operator,
            Some(before),
            None,
            now,
        )
        .await?;
        Ok(())
    }

    pub(crate) async fn remove_assignment(
        &self,
        subject: &PolicySubject,
        source: PolicySource,
        revision: u64,
        operator: &str,
        now: i64,
    ) -> Result<(), PolicyWriteError> {
        let mut tx = self.catalog_write(Some(revision), now).await?;
        let id: String =
            sqlx::query_scalar(&self.sql(
                "SELECT assignment_id FROM aicc_policy_assignment WHERE source=? AND subject=?",
            ))
            .bind(source.as_str())
            .bind(subject.to_string())
            .fetch_one(&mut *tx)
            .await?;
        self.drop_assignment(&mut tx, &id, operator, now).await?;
        tx.commit().await?;
        Ok(())
    }

    // A legacy editor replaces just its own subject's body. Editing a shared
    // definition here would silently change the quotas of other entities.
    pub(crate) async fn upsert_policy(
        &self,
        source: PolicySource,
        subject: &PolicySubject,
        enabled: bool,
        body: &PolicyBody,
        expected_version: Option<u64>,
        revision: Option<u64>,
        operator: &str,
        now: i64,
    ) -> Result<AiccPolicy, PolicyWriteError> {
        let mut tx = self.catalog_write(revision, now).await?;
        let existing =
            sqlx::query(&self.sql(&format!("{APPLIED} WHERE a.source=? AND a.subject=?")))
                .bind(source.as_str())
                .bind(subject.to_string())
                .fetch_optional(&mut *tx)
                .await?
                .as_ref()
                .map(policy_from_row)
                .transpose()?;
        check_version(expected_version, existing.as_ref().map(|p| p.version))?;
        let id = existing
            .as_ref()
            .map(|p| p.policy_id.clone())
            .unwrap_or_else(|| new_policy_id("pol_", &subject.to_string()));
        let private_id: Option<String> = sqlx::query_scalar(&self.sql("SELECT d.policy_id FROM aicc_policy_definition d
            JOIN aicc_policy_assignment a ON a.policy_id=d.policy_id WHERE a.assignment_id=? AND d.implicit=1
            AND (SELECT COUNT(*) FROM aicc_policy_assignment b WHERE b.policy_id=d.policy_id)=1"))
            .bind(&id).fetch_optional(&mut *tx).await?;
        let def_id = match (private_id, existing.as_ref()) {
            (Some(id), _) => id,
            (None, None) => id.clone(),
            _ => new_policy_id("pol_", &id),
        };
        let version = expected_version.unwrap_or(0) + 1;
        let def = PolicyDefinition {
            policy_id: def_id.clone(),
            name: subject.to_string(),
            source,
            enabled,
            body: body.clone(),
            version,
            created_by: operator.to_owned(),
            assignable: None,
            editable: true,
        };
        self.put_definition(&mut tx, &def, true).await?;
        self.write_assignment(
            &mut tx,
            &PolicyAssignment {
                source,
                subject: subject.clone(),
                policy_id: def_id,
                version,
                editable: true,
            },
            &id,
            operator,
            now,
        )
        .await?;
        let policy = AiccPolicy {
            policy_id: id.clone(),
            source,
            subject: subject.clone(),
            enabled,
            body: body.clone(),
            version,
            created_by: existing
                .as_ref()
                .map_or_else(|| operator.to_owned(), |p| p.created_by.clone()),
            created_at_ms: existing.as_ref().map_or(now, |p| p.created_at_ms),
            updated_by: operator.to_owned(),
            updated_at_ms: now,
        };
        self.audit_tx(
            &mut tx,
            "policy",
            &id,
            if existing.is_some() {
                "update"
            } else {
                "create"
            },
            operator,
            existing.map(serde_json::to_value).transpose()?,
            Some(serde_json::to_value(&policy)?),
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(policy)
    }

    pub(crate) async fn delete_policy(
        &self,
        id: &str,
        expected_version: u64,
        operator: &str,
        now: i64,
    ) -> Result<(), PolicyWriteError> {
        let mut tx = self.catalog_write(None, now).await?;
        let version: Option<i64> = sqlx::query_scalar(
            &self.sql("SELECT version FROM aicc_policy_assignment WHERE assignment_id=?"),
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        check_version(Some(expected_version), version.map(from_i64).transpose()?)?;
        let def: String = sqlx::query_scalar(
            &self.sql("SELECT policy_id FROM aicc_policy_assignment WHERE assignment_id=?"),
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        self.drop_assignment(&mut tx, id, operator, now).await?;
        self.cleanup_implicit(&mut tx, &def).await?;
        tx.commit().await?;
        Ok(())
    }
}
