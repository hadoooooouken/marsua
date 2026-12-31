use crate::config::history_cache_path;
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;

pub const MAX_HISTORY_POINTS: usize = 12_000;
const HISTORY_RETENTION_HOURS: i64 = 48;
const FUTURE_SKEW_SECS: i64 = 5 * 60;
const COMPACT_EVERY: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistorySample {
    pub ts: DateTime<Local>,
    pub soc: Option<f64>,
    pub capacity_wh: Option<f64>,
    pub temp_c: Option<f64>,
    pub offgrid_w: Option<f64>,
    pub ongrid_w: Option<f64>,
    pub pv_w: Option<f64>,
    pub mode: Option<String>,
    pub soh: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_output_energy: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bat_total_output_energy: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bypass: Option<bool>,
}

pub struct HistoryStore {
    pub samples: Vec<HistorySample>,
    persist: bool,
    dropped_since_compact: usize,
}

impl HistoryStore {
    pub fn new(persist: bool) -> Self {
        let samples = if persist {
            load_cached_history()
        } else {
            Vec::new()
        };
        Self {
            samples,
            persist,
            dropped_since_compact: 0,
        }
    }

    pub fn set_persist(&mut self, persist: bool) {
        let was_persist = self.persist;
        self.persist = persist;
        if persist && !was_persist && rewrite_cached_history(&self.samples) {
            self.dropped_since_compact = 0;
        }
    }

    pub fn push(&mut self, sample: HistorySample) {
        let out_of_order = self
            .samples
            .last()
            .is_some_and(|last| sample.ts.timestamp_millis() < last.ts.timestamp_millis());
        if out_of_order {
            let target_ms = sample.ts.timestamp_millis();
            let idx = self
                .samples
                .partition_point(|s| s.ts.timestamp_millis() <= target_ms);
            self.samples.insert(idx, sample);
            self.dropped_since_compact += COMPACT_EVERY;
        } else {
            self.samples.push(sample);
        }
        let cutoff = Local::now() - chrono::Duration::hours(HISTORY_RETENTION_HOURS);
        let expired = self.samples.iter().take_while(|s| s.ts < cutoff).count();
        if expired > 0 {
            self.samples.drain(0..expired);
            self.dropped_since_compact += expired;
        }
        if self.samples.len() > MAX_HISTORY_POINTS {
            let drop_n = self.samples.len() - MAX_HISTORY_POINTS;
            self.samples.drain(0..drop_n);
            self.dropped_since_compact += drop_n;
        }
        if self.persist {
            if self.dropped_since_compact >= COMPACT_EVERY {
                if rewrite_cached_history(&self.samples) {
                    self.dropped_since_compact = 0;
                }
            } else if let Some(last) = self.samples.last() {
                append_cached_sample(last);
            }
        }
    }

    /// Merges incoming samples into history, deduplicating by exact timestamp millis.
    /// Drops entries outside the retention window or too far in the future.
    /// Returns the number of newly added samples.
    pub fn merge_samples(&mut self, incoming: Vec<HistorySample>, now: DateTime<Local>) -> usize {
        if incoming.is_empty() {
            return 0;
        }
        let cutoff_ms = (now - chrono::Duration::hours(HISTORY_RETENTION_HOURS)).timestamp_millis();
        let max_ts_ms = (now + chrono::Duration::seconds(FUTURE_SKEW_SECS)).timestamp_millis();
        let prev_last_ms = self.samples.last().map(|s| s.ts.timestamp_millis());
        let mut existing_ts: HashSet<i64> =
            HashSet::with_capacity(self.samples.len() + incoming.len());
        for s in &self.samples {
            existing_ts.insert(s.ts.timestamp_millis());
        }
        let mut added = Vec::new();
        for s in incoming {
            let ts_ms = s.ts.timestamp_millis();
            if ts_ms < cutoff_ms || ts_ms > max_ts_ms {
                continue;
            }
            if existing_ts.insert(ts_ms) {
                added.push(s);
            }
        }
        if added.is_empty() {
            return 0;
        }
        added.sort_by_key(|s| s.ts.timestamp_millis());
        let added_count = added.len();

        let strictly_newer =
            prev_last_ms.is_some_and(|last_ms| added[0].ts.timestamp_millis() > last_ms);
        let to_append = if self.persist && strictly_newer {
            Some(added.clone())
        } else {
            None
        };
        self.samples.extend(added);
        if !strictly_newer {
            self.samples.sort_by_key(|s| s.ts.timestamp_millis());
        }

        let expired = self
            .samples
            .iter()
            .take_while(|s| s.ts.timestamp_millis() < cutoff_ms)
            .count();
        if expired > 0 {
            self.samples.drain(0..expired);
            self.dropped_since_compact += expired;
        }
        if self.samples.len() > MAX_HISTORY_POINTS {
            let drop_n = self.samples.len() - MAX_HISTORY_POINTS;
            self.samples.drain(0..drop_n);
            self.dropped_since_compact += drop_n;
        }

        if self.persist {
            if let Some(batch) = to_append
                && self.dropped_since_compact < COMPACT_EVERY
            {
                append_cached_samples(&batch);
            } else if rewrite_cached_history(&self.samples) {
                self.dropped_since_compact = 0;
            }
        }
        added_count
    }

