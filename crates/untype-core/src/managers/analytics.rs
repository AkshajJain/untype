//! Local dictation statistics & analytics (modeled on WhisPaste's
//! `analytics_provider.dart` and `daily_stats` rollup table).

use anyhow::Result;
use chrono::{Duration, Local, NaiveDate};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 52 weeks of daily activity for the heatmap and streak counter.
pub const ANALYTICS_ACTIVITY_DAYS: usize = 7 * 52;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnalyticsPeriod {
    Last7d,
    Last30d,
    Last90d,
    #[default]
    AllTime,
}

impl AnalyticsPeriod {
    pub fn label(self) -> &'static str {
        match self {
            Self::Last7d => "7 Days",
            Self::Last30d => "30 Days",
            Self::Last90d => "90 Days",
            Self::AllTime => "All Time",
        }
    }

    fn since_date(self, today: NaiveDate) -> Option<String> {
        let days = match self {
            Self::Last7d => 6,
            Self::Last30d => 29,
            Self::Last90d => 89,
            Self::AllTime => return None,
        };
        Some((today - Duration::days(days)).format("%Y-%m-%d").to_string())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelUsageStat {
    pub model: String,
    pub count: i64,
    pub words: i64,
    pub fraction: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct AnalyticsData {
    pub total_recordings: i64,
    pub total_words: i64,
    pub total_duration_sec: f64,
    pub total_duration_minutes: i64,
    /// Estimated time saved vs. manual typing (using configured typing speed baseline).
    pub time_saved_minutes: i64,
    /// Average WPM; `None` until >= 3 dictations and >= 60s spoken (avoids noisy spikes).
    pub words_per_minute: Option<f64>,
    /// Average stop-to-text processing latency in milliseconds.
    pub average_stop_to_text_ms: Option<f64>,
    /// Consecutive active days ending today (with 1 missed day grace).
    pub streak_days: i64,
    pub active_days: i64,
    /// 364 entries (52 weeks), oldest first and today last.
    pub daily_activity: Vec<i64>,
    pub model_usage: Vec<ModelUsageStat>,
    /// Duration distribution: `[<15s, 15-30s, 30-60s, 1-3m, >3m]`.
    pub duration_buckets: [i64; 5],
}

pub fn init_analytics_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS daily_stats (
            date TEXT NOT NULL,
            model TEXT NOT NULL,
            count INTEGER NOT NULL DEFAULT 0,
            total_duration_sec REAL NOT NULL DEFAULT 0.0,
            total_processing_ms INTEGER NOT NULL DEFAULT 0,
            total_words INTEGER NOT NULL DEFAULT 0,
            dur_under_15s INTEGER NOT NULL DEFAULT 0,
            dur_15_30s INTEGER NOT NULL DEFAULT 0,
            dur_30_60s INTEGER NOT NULL DEFAULT 0,
            dur_1_3m INTEGER NOT NULL DEFAULT 0,
            dur_over_3m INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (date, model)
        );
        CREATE TABLE IF NOT EXISTS entry_tags (
            entry_id INTEGER NOT NULL,
            tag TEXT NOT NULL,
            PRIMARY KEY (entry_id, tag)
        );
        CREATE INDEX IF NOT EXISTS idx_entry_tags_tag ON entry_tags(tag);
        CREATE VIRTUAL TABLE IF NOT EXISTS history_fts USING fts5(
            transcription_text,
            post_processed_text,
            title,
            content='transcription_history',
            content_rowid='id'
        );
        CREATE TRIGGER IF NOT EXISTS history_fts_ai AFTER INSERT ON transcription_history BEGIN
            INSERT INTO history_fts(rowid, transcription_text, post_processed_text, title)
            VALUES (new.id, new.transcription_text, COALESCE(new.post_processed_text, ''), new.title);
        END;
        CREATE TRIGGER IF NOT EXISTS history_fts_ad AFTER DELETE ON transcription_history BEGIN
            INSERT INTO history_fts(history_fts, rowid, transcription_text, post_processed_text, title)
            VALUES ('delete', old.id, old.transcription_text, COALESCE(old.post_processed_text, ''), old.title);
        END;
        CREATE TRIGGER IF NOT EXISTS history_fts_au AFTER UPDATE ON transcription_history BEGIN
            INSERT INTO history_fts(history_fts, rowid, transcription_text, post_processed_text, title)
            VALUES ('delete', old.id, old.transcription_text, COALESCE(old.post_processed_text, ''), old.title);
            INSERT INTO history_fts(rowid, transcription_text, post_processed_text, title)
            VALUES (new.id, new.transcription_text, COALESCE(new.post_processed_text, ''), new.title);
        END;",
    )?;
    // Backfill FTS5 index if rows existed before triggers were installed.
    let history_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM transcription_history", [], |r| r.get(0))
        .unwrap_or(0);
    let fts_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM history_fts", [], |r| r.get(0))
        .unwrap_or(0);
    if history_count > 0 && fts_count != history_count {
        let _ = conn.execute("INSERT INTO history_fts(history_fts) VALUES('rebuild')", []);
    }
    Ok(())
}

