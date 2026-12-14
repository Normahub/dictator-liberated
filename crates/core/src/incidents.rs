use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::CoreResult;
use crate::persistence::PersistenceManager;

pub const MAX_INCIDENTS: usize = 20;
pub const INCIDENT_COALESCE_SECS: i64 = 600; // 10 minutes

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incident {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub occurrence_count: u32,
    pub first_seen: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
    pub resolved: bool,
    pub lasting: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentStore {
    pub incidents: Vec<Incident>,
}

/// Persistent incident tracker (max 20 incidents, 10-minute coalescing).
pub struct IncidentTracker {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    lock: Mutex<()>,
}

impl IncidentTracker {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            lock: Mutex::new(()),
        }
    }

    pub async fn list(&self) -> CoreResult<Vec<Incident>> {
        let _guard = self.lock.lock().await;
        let loaded = self
            .persistence
            .load_json_resilient::<IncidentStore>(&self.path, true)
            .await?;
        Ok(loaded.value.incidents)
    }

    pub async fn record(&self, title: &str, detail: &str, lasting: bool) -> CoreResult<Incident> {
        self.record_at(title, detail, lasting, Utc::now()).await
    }

    pub async fn record_at(
        &self,
        title: &str,
        detail: &str,
        lasting: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<Incident> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<IncidentStore>(&self.path, true)
            .await?
            .value;

        let window = Duration::seconds(INCIDENT_COALESCE_SECS);
        if let Some(existing) = store
            .incidents
            .iter_mut()
            .rev()
            .find(|inc| !inc.resolved && inc.title == title && (now - inc.last_seen) <= window)
        {
            existing.occurrence_count = existing.occurrence_count.saturating_add(1);
            existing.last_seen = now;
            if !detail.is_empty() {
                existing.detail = detail.to_string();
            }
            existing.lasting |= lasting;
            let updated = existing.clone();
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
            return Ok(updated);
        }

        let incident = Incident {
            id: Uuid::new_v4().to_string(),
            title: title.to_string(),
            detail: detail.to_string(),
            occurrence_count: 1,
            first_seen: now,
            last_seen: now,
            resolved: false,
            lasting,
        };
        store.incidents.push(incident.clone());
        if store.incidents.len() > MAX_INCIDENTS {
            let excess = store.incidents.len() - MAX_INCIDENTS;
            store.incidents.drain(0..excess);
        }
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(incident)
    }

    /// Entering `Ready` or `Provisioning` auto-resolves non-lasting incidents; lasting incidents stay until dismissed.
    pub async fn auto_resolve_non_lasting(&self) -> CoreResult<usize> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<IncidentStore>(&self.path, true)
            .await?
            .value;
        let mut changed = 0;
        for inc in &mut store.incidents {
            if !inc.resolved && !inc.lasting {
                inc.resolved = true;
                changed += 1;
            }
        }
        if changed > 0 {
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(changed)
    }

    pub async fn dismiss(&self, id: &str) -> CoreResult<bool> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<IncidentStore>(&self.path, true)
            .await?
            .value;
        let before = store.incidents.len();
        store.incidents.retain(|i| i.id != id);
        let removed = store.incidents.len() != before;
        if removed {
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(removed)
    }

    pub async fn dismiss_all(&self) -> CoreResult<()> {
        let _guard = self.lock.lock().await;
        self.persistence
            .save_json_atomic(&self.path, &IncidentStore::default())
            .await
    }
}