    pub fn clear(&mut self) {
        self.samples.clear();
        self.dropped_since_compact = 0;
        let _ = fs::remove_file(history_cache_path());
    }
}

fn load_cached_history() -> Vec<HistorySample> {
    let cutoff = Local::now() - chrono::Duration::hours(HISTORY_RETENTION_HOURS);
    load_cached_history_from(&history_cache_path(), cutoff)
}

fn load_cached_history_from(path: &Path, cutoff: DateTime<Local>) -> Vec<HistorySample> {
    let Ok(file) = fs::File::open(path) else {
        return Vec::new();
    };
    let reader = BufReader::new(file);
    let mut out = Vec::new();
    let mut dropped = false;
    let mut needs_sort = false;
    let mut prev_ms = i64::MIN;
    for line in reader.lines().map_while(Result::ok) {
        if let Ok(s) = serde_json::from_str::<HistorySample>(&line)
            && s.ts >= cutoff
        {
            let ts_ms = s.ts.timestamp_millis();
            if ts_ms < prev_ms {
                needs_sort = true;
            }
            prev_ms = ts_ms;
            out.push(s);
        } else {
            dropped = true;
        }
    }
    if needs_sort {
        out.sort_by_key(|s| s.ts.timestamp_millis());
        dropped = true;
    }
    if out.len() > MAX_HISTORY_POINTS {
        let drop_n = out.len() - MAX_HISTORY_POINTS;
        out.drain(0..drop_n);
        dropped = true;
    }
    if dropped {
        rewrite_cached_history_to(path, &out);
    }
    out
}

fn rewrite_cached_history(samples: &[HistorySample]) -> bool {
    rewrite_cached_history_to(&history_cache_path(), samples)
}

fn rewrite_cached_history_to(path: &Path, samples: &[HistorySample]) -> bool {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("jsonl.tmp");
    let write_ok = fs::File::create(&tmp).and_then(|file| {
        let mut writer = std::io::BufWriter::new(file);
        for s in samples {
            if let Ok(line) = serde_json::to_string(s) {
                writeln!(writer, "{line}")?;
            }
        }
        writer.flush()
    });
    if write_ok.is_ok() {
        if fs::rename(&tmp, path).is_ok() {
            true
        } else {
            let _ = fs::remove_file(&tmp);
            false
        }
    } else {
        let _ = fs::remove_file(&tmp);
        false
    }
}

fn append_cached_sample(sample: &HistorySample) {
    append_cached_samples(std::slice::from_ref(sample));
}

