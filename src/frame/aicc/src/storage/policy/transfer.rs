//! Moving a user's Credit data to another Zone's AICC
//! (design/aicc/aicc_user_policy.md §5.1).
//!
//! An export page lists the user's entries, charges and usage events, each
//! table oldest first; every record names the Zone that wrote it. The
//! balance moves separately: a `transfer_out` entry takes it to zero here, a
//! `transfer_in` entry adds it there, both keyed by the caller's transfer id.
//! Imported records are history and never move a balance. A record already
//! here is kept; an imported charge is replaced by a newer copy (its usage
//! arrived late).

use super::*;
use buckyos_api::{parse_credit_micro, CreditExport, CreditExportRecord, CreditTransfer};

type Tx<'a> = sqlx::Transaction<'a, Any>;

/// The tables of an export, in page order: (table, time column, id column).
const SECTIONS: [(&str, &str, &str); 3] = [
    ("aicc_credit_entry", "created_at_ms", "entry_id"),
    ("aicc_credit_charge", "settled_at_ms", "attempt_id"),
    ("aicc_usage_event", "created_at_ms", "event_id"),
];

/// Where an export page starts: a section, and the last record returned in
/// it (none at the start of the section).
type ExportPosition = (usize, Option<(i64, String)>);

fn encode_export_cursor((section, after): &ExportPosition) -> String {
    let text = match after {
        Some((time, id)) => format!("{section}\0{time}\0{id}"),
        None => section.to_string(),
    };
    URL_SAFE_NO_PAD.encode(text)
}

fn decode_export_cursor(value: &str) -> StorageResult<ExportPosition> {
    let bytes = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| StorageError::InvalidCursor)?;
    let text = String::from_utf8(bytes).map_err(|_| StorageError::InvalidCursor)?;
    let mut parts = text.splitn(3, '\0');
    let section: usize = parts
        .next()
        .and_then(|value| value.parse().ok())
        .filter(|section| *section < SECTIONS.len())
        .ok_or(StorageError::InvalidCursor)?;
    match (parts.next(), parts.next()) {
        (None, None) => Ok((section, None)),
        (Some(time), Some(id)) if !id.is_empty() => Ok((
            section,
            Some((time.parse().map_err(|_| StorageError::InvalidCursor)?, id.to_string())),
        )),
        _ => Err(StorageError::InvalidCursor),
    }
}

/// What one `credit.import` page did.
#[derive(Debug, Default)]
pub(crate) struct CreditImportOutcome {
    pub inserted: u64,
    pub updated: u64,
    pub skipped: u64,
    pub conflicts: Vec<String>,
    /// The `transfer_in` entry, and whether it already existed.
    pub transfer: Option<(CreditEntry, bool)>,
    pub balance_micro: i64,
    pub updated_at_ms: i64,
}

impl AiccStorage {
    /// Move the whole balance of `user_id` out once per `transfer_id`: the
    /// `transfer_out` entry, or the one an earlier call with the id wrote.
    /// `None` when the balance was zero and nothing was written.
    pub(crate) async fn credit_transfer_out(
        &self,
        user_id: &str,
        transfer_id: &str,
        did: &str,
        operator: &str,
        now_ms: i64,
    ) -> Result<Option<CreditEntry>, PolicyWriteError> {
        let mut tx = self.pool.begin().await?;
        self.lock_account(&mut tx, user_id, now_ms).await?;
        let existing = self.sql("SELECT * FROM aicc_credit_entry WHERE request_id=?");
        if let Some(row) = sqlx::query(&existing)
            .bind(transfer_id)
            .fetch_optional(&mut *tx)
            .await?
        {
            let entry = entry_from_row(&row)?;
            tx.rollback().await?;
            if entry.kind != CreditEntryKind::TransferOut
                || entry.user_id != user_id
                || entry.origin_zone.is_some()
            {
                return Err(PolicyWriteError::IdempotencyConflict);
            }
            return Ok(Some(entry));
        }
        let read = self.sql("SELECT balance_micro FROM aicc_credit_account WHERE user_id=?");
        let balance: i64 = sqlx::query_scalar(&read)
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;
        if balance == 0 {
            tx.rollback().await?;
            return Ok(None);
        }
        let after = self.add_balance(&mut tx, user_id, -balance, now_ms).await?;
        let entry = CreditEntry {
            entry_id: new_policy_id("ce_", transfer_id),
            user_id: user_id.to_string(),
            kind: CreditEntryKind::TransferOut,
            amount: format_credit_micro(-balance),
            balance_after: format_credit_micro(after),
            recharge_id: Some(transfer_id.to_string()),
            external_ref: Some(serde_json::json!({ "did": did })),
            operator: operator.to_string(),
            note: None,
            created_at_ms: now_ms,
            origin_zone: None,
        };
        self.insert_entry(&mut tx, &entry, -balance, after).await?;
        self.audit_tx(
            &mut tx,
            "credit",
            user_id,
            kind_name(entry.kind),
            operator,
            None,
            Some(serde_json::json!({
                "request_id": transfer_id,
                "amount": entry.amount,
                "did": did,
            })),
            now_ms,
        )
        .await?;
        tx.commit().await?;
        Ok(Some(entry))
    }

