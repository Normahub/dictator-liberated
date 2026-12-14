use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;

pub const MAX_OPEN_MISSIONS: usize = 20;
pub const MAX_CONTACTS_PER_MISSION: usize = 40;
pub const MAX_MISSION_LOG_EVENTS: usize = 200;
pub const MAX_MISSION_FOLLOWUPS_PER_CONTACT: u32 = 3;
pub const MAX_MISSION_CONSECUTIVE_FAILED_WAKES: u32 = 3;
pub const MISSION_FOLLOWUP_MAX_MINUTES: i64 = 86_400; // 60 days

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MissionKind {
    Outreach,
    Booking,
    Staff,
    Purchase,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MissionAutonomy {
    Draft,
    Send,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionState {
    Active,
    Waiting,
    NeedsUser,
    Completed,
    Cancelled,
}

impl MissionState {
    #[must_use]
    pub fn is_open(self) -> bool {
        matches!(self, Self::Active | Self::Waiting | Self::NeedsUser)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionContactStatus {
    New,
    Contacted,
    Replied,
    Offer,
    Negotiating,
    Accepted,
    Declined,
    Booked,
    Assigned,
    Acknowledged,
    InProgress,
    Reported,
    Done,
    Overdue,
    NoAnswer,
}

impl MissionContactStatus {
    #[must_use]
    pub fn resets_followup_counter(self) -> bool {
        matches!(
            self,
            Self::Replied
                | Self::Offer
                | Self::Negotiating
                | Self::Accepted
                | Self::Declined
                | Self::Booked
                | Self::Assigned
                | Self::Acknowledged
                | Self::InProgress
                | Self::Reported
                | Self::Done
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionContact {
    pub id: String,
    pub label: String,
    pub status: MissionContactStatus,
    pub followups_sent: u32,
    pub next_followup_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mission {
    pub id: String,
    pub title: String,
    pub kind: MissionKind,
    pub autonomy: MissionAutonomy,
    pub state: MissionState,
    pub eval_mission: bool,
    pub contacts: Vec<MissionContact>,
    pub log_events: Vec<String>,
    pub consecutive_failed_wakes: u32,
    pub followups_paused: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MissionStore {
    pub missions: Vec<Mission>,
}

/// Manages multi-step, multi-contact missions (`max 20` open, `40` contacts/mission, `3` follow-ups).
pub struct MissionManager {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    lock: Mutex<()>,
}

impl MissionManager {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            lock: Mutex::new(()),
        }
    }

    pub async fn create_mission(
        &self,
        title: &str,
        kind: MissionKind,
        autonomy: MissionAutonomy,
        eval_mission: bool,
        now: DateTime<Utc>,
    ) -> CoreResult<Mission> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<MissionStore>(&self.path, true)
            .await?
            .value;

        let open_count = store.missions.iter().filter(|m| m.state.is_open()).count();
        if open_count >= MAX_OPEN_MISSIONS {
            return Err(CoreError::QuotaExceeded(format!(
                "open mission cap ({MAX_OPEN_MISSIONS}) reached"
            )));
        }

        let mission = Mission {
            id: format!("msn_{}", &Uuid::new_v4().simple().to_string()[..10]),
            title: title.trim().to_string(),
            kind,
            autonomy,
            state: MissionState::Active,
            eval_mission,
            contacts: Vec::new(),
            log_events: vec![format!("{} Mission created", now.to_rfc3339())],
            consecutive_failed_wakes: 0,
            followups_paused: false,
            created_at: now,
        };
        store.missions.push(mission.clone());
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(mission)
    }

    pub async fn add_contact(&self, mission_id: &str, label: &str) -> CoreResult<MissionContact> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<MissionStore>(&self.path, true)
            .await?
            .value;
        let m = store
            .missions
            .iter_mut()
            .find(|m| m.id == mission_id)
            .ok_or_else(|| CoreError::NotFound(format!("mission '{mission_id}' not found")))?;

        if m.contacts.len() >= MAX_CONTACTS_PER_MISSION {
            return Err(CoreError::QuotaExceeded(format!(
                "mission contact cap ({MAX_CONTACTS_PER_MISSION}) reached"
            )));
        }
        let contact = MissionContact {
            id: format!("cnt_{}", &Uuid::new_v4().simple().to_string()[..8]),
            label: label.trim().to_string(),
            status: MissionContactStatus::New,
            followups_sent: 0,
            next_followup_at: None,
        };
        m.contacts.push(contact.clone());
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(contact)
    }

    pub async fn schedule_followup(
        &self,
        mission_id: &str,
        contact_id: &str,
        delay_minutes: i64,
        now: DateTime<Utc>,
    ) -> CoreResult<()> {
        if !(0..=MISSION_FOLLOWUP_MAX_MINUTES).contains(&delay_minutes) {
            return Err(CoreError::InvalidInput(format!(
                "follow-up delay must be 0..={MISSION_FOLLOWUP_MAX_MINUTES} minutes"
            )));
        }
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<MissionStore>(&self.path, true)
            .await?
            .value;
        let m = store
            .missions
            .iter_mut()
            .find(|m| m.id == mission_id)
            .ok_or_else(|| CoreError::NotFound("mission not found".into()))?;
        let c = m
            .contacts
            .iter_mut()
            .find(|c| c.id == contact_id)
            .ok_or_else(|| CoreError::NotFound("contact not found".into()))?;
        if c.followups_sent >= MAX_MISSION_FOLLOWUPS_PER_CONTACT {
            return Err(CoreError::QuotaExceeded(
                "max 3 follow-ups per contact reached".into(),
            ));
        }
        c.followups_sent += 1;
        c.next_followup_at = Some(now + Duration::minutes(delay_minutes));
        self.persistence.save_json_atomic(&self.path, &store).await
    }

    pub async fn update_contact_status(
        &self,
        mission_id: &str,
        contact_id: &str,
        status: MissionContactStatus,
    ) -> CoreResult<()> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<MissionStore>(&self.path, true)
            .await?
            .value;
        let m = store
            .missions
            .iter_mut()
            .find(|m| m.id == mission_id)
            .ok_or_else(|| CoreError::NotFound("mission not found".into()))?;
        let c = m
            .contacts
            .iter_mut()
            .find(|c| c.id == contact_id)
            .ok_or_else(|| CoreError::NotFound("contact not found".into()))?;
        c.status = status;
        if status.resets_followup_counter() {
            c.followups_sent = 0;
        }
        self.persistence.save_json_atomic(&self.path, &store).await
    }

    pub async fn record_wake_failure(
        &self,
        mission_id: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<bool> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<MissionStore>(&self.path, true)
            .await?
            .value;
        let m = store
            .missions
            .iter_mut()
            .find(|m| m.id == mission_id)
            .ok_or_else(|| CoreError::NotFound("mission not found".into()))?;
        m.consecutive_failed_wakes += 1;
        m.log_events.push(format!(
            "{} Wake failure #{}",
            now.to_rfc3339(),
            m.consecutive_failed_wakes
        ));
        if m.log_events.len() > MAX_MISSION_LOG_EVENTS {
            let excess = m.log_events.len() - MAX_MISSION_LOG_EVENTS;
            m.log_events.drain(0..excess);
        }
        if m.consecutive_failed_wakes >= MAX_MISSION_CONSECUTIVE_FAILED_WAKES {
            m.followups_paused = true;
        }
        let paused = m.followups_paused;
        self.persistence
            .save_json_atomic(&self.path, &store)
            .await?;
        Ok(paused)
    }

    pub async fn close_mission(
        &self,
        mission_id: &str,
        final_state: MissionState,
    ) -> CoreResult<()> {
        let _guard = self.lock.lock().await;
        let mut store = self
            .persistence
            .load_json_resilient::<MissionStore>(&self.path, true)
            .await?
            .value;
        if let Some(pos) = store.missions.iter().position(|m| m.id == mission_id) {
            if store.missions[pos].eval_mission {
                store.missions.remove(pos);
            } else {
                store.missions[pos].state = final_state;
            }
            self.persistence
                .save_json_atomic(&self.path, &store)
                .await?;
        }
        Ok(())
    }

    pub async fn list(&self) -> CoreResult<Vec<Mission>> {
        let _guard = self.lock.lock().await;
        Ok(self
            .persistence
            .load_json_resilient::<MissionStore>(&self.path, true)
            .await?
            .value
            .missions)
    }
}