fn append_cached_samples(samples: &[HistorySample]) {
    if samples.is_empty() {
        return;
    }
    let path = history_cache_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(file) = OpenOptions::new().create(true).append(true).open(path) {
        let mut writer = std::io::BufWriter::new(file);
        for sample in samples {
            if let Ok(line) = serde_json::to_string(sample) {
                let _ = writeln!(writer, "{line}");
            }
        }
        let _ = writer.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration as ChronoDuration;

    fn make_sample(ts: DateTime<Local>, soc: f64) -> HistorySample {
        HistorySample {
            ts,
            soc: Some(soc),
            capacity_wh: Some(5000.0),
            temp_c: Some(24.0),
            offgrid_w: Some(100.0),
            ongrid_w: Some(0.0),
            pv_w: Some(0.0),
            mode: Some("UPS".into()),
            soh: Some(99.0),
            backup_output_energy: Some(1000.0),
            bat_total_output_energy: Some(100.0),
            bypass: Some(false),
        }
    }

    #[test]
    fn merge_samples_deduplicates_sorts_and_filters_window() {
        let now = Local::now();
        let mut store = HistoryStore::new(false);
        let t0 = now - ChronoDuration::minutes(10);
        let t1 = now - ChronoDuration::minutes(5);
        store.push(make_sample(t0, 80.0));
        store.push(make_sample(t1, 90.0));

        let incoming = vec![
            make_sample(now - ChronoDuration::hours(49), 1.0), // too old (>48h)
            make_sample(now + ChronoDuration::minutes(6), 2.0), // too far in future (>5m)
            make_sample(t0, 81.0), // duplicate exact ts
            make_sample(now - ChronoDuration::minutes(7), 85.0), // backfill middle
            make_sample(now - ChronoDuration::minutes(7), 86.0), // duplicate within incoming
            make_sample(now - ChronoDuration::minutes(1), 95.0), // newer
            make_sample(now + ChronoDuration::minutes(2), 96.0), // allowed skew (<=5m)
        ];

        let added = store.merge_samples(incoming, now);
        assert_eq!(added, 3);
        let socs: Vec<Option<f64>> = store.samples.iter().map(|s| s.soc).collect();
        assert_eq!(
            socs,
            vec![Some(80.0), Some(85.0), Some(90.0), Some(95.0), Some(96.0)]
        );
    }

    #[test]
    fn merge_samples_enforces_max_history_points() {
        let now = Local::now();
        let mut store = HistoryStore::new(false);
        let start = now - ChronoDuration::seconds((MAX_HISTORY_POINTS + 50) as i64);
        let incoming: Vec<HistorySample> = (0..(MAX_HISTORY_POINTS + 50))
            .map(|i| make_sample(start + ChronoDuration::seconds(i as i64), i as f64))
            .collect();

        let added = store.merge_samples(incoming, now);
        assert_eq!(added, MAX_HISTORY_POINTS + 50);
        assert_eq!(store.samples.len(), MAX_HISTORY_POINTS);
        assert_eq!(store.samples[0].soc, Some(50.0));
        assert_eq!(
            store.samples.last().and_then(|s| s.soc),
            Some((MAX_HISTORY_POINTS + 49) as f64)
        );
    }

    #[test]
    fn push_inserts_out_of_order_sample_sorted() {
        let now = Local::now();
        let mut store = HistoryStore::new(false);
        let t1 = now - ChronoDuration::minutes(10);
        let t2 = now - ChronoDuration::minutes(6);
        let t3 = now - ChronoDuration::minutes(2);
        store.push(make_sample(t1, 10.0));
        store.push(make_sample(t3, 30.0));
        store.push(make_sample(t2, 20.0));

        let socs: Vec<Option<f64>> = store.samples.iter().map(|s| s.soc).collect();
        assert_eq!(socs, vec![Some(10.0), Some(20.0), Some(30.0)]);
    }

    #[test]
    fn load_cached_history_sorts_drops_expired_and_corrupt_lines() {
        let dir = std::env::temp_dir().join(format!(
            "marsua-history-test-{}-{}",
            std::process::id(),
            Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let path = dir.join("history.jsonl");
        let _ = fs::create_dir_all(&dir);

        let now = Local::now();
        let cutoff = now - ChronoDuration::hours(HISTORY_RETENTION_HOURS);
        let s_old = make_sample(now - ChronoDuration::hours(49), 1.0);
        let s_late = make_sample(now - ChronoDuration::minutes(1), 30.0);
        let s_early = make_sample(now - ChronoDuration::minutes(5), 20.0);

        let content = format!(
            "{}\nnot-json\n{}\n{}\n",
            serde_json::to_string(&s_old).unwrap(),
            serde_json::to_string(&s_late).unwrap(),
            serde_json::to_string(&s_early).unwrap(),
        );
        fs::write(&path, content).unwrap();

        let loaded = load_cached_history_from(&path, cutoff);
        let socs: Vec<Option<f64>> = loaded.iter().map(|s| s.soc).collect();
        assert_eq!(socs, vec![Some(20.0), Some(30.0)]);

        let rewritten = fs::read_to_string(&path).unwrap();
        let rewritten_lines: Vec<&str> = rewritten.lines().collect();
        assert_eq!(rewritten_lines.len(), 2);
        let first: HistorySample = serde_json::from_str(rewritten_lines[0]).unwrap();
        let second: HistorySample = serde_json::from_str(rewritten_lines[1]).unwrap();
        assert!(first.ts <= second.ts);

        let _ = fs::remove_dir_all(&dir);
    }
}
