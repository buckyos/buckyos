use serde::Serialize;

pub const LATENCY_BUCKETS: usize = 976;
pub const WORKER_APPEND_SAMPLES: usize = 1024;
pub const MERGED_APPEND_SAMPLES: usize = 65536;

#[derive(Debug, Clone)]
pub struct LatencyHistogram {
    buckets: Box<[u64; LATENCY_BUCKETS]>,
    count: u64,
    sum: u128,
    max: u64,
}

impl Default for LatencyHistogram {
    fn default() -> Self {
        Self {
            buckets: Box::new([0; LATENCY_BUCKETS]),
            count: 0,
            sum: 0,
            max: 0,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct LatencySummary {
    pub count: u64,
    pub avg_ms: f64,
    pub p50_ms: f64,
    pub p95_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
}

impl LatencyHistogram {
    fn bucket(value: u64) -> usize {
        if value < 16 {
            return value as usize;
        }
        let shift = 63 - value.leading_zeros() - 4;
        shift as usize * 16 + (value >> shift) as usize
    }

    fn upper_bound(index: usize) -> u64 {
        if index < 16 {
            return index as u64;
        }
        let shift = (index - 16) / 16;
        let slot = 16 + (index - 16) % 16;
        (((slot as u128 + 1) << shift) - 1) as u64
    }

    pub fn record(&mut self, value: u64) {
        self.buckets[Self::bucket(value)] += 1;
        self.count += 1;
        self.sum += u128::from(value);
        self.max = self.max.max(value);
    }

    pub fn merge(&mut self, other: &Self) {
        for (dest, source) in self.buckets.iter_mut().zip(other.buckets.iter()) {
            *dest += source;
        }
        self.count += other.count;
        self.sum += other.sum;
        self.max = self.max.max(other.max);
    }

    pub fn percentile_us(&self, percent: u64) -> u64 {
        if self.count == 0 {
            return 0;
        }
        let rank =
            (u128::from(self.count) * u128::from(percent.clamp(1, 100))).div_ceil(100) as u64;
        let mut seen = 0;
        for (index, count) in self.buckets.iter().enumerate() {
            seen += count;
            if seen >= rank {
                return Self::upper_bound(index).min(self.max);
            }
        }
        self.max
    }

    pub fn summary(&self) -> LatencySummary {
        LatencySummary {
            count: self.count,
            avg_ms: if self.count == 0 {
                0.0
            } else {
                self.sum as f64 / self.count as f64 / 1000.0
            },
            p50_ms: self.percentile_us(50) as f64 / 1000.0,
            p95_ms: self.percentile_us(95) as f64 / 1000.0,
            p99_ms: self.percentile_us(99) as f64 / 1000.0,
            max_ms: self.max as f64 / 1000.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn histogram_merge_preserves_counts_and_quantile_bounds() {
        let mut merged = LatencyHistogram::default();
        let mut even = LatencyHistogram::default();
        let mut odd = LatencyHistogram::default();
        for value in 1..=100_000 {
            merged.record(value);
            if value % 2 == 0 {
                even.record(value);
            } else {
                odd.record(value);
            }
        }
        even.merge(&odd);
        assert_eq!(merged.buckets, even.buckets);
        assert_eq!(merged.sum, even.sum);
        for percent in [1, 50, 95, 99, 100] {
            let exact = percent * 1000;
            let estimate = merged.percentile_us(percent);
            assert!(
                estimate >= exact && estimate <= exact + exact / 16,
                "{percent}: {estimate}"
            );
        }
        assert_eq!(merged.summary().count, 100_000);
        assert_eq!(merged.summary().max_ms, 100.0);
    }

    #[test]
    fn histogram_covers_zero_maximum_and_stays_fixed_size() {
        let mut histogram = LatencyHistogram::default();
        assert_eq!(histogram.summary().count, 0);
        let address = histogram.buckets.as_ptr();
        for _ in 0..1_000_000 {
            histogram.record(0);
        }
        histogram.record(u64::MAX);
        assert_eq!(histogram.buckets.as_ptr(), address);
        assert_eq!(histogram.buckets.len(), LATENCY_BUCKETS);
        assert_eq!(histogram.percentile_us(99), 0);
        assert_eq!(histogram.percentile_us(100), u64::MAX);
        assert_eq!(LatencyHistogram::upper_bound(LATENCY_BUCKETS - 1), u64::MAX);
        assert_eq!(histogram.summary().count, 1_000_001);
    }
}