pub fn count_words(text: &str) -> i64 {
    text.split_whitespace().count() as i64
}

pub fn record_daily_stat(
    conn: &Connection,
    model_id: &str,
    duration_sec: f64,
    processing_ms: i64,
    words: i64,
) -> Result<()> {
    let today = Local::now().format("%Y-%m-%d").to_string();
    record_daily_stat_for_date(conn, &today, model_id, duration_sec, processing_ms, words)
}

pub fn record_daily_stat_for_date(
    conn: &Connection,
    date: &str,
    model_id: &str,
    duration_sec: f64,
    processing_ms: i64,
    words: i64,
) -> Result<()> {
    let model = if model_id.trim().is_empty() {
        "unknown"
    } else {
        model_id
    };
    let (b0, b1, b2, b3, b4) = if duration_sec < 15.0 {
        (1i64, 0, 0, 0, 0)
    } else if duration_sec < 30.0 {
        (0, 1, 0, 0, 0)
    } else if duration_sec < 60.0 {
        (0, 0, 1, 0, 0)
    } else if duration_sec < 180.0 {
        (0, 0, 0, 1, 0)
    } else {
        (0, 0, 0, 0, 1)
    };

    conn.execute(
        "INSERT INTO daily_stats (
            date, model, count, total_duration_sec, total_processing_ms, total_words,
            dur_under_15s, dur_15_30s, dur_30_60s, dur_1_3m, dur_over_3m
         ) VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(date, model) DO UPDATE SET
            count = count + 1,
            total_duration_sec = total_duration_sec + excluded.total_duration_sec,
            total_processing_ms = total_processing_ms + excluded.total_processing_ms,
            total_words = total_words + excluded.total_words,
            dur_under_15s = dur_under_15s + excluded.dur_under_15s,
            dur_15_30s = dur_15_30s + excluded.dur_15_30s,
            dur_30_60s = dur_30_60s + excluded.dur_30_60s,
            dur_1_3m = dur_1_3m + excluded.dur_1_3m,
            dur_over_3m = dur_over_3m + excluded.dur_over_3m",
        params![
            date,
            model,
            duration_sec.max(0.0),
            processing_ms.max(0),
            words.max(0),
            b0,
            b1,
            b2,
            b3,
            b4
        ],
    )?;
    Ok(())
}

pub fn load_analytics(
    conn: &Connection,
    period: AnalyticsPeriod,
    typing_speed_wpm: u32,
) -> Result<AnalyticsData> {
    let today = Local::now().date_naive();
    let since = period.since_date(today);

    let (
        total_recordings,
        total_duration_sec,
        total_processing_ms,
        total_words,
        b0,
        b1,
        b2,
        b3,
        b4,
        active_days,
    ): (i64, f64, i64, i64, i64, i64, i64, i64, i64, i64) = match &since {
        Some(since_date) => conn.query_row(
            "SELECT COALESCE(SUM(count), 0), COALESCE(SUM(total_duration_sec), 0.0),
                    COALESCE(SUM(total_processing_ms), 0), COALESCE(SUM(total_words), 0),
                    COALESCE(SUM(dur_under_15s), 0), COALESCE(SUM(dur_15_30s), 0),
                    COALESCE(SUM(dur_30_60s), 0), COALESCE(SUM(dur_1_3m), 0),
                    COALESCE(SUM(dur_over_3m), 0), COUNT(DISTINCT date)
             FROM daily_stats WHERE date >= ?1",
            [since_date],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                ))
            },
        )?,
        None => conn.query_row(
            "SELECT COALESCE(SUM(count), 0), COALESCE(SUM(total_duration_sec), 0.0),
                    COALESCE(SUM(total_processing_ms), 0), COALESCE(SUM(total_words), 0),
                    COALESCE(SUM(dur_under_15s), 0), COALESCE(SUM(dur_15_30s), 0),
                    COALESCE(SUM(dur_30_60s), 0), COALESCE(SUM(dur_1_3m), 0),
                    COALESCE(SUM(dur_over_3m), 0), COUNT(DISTINCT date)
             FROM daily_stats",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                ))
            },
        )?,
    };

    // Per-model usage breakdown
    let mut model_rows: Vec<(String, i64, i64)> = Vec::new();
    match &since {
        Some(since_date) => {
            let mut stmt = conn.prepare(
                "SELECT model, SUM(count), SUM(total_words)
                 FROM daily_stats WHERE date >= ?1
                 GROUP BY model ORDER BY SUM(count) DESC",
            )?;
            for row in stmt.query_map([since_date], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))? {
                model_rows.push(row?);
            }
        }
        None => {
            let mut stmt = conn.prepare(
                "SELECT model, SUM(count), SUM(total_words)
                 FROM daily_stats GROUP BY model ORDER BY SUM(count) DESC",
            )?;
            for row in stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))? {
                model_rows.push(row?);
            }
        }
    }
    let model_usage: Vec<ModelUsageStat> = model_rows
        .into_iter()
        .map(|(model, count, words)| ModelUsageStat {
            model,
            count,
            words,
            fraction: if total_recordings > 0 {
                count as f64 / total_recordings as f64
            } else {
                0.0
            },
        })
        .collect();

    // 52-week daily heatmap (always 364 days ending today, independent of period filter)
    let heatmap_start = today - Duration::days((ANALYTICS_ACTIVITY_DAYS - 1) as i64);
    let heatmap_start_str = heatmap_start.format("%Y-%m-%d").to_string();
    let mut day_counts: HashMap<String, i64> = HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT date, SUM(count) FROM daily_stats WHERE date >= ?1 GROUP BY date",
        )?;
        for row in stmt.query_map([&heatmap_start_str], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (d, c) = row?;
            day_counts.insert(d, c);
        }
    }
    let mut daily_activity = Vec::with_capacity(ANALYTICS_ACTIVITY_DAYS);
    for i in 0..ANALYTICS_ACTIVITY_DAYS {
        let day = heatmap_start + Duration::days(i as i64);
        let key = day.format("%Y-%m-%d").to_string();
        daily_activity.push(*day_counts.get(&key).unwrap_or(&0));
    }

    let streak_days = compute_streak(&daily_activity);
    let words_per_minute = if total_recordings >= 3 && total_duration_sec >= 60.0 {
        Some(total_words as f64 / (total_duration_sec / 60.0))
    } else {
        None
    };
    let average_stop_to_text_ms = if total_recordings > 0 && total_processing_ms > 0 {
        Some(total_processing_ms as f64 / total_recordings as f64)
    } else {
        None
    };
    // Manual typing baseline (user-configurable WPM) vs actual speaking time.
    let baseline_wpm = typing_speed_wpm.max(1) as f64;
    let manual_typing_min = total_words as f64 / baseline_wpm;
    let spoken_min = total_duration_sec / 60.0;
    let time_saved_minutes = (manual_typing_min - spoken_min).max(0.0).round() as i64;

    Ok(AnalyticsData {
        total_recordings,
        total_words,
        total_duration_sec,
        total_duration_minutes: spoken_min.round() as i64,
        time_saved_minutes,
        words_per_minute,
        average_stop_to_text_ms,
        streak_days,
        active_days,
        daily_activity,
        model_usage,
        duration_buckets: [b0, b1, b2, b3, b4],
    })
}

