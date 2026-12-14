use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::error::CoreResult;
use crate::persistence::PersistenceManager;

pub const MAX_USAGE_EVENTS: usize = 20_000;
pub const USAGE_RETENTION_DAYS: i64 = 30;
pub const USAGE_DEDUP_SECS: i64 = 120;
pub const USAGE_MAX_FUTURE_SKEW_SECS: i64 = 60;
pub const USAGE_MAX_NAME_CHARS: usize = 80;
pub const USAGE_MAX_TYPE_CHARS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageEventKind {
    ChatOpen,
    FeatureUse,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageEvent {
    pub kind: UsageEventKind,
    pub name: String,
    pub item_type: Option<String>,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageLogStore {
    pub enabled: bool,
    pub events: Vec<UsageEvent>,
}

/// Opt-in App Usage Log (disabled by default; disabling wipes all stored events immediately).
pub struct AppUsageLog {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    lock: Mutex<()>,
}

impl AppUsageLog {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            lock: Mutex::new(()),
        }
    }

    pub async fn set_enabled(&self, enabled: bool) -> CoreResult<()> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<UsageLogStore>(&self.path, true)
            .await?
            .value;
        store.enabled = enabled;
        if !enabled {
            // Toggling off deletes all stored events immediately (Section 7.2.5)
            store.events.clear();
        }
        self.persistence.save_json_atomic(&self.path, &store).await
    }

    pub async fn is_enabled(&self) -> CoreResult<bool> {
        let _guard = self.lock.lock().await;
        Ok(self
            .persistence
            .load_json_resilient::<UsageLogStore>(&self.path, true)
            .await?
            .value
            .enabled)
    }

    pub async fn record_event(
        &self,
        kind: UsageEventKind,
        name: &str,
        item_type: Option<&str>,
        ts: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> CoreResult<bool> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<UsageLogStore>(&self.path, true)
            .await?
            .value;
        if !store.enabled {
            return Ok(false);
        }

        if ts > now + Duration::seconds(USAGE_MAX_FUTURE_SKEW_SECS)
            || ts <= now - Duration::days(USAGE_RETENTION_DAYS)
        {
            return Ok(false);
        }

        let clean_name: String = name.trim().chars().take(USAGE_MAX_NAME_CHARS).collect();
        if clean_name.is_empty() {
            return Ok(false);
        }
        let clean_type = item_type.map(|t| t.trim().chars().take(USAGE_MAX_TYPE_CHARS).collect());

        let retain_cutoff = now - Duration::days(USAGE_RETENTION_DAYS);
        store.events.retain(|e| e.timestamp > retain_cutoff);

        // Deduplicate identical kind + name within 120s
        if store.events.iter().rev().any(|e| {
            e.kind == kind
                && e.name == clean_name
                && (ts - e.timestamp).num_seconds().abs() < USAGE_DEDUP_SECS
        }) {
            return Ok(false);
        }

        store.events.push(UsageEvent {
            kind,
            name: clean_name,
            item_type: clean_type,
            timestamp: ts,
        });
        if store.events.len() > MAX_USAGE_EVENTS {
            let excess = store.events.len() - MAX_USAGE_EVENTS;
            store.events.drain(0..excess);
        }
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(true)
    }

    pub async fn list_events(&self) -> CoreResult<Vec<UsageEvent>> {
        let _guard = self.lock.lock().await;
        Ok(self
            .persistence
            .load_json_resilient::<UsageLogStore>(&self.path, true)
            .await?
            .value
            .events)
    }

    /// Generates daily plain-English digests for completed days prior to `today` (up to `max_days`, <= 14).
    pub async fn daily_digests(
        &self,
        today: NaiveDate,
        max_days: usize,
    ) -> CoreResult<Vec<String>> {
        let _guard = self.lock.lock().await;
        let store = self
            .persistence
            .load_json_resilient::<UsageLogStore>(&self.path, true)
            .await?
            .value;
        if !store.enabled {
            return Ok(Vec::new());
        }

        let cap_days = max_days.min(14);
        let mut by_day: BTreeMap<NaiveDate, Vec<&UsageEvent>> = BTreeMap::new();
        for ev in &store.events {
            let d = ev.timestamp.date_naive();
            if d < today {
                by_day.entry(d).or_default().push(ev);
            }
        }

        let mut digests = Vec::new();
        for (day, evs) in by_day.into_iter().rev().take(cap_days) {
            let mut chats: BTreeMap<&str, Vec<DateTime<Utc>>> = BTreeMap::new();
            let mut features: BTreeMap<&str, Vec<DateTime<Utc>>> = BTreeMap::new();
            for e in evs {
                match e.kind {
                    UsageEventKind::ChatOpen => chats.entry(&e.name).or_default().push(e.timestamp),
                    UsageEventKind::FeatureUse => {
                        features.entry(&e.name).or_default().push(e.timestamp)
                    }
                }
            }
            let mut chat_rank: Vec<(&str, Vec<DateTime<Utc>>)> = chats.into_iter().collect();
            chat_rank.sort_by_key(|(_, ts)| std::cmp::Reverse(ts.len()));
            let mut feat_rank: Vec<(&str, Vec<DateTime<Utc>>)> = features.into_iter().collect();
            feat_rank.sort_by_key(|(_, ts)| std::cmp::Reverse(ts.len()));

            let top_chats: Vec<String> = chat_rank
                .into_iter()
                .take(25)
                .map(|(n, ts)| format!("{n} ({}x)", ts.len()))
                .collect();
            let top_feats: Vec<String> = feat_rank
                .into_iter()
                .take(25)
                .map(|(n, ts)| format!("{n} ({}x)", ts.len()))
                .collect();
            digests.push(format!(
                "{day}: chats=[{}], features=[{}]",
                top_chats.join(", "),
                top_feats.join(", ")
            ));
        }
        Ok(digests)
    }
}
