//! Invocation stats: append-only `.cordel/stats.jsonl` (gitignored) plus
//! aggregation used by `cordel doctor`.

use std::io::Write;
use std::path::Path;

use crate::err::CordelError;

/// One invocation record as stored in stats.jsonl.
#[derive(Debug, Clone, PartialEq)]
pub struct StatsRecord {
    pub cmd: String,
    pub rules: Vec<String>,
    pub injected: usize,
    pub baseline: usize,
    pub model: String,
    pub budget: usize,
    pub heuristic: bool,
}

impl StatsRecord {
    pub fn to_json(&self) -> String {
        let ts = timestamp();
        let rules: Vec<&str> = self.rules.iter().map(String::as_str).collect();
        format!(
            "{{\"ts\":\"{ts}\",\"cmd\":\"{}\",\"rules\":{},\"injected\":{},\"baseline\":{},\"model\":\"{}\",\"budget\":{},\"heuristic\":{}}}",
            self.cmd,
            serde_json::to_string(&rules).unwrap_or_else(|_| "[]".to_string()),
            self.injected,
            self.baseline,
            self.model,
            self.budget,
            self.heuristic,
        )
    }

    /// Parse one JSON line back into a record (doctor aggregation).
    pub fn from_json(line: &str) -> Option<StatsRecord> {
        let value: serde_json::Value = serde_json::from_str(line).ok()?;
        Some(StatsRecord {
            cmd: value.get("cmd")?.as_str()?.to_string(),
            rules: value
                .get("rules")?
                .as_array()?
                .iter()
                .filter_map(|rule| rule.as_str().map(String::from))
                .collect(),
            injected: value.get("injected")?.as_u64()? as usize,
            baseline: value.get("baseline")?.as_u64()? as usize,
            model: value.get("model")?.as_str()?.to_string(),
            budget: value.get("budget")?.as_u64()? as usize,
            heuristic: value
                .get("heuristic")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
        })
    }
}

/// Append one record to the stats file (create parent if needed).
pub fn append(stats_path: &Path, record: &StatsRecord) -> Result<(), CordelError> {
    if let Some(parent) = stats_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(stats_path)?;
    writeln!(file, "{}", record.to_json())?;
    Ok(())
}

/// Read every recorded invocation (missing file = empty history).
pub fn read_all(stats_path: &Path) -> Result<Vec<StatsRecord>, CordelError> {
    if !stats_path.is_file() {
        return Ok(Vec::new());
    }
    let content = std::fs::read_to_string(stats_path)?;
    Ok(content
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(StatsRecord::from_json)
        .collect())
}

/// Aggregate view used by `cordel doctor --tokens`.
#[derive(Debug, Default, PartialEq)]
pub struct Aggregate {
    pub invocations: usize,
    pub total_injected: usize,
    pub total_baseline: usize,
    pub per_rule: Vec<(String, usize)>,
    pub model: String,
}

impl Aggregate {
    pub fn economy_percent(&self) -> usize {
        if self.total_baseline == 0 {
            0
        } else {
            ((self.total_baseline - self.total_injected) * 100)
                .checked_div(self.total_baseline)
                .unwrap_or(0)
        }
    }

    /// Aggregate records into per-rule injection counts.
    pub fn from_records(records: &[StatsRecord]) -> Aggregate {
        let mut aggregate = Aggregate::default();
        let mut per_rule: std::collections::HashMap<String, usize> =
            std::collections::HashMap::new();
        for record in records {
            aggregate.invocations += 1;
            aggregate.total_injected += record.injected;
            aggregate.total_baseline += record.baseline;
            if aggregate.model.is_empty() {
                aggregate.model = record.model.clone();
            }
            for rule in &record.rules {
                *per_rule.entry(rule.clone()).or_insert(0) += 1;
            }
        }
        let mut counts: Vec<(String, usize)> = per_rule.into_iter().collect();
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        aggregate.per_rule = counts;
        aggregate
    }
}

/// UTC timestamp, second precision, RFC 3339-ish.
fn timestamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = now.as_secs();
    let days = seconds / 86_400;
    let (year, month, day) = civil_from_days(days as i64);
    let rem = seconds % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Days-since-epoch to civil date (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_round_trips_through_json() {
        let record = StatsRecord {
            cmd: "context".to_string(),
            rules: vec!["auth".to_string(), "style".to_string()],
            injected: 184,
            baseline: 1330,
            model: "gpt-4o".to_string(),
            budget: 2000,
            heuristic: false,
        };
        let parsed = StatsRecord::from_json(&record.to_json()).expect("valid line");
        assert_eq!(parsed, record);
    }

    #[test]
    fn malformed_line_is_skipped() {
        assert!(StatsRecord::from_json("not json").is_none());
        assert!(StatsRecord::from_json("{\"cmd\":\"x\"}").is_none());
    }

    #[test]
    fn append_and_read_all_round_trip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("stats.jsonl");
        append(&path, &sample(1)).expect("append");
        append(&path, &sample(2)).expect("append");
        let records = read_all(&path).expect("read");
        assert_eq!(records.len(), 2);
        assert_eq!(records[1].injected, 2);
    }

    #[test]
    fn read_all_missing_file_is_empty() {
        let dir = tempfile::tempdir().expect("tempdir");
        let records = read_all(&dir.path().join("none.jsonl")).expect("read");
        assert!(records.is_empty());
    }

    #[test]
    fn aggregate_counts_and_sorts_rules() {
        let mut first = sample(10);
        first.rules = vec!["auth".to_string()];
        let mut second = sample(20);
        second.rules = vec!["auth".to_string(), "style".to_string()];
        let aggregate = Aggregate::from_records(&[first, second, sample(30)]);
        assert_eq!(aggregate.invocations, 3);
        assert_eq!(aggregate.total_injected, 60);
        assert_eq!(aggregate.per_rule[0].0, "auth");
        assert_eq!(aggregate.per_rule[0].1, 2);
        assert!(aggregate.economy_percent() <= 100);
    }

    #[test]
    fn economy_percent_handles_zero_baseline() {
        let aggregate = Aggregate::default();
        assert_eq!(aggregate.economy_percent(), 0);
    }

    #[test]
    fn timestamp_shape_is_rfc3339() {
        let ts = timestamp();
        assert_eq!(ts.len(), 20);
        assert!(ts.ends_with('Z'));
        assert_eq!(&ts[4..5], "-");
    }

    fn sample(injected: usize) -> StatsRecord {
        StatsRecord {
            cmd: "context".to_string(),
            rules: vec![],
            injected,
            baseline: 100,
            model: "gpt-4o".to_string(),
            budget: 2000,
            heuristic: false,
        }
    }
}