/// Consecutive active days ending today, forgiving a single missed day (WhisPaste rule).
pub fn compute_streak(daily_activity: &[i64]) -> i64 {
    let mut streak = 0i64;
    let mut grace_used = false;
    for &count in daily_activity.iter().rev() {
        if count > 0 {
            streak += 1;
            grace_used = false;
        } else if !grace_used && streak > 0 {
            grace_used = true;
        } else if streak == 0 && !grace_used {
            // Today hasn't had a recording yet — forgive today once to keep yesterday's streak.
            grace_used = true;
        } else {
            break;
        }
    }
    streak
}

pub fn reset_analytics(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM daily_stats", [])?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Txt,
    Markdown,
    Json,
    Csv,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streak_handles_grace_day() {
        let mut days = vec![0i64; 10];
        days[9] = 2;
        days[8] = 1;
        days[7] = 0; // 1 missed day forgiven
        days[6] = 3;
        assert_eq!(compute_streak(&days), 3);
    }

    #[test]
    fn daily_stats_rollup_and_analytics_query() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute(
            "CREATE TABLE transcription_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                file_name TEXT NOT NULL,
                timestamp INTEGER NOT NULL,
                saved BOOLEAN NOT NULL DEFAULT 0,
                title TEXT NOT NULL,
                transcription_text TEXT NOT NULL,
                post_processed_text TEXT
            )",
            [],
        )
        .unwrap();
        init_analytics_schema(&conn).unwrap();

        let today = Local::now().format("%Y-%m-%d").to_string();
        record_daily_stat_for_date(&conn, &today, "parakeet-v3", 25.0, 420, 65).unwrap();
        record_daily_stat_for_date(&conn, &today, "parakeet-v3", 45.0, 580, 120).unwrap();
        record_daily_stat_for_date(&conn, &today, "whisper-medium", 10.0, 900, 25).unwrap();

        let data = load_analytics(&conn, AnalyticsPeriod::Last7d, 80).unwrap();
        assert_eq!(data.total_recordings, 3);
        assert_eq!(data.total_words, 210);
        assert_eq!(data.duration_buckets, [1, 1, 1, 0, 0]);
        assert!(data.words_per_minute.is_some());
        assert_eq!(data.time_saved_minutes, 1); // 210/80 - 80/60 = 1.29 -> 1 min
        assert_eq!(data.streak_days, 1);
        assert_eq!(data.model_usage.len(), 2);
        assert_eq!(data.model_usage[0].model, "parakeet-v3");
        assert_eq!(data.model_usage[0].count, 2);

        let slow_typist = load_analytics(&conn, AnalyticsPeriod::Last7d, 40).unwrap();
        assert_eq!(slow_typist.time_saved_minutes, 4); // 210/40 - 80/60 = 3.92 -> 4 min

        let fast_typist = load_analytics(&conn, AnalyticsPeriod::Last7d, 200).unwrap();
        assert_eq!(fast_typist.time_saved_minutes, 0); // clamped at 0
    }
}