    async fn insert_entry(
        &self,
        tx: &mut Tx<'_>,
        entry: &CreditEntry,
        amount_micro: i64,
        balance_after_micro: i64,
    ) -> StorageResult<()> {
        let insert = self.sql(
            "INSERT INTO aicc_credit_entry (entry_id,request_id,user_id,kind,amount_micro,balance_after_micro,
             external_ref_json,operator,note,created_at_ms,origin_zone) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
        );
        sqlx::query(&insert)
            .bind(&entry.entry_id)
            .bind(entry.recharge_id.as_deref().unwrap_or(&entry.entry_id))
            .bind(&entry.user_id)
            .bind(kind_name(entry.kind))
            .bind(amount_micro)
            .bind(balance_after_micro)
            .bind(entry.external_ref.as_ref().map(Value::to_string))
            .bind(&entry.operator)
            .bind(&entry.note)
            .bind(entry.created_at_ms)
            .bind(&entry.origin_zone)
            .execute(&mut **tx)
            .await?;
        Ok(())
    }

    /// One page of the user's records, each naming its origin Zone
    /// (`local_zone` for the records written here).
    pub(crate) async fn credit_export_page(
        &self,
        user_id: &str,
        local_zone: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> StorageResult<(Vec<CreditExportRecord>, Option<String>)> {
        let (mut section, mut after) = cursor
            .map(decode_export_cursor)
            .transpose()?
            .unwrap_or((0, None));
        let mut records = Vec::new();
        while section < SECTIONS.len() {
            let remaining = limit - records.len();
            if remaining == 0 {
                return Ok((records, Some(encode_export_cursor(&(section, None)))));
            }
            let (table, time, id) = SECTIONS[section];
            let mut sql = format!("SELECT * FROM {table} WHERE user_id=?");
            if after.is_some() {
                sql.push_str(&format!(" AND ({time}>? OR ({time}=? AND {id}>?))"));
            }
            sql.push_str(&format!(" ORDER BY {time},{id} LIMIT ?"));
            let sql = self.sql(&sql);
            let mut query = sqlx::query(&sql).bind(user_id);
            if let Some((after_time, after_id)) = &after {
                query = query.bind(*after_time).bind(*after_time).bind(after_id.clone());
            }
            let rows = query
                .bind((remaining + 1) as i64)
                .fetch_all(&self.pool)
                .await?;
            let more = rows.len() > remaining;
            let mut last = None;
            let mut events = Vec::new();
            for row in rows.into_iter().take(remaining) {
                last = Some((row.try_get::<i64, _>(time)?, row.try_get::<String, _>(id)?));
                match section {
                    0 => {
                        let mut entry = entry_from_row(&row)?;
                        entry.origin_zone.get_or_insert_with(|| local_zone.to_string());
                        records.push(CreditExportRecord::Entry(entry));
                    }
                    1 => {
                        let mut charge = charge_from_row(&row)?;
                        charge.origin_zone.get_or_insert_with(|| local_zone.to_string());
                        records.push(CreditExportRecord::Charge(charge));
                    }
                    _ => {
                        let mut event = usage_from_row(row)?;
                        event.origin_zone.get_or_insert_with(|| local_zone.to_string());
                        events.push(event);
                    }
                }
            }
            self.load_usage_subjects(&mut events).await?;
            records.extend(events.into_iter().map(CreditExportRecord::Usage));
            if more {
                return Ok((records, Some(encode_export_cursor(&(section, last)))));
            }
            section += 1;
            after = None;
        }
        Ok((records, None))
    }

    /// Import one export page of another Zone into `user_id`, in one
    /// transaction; the page's transfer is added once.
    pub(crate) async fn credit_import_page(
        &self,
        user_id: &str,
        local_zone: &str,
        page: &CreditExport,
        operator: &str,
        now_ms: i64,
    ) -> Result<CreditImportOutcome, PolicyWriteError> {
        let mut outcome = CreditImportOutcome::default();
        let mut tx = self.pool.begin().await?;
        self.lock_account(&mut tx, user_id, now_ms).await?;
        // A record written here comes back without an origin.
        let origin_of = |origin: &Option<String>| {
            let origin = origin.clone().unwrap_or_else(|| page.source_zone.clone());
            (origin != local_zone).then_some(origin)
        };
        for record in &page.records {
            match record {
                CreditExportRecord::Entry(entry) => {
                    let mut entry = entry.clone();
                    entry.user_id = user_id.to_string();
                    entry.origin_zone = origin_of(&entry.origin_zone);
                    self.import_entry(&mut tx, &entry, &mut outcome).await?;
                }
                CreditExportRecord::Charge(charge) => {
                    let mut charge = charge.clone();
                    charge.user_id = user_id.to_string();
                    charge.origin_zone = origin_of(&charge.origin_zone);
                    self.import_charge(&mut tx, &charge, &mut outcome).await?;
                }
                CreditExportRecord::Usage(event) => {
                    let exists = self.sql("SELECT event_id FROM aicc_usage_event WHERE event_id=?");
                    if sqlx::query(&exists)
                        .bind(&event.event_id)
                        .fetch_optional(&mut *tx)
                        .await?
                        .is_some()
                    {
                        outcome.skipped += 1;
                        continue;
                    }
                    let mut event = event.clone();
                    if event.tenant_id == page.user_id {
                        event.tenant_id = user_id.to_string();
                    }
                    event.user_id = user_id.to_string();
                    // The key deduplicated retries in the origin Zone; here it
                    // would refuse a new call that reuses it.
                    event.idempotency_key = None;
                    event.origin_zone = origin_of(&event.origin_zone);
                    event.subjects.clear();
                    if self.insert_usage(&mut tx, &event).await? {
                        outcome.inserted += 1;
                    } else {
                        outcome.conflicts.push(event.event_id);
                    }
                }
            }
        }
        if let Some(transfer) = &page.transfer {
            outcome.transfer = Some(
                self.transfer_in(&mut tx, user_id, transfer, page, operator, now_ms)
                    .await?,
            );
        }
        let read = self.sql("SELECT balance_micro,updated_at_ms FROM aicc_credit_account WHERE user_id=?");
        let row = sqlx::query(&read).bind(user_id).fetch_one(&mut *tx).await?;
        outcome.balance_micro = row.try_get("balance_micro")?;
        outcome.updated_at_ms = row.try_get("updated_at_ms")?;
        tx.commit().await?;
        Ok(outcome)
    }

    async fn import_entry(
        &self,
        tx: &mut Tx<'_>,
        entry: &CreditEntry,
        outcome: &mut CreditImportOutcome,
    ) -> Result<(), PolicyWriteError> {
        let by_id = self.sql("SELECT entry_id FROM aicc_credit_entry WHERE entry_id=?");
        if sqlx::query(&by_id)
            .bind(&entry.entry_id)
            .fetch_optional(&mut **tx)
            .await?
            .is_some()
        {
            outcome.skipped += 1;
            return Ok(());
        }
        let request_id = entry.recharge_id.as_deref().unwrap_or(&entry.entry_id);
        let by_request = self.sql("SELECT entry_id FROM aicc_credit_entry WHERE request_id=?");
        if sqlx::query(&by_request)
            .bind(request_id)
            .fetch_optional(&mut **tx)
            .await?
            .is_some()
        {
            outcome.conflicts.push(entry.entry_id.clone());
            return Ok(());
        }
        let amount = micro(&entry.amount)?;
        let balance_after = micro(&entry.balance_after)?;
        self.insert_entry(tx, entry, amount, balance_after).await?;
        outcome.inserted += 1;
        Ok(())
    }

    async fn import_charge(
        &self,
        tx: &mut Tx<'_>,
        charge: &CreditCharge,
        outcome: &mut CreditImportOutcome,
    ) -> Result<(), PolicyWriteError> {
        let amount = micro(&charge.amount)?;
        let tokens = to_i64(charge.tokens)?;
        let read = self.sql("SELECT * FROM aicc_credit_charge WHERE attempt_id=?");
        if let Some(row) = sqlx::query(&read)
            .bind(&charge.attempt_id)
            .fetch_optional(&mut **tx)
            .await?
        {
            let stored = charge_from_row(&row)?;
            if stored.origin_zone.is_none() || stored == *charge {
                outcome.skipped += 1;
                return Ok(());
            }
            let update = self.sql(
                "UPDATE aicc_credit_charge SET credit_micro=?, tokens=?, status=?, settled_at_ms=?
                 WHERE attempt_id=?",
            );
            sqlx::query(&update)
                .bind(amount)
                .bind(tokens)
                .bind(charge.status.as_str())
                .bind(charge.settled_at_ms)
                .bind(&charge.attempt_id)
                .execute(&mut **tx)
                .await?;
            outcome.updated += 1;
            return Ok(());
        }
        let insert = self.sql(
            "INSERT INTO aicc_credit_charge (attempt_id,task_id,usage_event_id,user_id,app_id,operator_id,
             provider_instance_name,exact_model,admitted_at_ms,tokens,credit_micro,status,pricing_json,
             settled_at_ms,origin_zone) VALUES (?,?,NULL,?,?,?,?,?,?,?,?,?,'null',?,?)",
        );
        sqlx::query(&insert)
            .bind(&charge.attempt_id)
            .bind(&charge.task_id)
            .bind(&charge.user_id)
            .bind(&charge.app_id)
            .bind(&charge.operator_id)
            .bind(&charge.provider_instance_name)
            .bind(&charge.exact_model)
            .bind(charge.admitted_at_ms)
            .bind(tokens)
            .bind(amount)
            .bind(charge.status.as_str())
            .bind(charge.settled_at_ms)
            .bind(&charge.origin_zone)
            .execute(&mut **tx)
            .await?;
        outcome.inserted += 1;
        Ok(())
    }

    /// Add a transfer once: its `transfer_in` entry is keyed by
    /// `<transfer_id>:in`.
    async fn transfer_in(
        &self,
        tx: &mut Tx<'_>,
        user_id: &str,
        transfer: &CreditTransfer,
        page: &CreditExport,
        operator: &str,
        now_ms: i64,
    ) -> Result<(CreditEntry, bool), PolicyWriteError> {
        let amount = micro(&transfer.amount)?;
        let request_id = format!("{}:in", transfer.transfer_id);
        let existing = self.sql("SELECT * FROM aicc_credit_entry WHERE request_id=?");
        if let Some(row) = sqlx::query(&existing)
            .bind(&request_id)
            .fetch_optional(&mut **tx)
            .await?
        {
            let entry = entry_from_row(&row)?;
            let stored: i64 = row.try_get("amount_micro")?;
            if entry.kind != CreditEntryKind::TransferIn
                || entry.user_id != user_id
                || stored != amount
            {
                return Err(PolicyWriteError::IdempotencyConflict);
            }
            return Ok((entry, true));
        }
        let after = self.add_balance(tx, user_id, amount, now_ms).await?;
        let entry = CreditEntry {
            entry_id: new_policy_id("ce_", &request_id),
            user_id: user_id.to_string(),
            kind: CreditEntryKind::TransferIn,
            amount: format_credit_micro(amount),
            balance_after: format_credit_micro(after),
            recharge_id: Some(request_id.clone()),
            external_ref: Some(serde_json::json!({
                "did": page.did,
                "from_zone": page.source_zone,
                "transfer_id": transfer.transfer_id,
            })),
            operator: operator.to_string(),
            note: None,
            created_at_ms: now_ms,
            origin_zone: None,
        };
        self.insert_entry(tx, &entry, amount, after).await?;
        self.audit_tx(
            tx,
            "credit",
            user_id,
            kind_name(entry.kind),
            operator,
            None,
            Some(serde_json::json!({
                "request_id": request_id,
                "amount": entry.amount,
                "from_zone": page.source_zone,
            })),
            now_ms,
        )
        .await?;
        Ok((entry, false))
    }
}

fn micro(value: &str) -> StorageResult<i64> {
    parse_credit_micro(value)
        .ok_or_else(|| StorageError::InvalidRecord(format!("credit amount `{value}` is invalid")))
}
