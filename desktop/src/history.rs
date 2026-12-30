use crate::config::history_cache_path;
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};

pub const MAX_HISTORY_POINTS: usize = 12_000;
const HISTORY_RETENTION_HOURS: i64 = 48;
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
        self.samples.push(sample);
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

    pub fn clear(&mut self) {
        self.samples.clear();
        self.dropped_since_compact = 0;
        let _ = fs::remove_file(history_cache_path());
    }
}

fn load_cached_history() -> Vec<HistorySample> {
    let path = history_cache_path();
    let Ok(file) = fs::File::open(&path) else {
        return Vec::new();
    };
    let reader = BufReader::new(file);
    let cutoff = Local::now() - chrono::Duration::hours(HISTORY_RETENTION_HOURS);
    let mut out = Vec::new();
    let mut dropped = false;
    for line in reader.lines().map_while(Result::ok) {
        if let Ok(s) = serde_json::from_str::<HistorySample>(&line)
            && s.ts >= cutoff
        {
            out.push(s);
        } else {
            dropped = true;
        }
    }
    if out.len() > MAX_HISTORY_POINTS {
        let drop_n = out.len() - MAX_HISTORY_POINTS;
        out.drain(0..drop_n);
        dropped = true;
    }
    if dropped {
        rewrite_cached_history(&out);
    }
    out
}

fn rewrite_cached_history(samples: &[HistorySample]) -> bool {
    let path = history_cache_path();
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
        if fs::rename(&tmp, &path).is_ok() {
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
    let path = history_cache_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path)
        && let Ok(line) = serde_json::to_string(sample)
    {
        let _ = writeln!(file, "{line}");
    }
}
