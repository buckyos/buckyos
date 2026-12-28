use crate::{KLogError, KResult};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KLogQueryLimits {
    pub max_scan_rows: u64,
    pub max_scan_bytes: u64,
    pub max_response_bytes: u64,
    pub timeout_ms: u64,
}

impl Default for KLogQueryLimits {
    fn default() -> Self {
        Self {
            max_scan_rows: 10_000,
            max_scan_bytes: 32 * 1024 * 1024,
            max_response_bytes: 4 * 1024 * 1024,
            timeout_ms: 1_000,
        }
    }
}

impl KLogQueryLimits {
    pub fn validate(&self) -> Result<(), String> {
        for (name, value, minimum, maximum) in [
            ("max_scan_rows", self.max_scan_rows, 1, 1_000_000),
            (
                "max_scan_bytes",
                self.max_scan_bytes,
                1024,
                512 * 1024 * 1024,
            ),
            (
                "max_response_bytes",
                self.max_response_bytes,
                1024,
                64 * 1024 * 1024,
            ),
            ("timeout_ms", self.timeout_ms, 1, 10_000),
        ] {
            if !(minimum..=maximum).contains(&value) {
                return Err(format!(
                    "storage.query.{name} must be in {minimum}..={maximum}"
                ));
            }
        }
        Ok(())
    }

    pub fn check_response<T: Serialize>(&self, value: &T) -> KResult<u64> {
        let available = self.max_response_bytes.saturating_sub(128);
        bounded_json_len(value, available, "response_bytes")
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct KLogQueryUsage {
    pub scanned_rows: u64,
    pub scanned_bytes: u64,
    pub response_item_bytes: u64,
}

pub struct KLogQueryBudget {
    limits: KLogQueryLimits,
    usage: KLogQueryUsage,
    deadline: Option<Instant>,
    cancelled: Arc<AtomicBool>,
    response_items: usize,
    response_item_limit: usize,
}

pub(crate) struct QueryCancellation(Arc<AtomicBool>);

impl Drop for QueryCancellation {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn query_budget_error(resource: &str, limit: u64) -> KLogError {
    KLogError::QueryBudgetExceeded {
        resource: resource.into(),
        limit,
    }
}

impl KLogQueryBudget {
    pub fn new(limits: KLogQueryLimits) -> Self {
        Self {
            deadline: Some(Instant::now() + Duration::from_millis(limits.timeout_ms)),
            limits,
            usage: KLogQueryUsage::default(),
            cancelled: Arc::new(AtomicBool::new(false)),
            response_items: 0,
            response_item_limit: usize::MAX,
        }
    }

    pub(crate) fn unlimited() -> Self {
        let mut budget = Self::new(KLogQueryLimits::default());
        budget.limits = KLogQueryLimits {
            max_scan_rows: u64::MAX,
            max_scan_bytes: u64::MAX,
            max_response_bytes: u64::MAX,
            timeout_ms: u64::MAX,
        };
        budget.deadline = None;
        budget
    }

    pub fn usage(&self) -> KLogQueryUsage {
        self.usage
    }

    pub(crate) fn cancellation(&self) -> QueryCancellation {
        QueryCancellation(self.cancelled.clone())
    }

    pub(crate) fn limit_response_items(&mut self, limit: usize) {
        self.response_item_limit = limit;
    }

    pub fn check(&self) -> KResult<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(query_budget_error("cancelled", 0));
        }
        if self
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return Err(query_budget_error("elapsed_ms", self.limits.timeout_ms));
        }
        Ok(())
    }

    pub fn scan_row(&mut self, bytes: usize) -> KResult<()> {
        self.check()?;
        if self.usage.scanned_rows >= self.limits.max_scan_rows {
            return Err(query_budget_error("scan_rows", self.limits.max_scan_rows));
        }
        self.usage.scanned_rows += 1;
        self.scan_bytes(bytes)
    }

    pub fn scan_bytes(&mut self, bytes: usize) -> KResult<()> {
        self.check()?;
        let bytes = bytes as u64;
        if bytes
            > self
                .limits
                .max_scan_bytes
                .saturating_sub(self.usage.scanned_bytes)
        {
            return Err(query_budget_error("scan_bytes", self.limits.max_scan_bytes));
        }
        self.usage.scanned_bytes += bytes;
        Ok(())
    }

    pub(crate) fn scan_memory_item<T: Serialize>(&mut self, item: &T) -> KResult<()> {
        self.check()?;
        if self.limits.max_scan_bytes == u64::MAX {
            return Ok(());
        }
        let bytes = bounded_json_len(
            item,
            self.limits
                .max_scan_bytes
                .saturating_sub(self.usage.scanned_bytes),
            "scan_bytes",
        )?;
        self.scan_row(bytes as usize)
    }

    pub fn emit<T: Serialize>(&mut self, item: &T) -> KResult<()> {
        self.check()?;
        self.response_items = self.response_items.saturating_add(1);
        if self.response_items > self.response_item_limit
            || self.limits.max_response_bytes == u64::MAX
        {
            return Ok(());
        }
        let available = self
            .limits
            .max_response_bytes
            .saturating_sub(self.usage.response_item_bytes);
        let bytes = bounded_json_len(item, available, "response_bytes")?;
        if bytes >= available {
            return Err(query_budget_error(
                "response_bytes",
                self.limits.max_response_bytes,
            ));
        }
        self.usage.response_item_bytes += bytes + 1;
        self.check()
    }
}

fn bounded_json_len<T: Serialize>(value: &T, limit: u64, resource: &str) -> KResult<u64> {
    struct Counter {
        count: u64,
        limit: u64,
        exceeded: bool,
    }
    impl Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if bytes.len() as u64 > self.limit.saturating_sub(self.count) {
                self.exceeded = true;
                return Err(std::io::Error::other("query byte budget exceeded"));
            }
            self.count += bytes.len() as u64;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter {
        count: 0,
        limit,
        exceeded: false,
    };
    if let Err(error) = serde_json::to_writer(&mut counter, value) {
        return Err(if counter.exceeded {
            query_budget_error(resource, limit)
        } else {
            KLogError::InvalidFormat(format!("Serialize query response: {error}"))
        });
    }
    Ok(counter.count)
}
