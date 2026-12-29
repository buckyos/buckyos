use klog::network::KLogAppendRequest;
use klog::{KLogEntry, KLogLevel};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub const TTL_MS: u64 = 300_000;
pub const MAX_PENDING: usize = 4096;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub id: u64,
    pub request: KLogAppendRequest,
    pub started_ms: u64,
}

impl Record {
    pub fn check(&self, actual: &KLogEntry) -> Result<(), String> {
        let expected = KLogEntry {
            id: self.id,
            timestamp: self.request.timestamp.ok_or("missing recorded timestamp")?,
            node_id: self.request.node_id.ok_or("missing recorded node")?,
            request_id: self.request.request_id.clone(),
            level: self.request.level.unwrap_or_default(),
            source: self.request.source.clone(),
            attrs: self.request.attrs.clone().unwrap_or_default(),
            message: self.request.message.clone(),
        };
        if actual != &expected {
            return Err(format!("log differs from recorded request: id={}", self.id));
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Ledger {
    pub live: VecDeque<Record>,
    pub total: u64,
    pub retired: u64,
    pub retained: u64,
    pub last: u64,
    pub anchor: Option<Record>,
}

impl Ledger {
    pub fn acknowledge(&mut self, record: Record) -> Result<(), String> {
        if record.id <= self.last || self.live.len() >= MAX_PENDING {
            return Err("new ACK is not increasing or pending ledger budget exceeded".into());
        }
        self.last = record.id;
        self.total += 1;
        self.live.push_back(record);
        Ok(())
    }

    pub fn consumable(&self, keep: usize) -> Vec<Record> {
        self.live
            .iter()
            .take(self.live.len().saturating_sub(keep).min(256))
            .cloned()
            .collect()
    }

    pub fn retire(&mut self, verified: &[Record], watermark: u64) -> Result<(), String> {
        if verified.is_empty()
            || verified.last().unwrap().id != watermark
            || watermark <= self.retained
        {
            return Err("invalid or unverified retention watermark".into());
        }
        if self.live.len() < verified.len()
            || !self.live.iter().zip(verified).all(|(a, b)| a.id == b.id)
        {
            return Err("consumer prefix changed before retirement".into());
        }
        for _ in verified {
            self.anchor = self.live.pop_front();
            self.retired += 1;
        }
        self.retained = watermark;
        Ok(())
    }
}

pub fn check_page(
    expected: &[Record],
    rows: &[KLogEntry],
    retained: u64,
    reported: u64,
) -> Result<(), String> {
    if retained != reported || expected.len() != rows.len() {
        return Err("retention watermark or complete page length mismatch".into());
    }
    for (record, row) in expected.iter().zip(rows) {
        if row.id <= retained {
            return Err("trimmed data reappeared".into());
        }
        record.check(row)?;
    }
    Ok(())
}

pub fn request(sequence: u64) -> KLogAppendRequest {
    KLogAppendRequest {
        request_id: Some(format!("cleanup-{sequence}")),
        message: format!("cleanup-{sequence}:{}", "0123456789abcdef".repeat(64)),
        timestamp: Some(sequence),
        node_id: Some(9001),
        level: Some(KLogLevel::Warn),
        source: Some("cleanup".into()),
        attrs: Some([("sequence".into(), sequence.to_string())].into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(id: u64) -> (Record, KLogEntry) {
        let request = request(id);
        let value = KLogEntry {
            id,
            timestamp: id,
            node_id: 9001,
            request_id: request.request_id.clone(),
            message: request.message.clone(),
            level: KLogLevel::Warn,
            source: request.source.clone(),
            attrs: request.attrs.clone().unwrap(),
        };
        (
            Record {
                id,
                request,
                started_ms: 1,
            },
            value,
        )
    }

    #[test]
    fn retention_oracle_accepts_id_gaps_and_rejects_loss_resurrection_and_mutation() {
        let (a, first) = row(7);
        let (b, second) = row(11);
        let expected = vec![a.clone(), b.clone()];
        assert!(check_page(&expected, &[first.clone(), second.clone()], 5, 5).is_ok());
        assert!(check_page(&expected, std::slice::from_ref(&first), 5, 5).is_err());
        assert!(check_page(&expected, &[first.clone(), second.clone()], 5, 4).is_err());
        assert!(check_page(&[a], std::slice::from_ref(&first), 7, 7).is_err());
        let mut wrong = second;
        wrong.attrs.clear();
        assert!(check_page(&[b], &[wrong], 5, 5).is_err());
    }

    #[test]
    fn retention_requires_verified_prefix_and_keeps_unconsumed_tail() {
        let mut ledger = Ledger::default();
        for id in [3, 7, 11] {
            ledger.acknowledge(row(id).0).unwrap();
        }
        let consumed = ledger.consumable(1);
        assert!(ledger.retire(&consumed, 11).is_err());
        ledger.retire(&consumed, 7).unwrap();
        assert_eq!(
            (
                ledger.retired,
                ledger.retained,
                ledger.live.front().unwrap().id
            ),
            (2, 7, 11)
        );
        assert!(ledger.retire(&consumed, 7).is_err());
        assert!(ledger.acknowledge(row(11).0).is_err());
    }
}

pub fn resource_trends(windows: &[serde_json::Value]) -> Result<serde_json::Value, String> {
    use serde_json::json;
    let mut grouped = std::collections::BTreeMap::<u64, Vec<&serde_json::Value>>::new();
    for window in windows {
        let nodes = window["nodes"].as_array().ok_or("missing resource nodes")?;
        if nodes.len() != 3 {
            return Err("missing replica samples".into());
        }
        let mut ids = std::collections::BTreeSet::new();
        for node in nodes {
            let id = node["node"].as_u64().ok_or("missing sampled node ID")?;
            if !ids.insert(id) {
                return Err("duplicate replica sample".into());
            }
            grouped.entry(id).or_default().push(node);
        }
    }
    if grouped.len() != 3 {
        return Err("missing replica resource history".into());
    }
    let number = |sample: &serde_json::Value, name: &str| {
        sample[name]
            .as_u64()
            .ok_or_else(|| format!("missing {name}"))
    };
    let mut output = Vec::new();
    for (id, samples) in grouped {
        if samples.len() != windows.len() {
            return Err("incomplete replica resource history".into());
        }
        let first = samples[0];
        let last = samples.last().unwrap();
        let began = number(first, "at_ms")?;
        let mut warm = None;
        let mut previous = (0, 0, 0);
        let mut max_rss = 0;
        let mut max_disk = 0;
        for sample in &samples {
            let at = number(sample, "at_ms")?;
            let rss = number(sample, "rss_bytes")?;
            let disk = number(sample, "allocated_bytes")?;
            let state = &sample["capacity"]["state"]["retention"];
            let gc = number(state, "dedup_removed")?;
            let logs = number(state, "logs_removed")?;
            if (at < previous.0) || (gc < previous.1) || (logs < previous.2) {
                return Err("time or persistent cleanup counters moved backwards".into());
            }
            previous = (at, gc, logs);
            max_rss = max_rss.max(rss);
            max_disk = max_disk.max(disk);
            if rss > 768 * 1024 * 1024 || disk > 512 * 1024 * 1024 {
                return Err("cleanup resource ceiling exceeded".into());
            }
            if at.saturating_sub(began) >= TTL_MS && warm.is_none() {
                warm = Some(*sample);
            }
            if let Some(base) = warm
                && (rss.saturating_sub(number(base, "rss_bytes")?) > 256 * 1024 * 1024
                    || disk.saturating_sub(number(base, "allocated_bytes")?) > 128 * 1024 * 1024)
            {
                return Err("resource growth after warmup exceeded fixture allowance".into());
            }
        }
        output.push(json!({"node":id,"samples":samples.len(),"first":first["at_ms"],"last":last["at_ms"],
            "rss_sample_max_bytes":max_rss,"allocated_sample_max_bytes":max_disk,
            "rss_delta_bytes":number(last,"rss_bytes")? as i64 - number(first,"rss_bytes")? as i64,
            "allocated_delta_bytes":number(last,"allocated_bytes")? as i64 - number(first,"allocated_bytes")? as i64,
            "warmup_baseline":warm.map(|v|json!({"at_ms":v["at_ms"],"rss_bytes":v["rss_bytes"],"allocated_bytes":v["allocated_bytes"]})),
            "post_warmup_observed_ms":warm.map(|v|number(last,"at_ms").unwrap()-number(v,"at_ms").unwrap()).unwrap_or(0)}));
    }
    Ok(json!(output))
}

#[cfg(test)]
mod resource_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn resource_checks_reject_missing_samples_counter_rollback_and_growth() {
        let window = |at: u64, gc: u64, rss: u64| {
            json!({"nodes":(1..=3).map(|id|json!({
            "node":id,"at_ms":at,"rss_bytes":rss,"allocated_bytes":1048576,
            "capacity":{"state":{"retention":{"dedup_removed":gc,"logs_removed":gc}}}
        })).collect::<Vec<_>>()})
        };
        let good = vec![
            window(1, 0, 1024),
            window(TTL_MS + 1, 100, 2048),
            window(TTL_MS * 2 + 1, 200, 4096),
        ];
        assert!(resource_trends(&good).is_ok());
        let mut bad = good.clone();
        bad[2]["nodes"][0]["capacity"]["state"]["retention"]["dedup_removed"] = json!(99);
        assert!(resource_trends(&bad).is_err());
        bad = good.clone();
        bad[2]["nodes"][1]["rss_bytes"] = json!(300 * 1024 * 1024);
        assert!(resource_trends(&bad).is_err());
        bad = good.clone();
        bad[2]["nodes"].as_array_mut().unwrap().pop();
        assert!(resource_trends(&bad).is_err());
        bad = good;
        bad[2]["nodes"][1]["node"] = json!(1);
        assert!(resource_trends(&bad).is_err());
    }
}
