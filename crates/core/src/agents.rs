use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;

pub const MAX_CUSTOM_AGENTS: usize = 30;
pub const MAX_SCRATCH_AGENTS: usize = 10;
pub const AGENT_NAME_MAX_CHARS: usize = 60;
pub const AGENT_INSTRUCTIONS_MAX_CHARS: usize = 8_000;
pub const INTER_AGENT_ASK_TIMEOUT_SECS: u64 = 300;
pub const STOP_TIMESTAMP_MEMORY_SECS: i64 = 60;

const DEFAULT_AVATARS: [&str; 8] = ["🤖", "🧠", "🛠️", "📡", "🧭", "⚡", "🔍", "📋"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentAvatar {
    pub emoji: String,
    pub palette_index: u8, // 0..=11
    pub shape_index: u8,   // 0..=5
}

impl AgentAvatar {
    #[must_use]
    pub fn deterministic_for(name: &str) -> Self {
        let digest = Sha256::digest(name.as_bytes());
        let emoji = DEFAULT_AVATARS[(digest[0] as usize) % DEFAULT_AVATARS.len()].to_string();
        Self {
            emoji,
            palette_index: digest[1] % 12,
            shape_index: digest[2] % 6,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomAgent {
    pub id: String,
    pub name: String,
    pub instructions: String,
    pub speed_lane: Option<String>,
    pub work_folder_slug: String,
    pub avatar: AgentAvatar,
    pub scratch: bool,
    pub last_conversation_id: Option<String>,
    pub created_at: DateTime<Utc>,
}

impl CustomAgent {
    #[must_use]
    pub fn direct_session_key(&self, chat_id: &str) -> String {
        format!("agent:{}:direct:{chat_id}", self.id)
    }
    #[must_use]
    pub fn automation_session_key(&self, auto_id: &str) -> String {
        format!("agent:{}:auto:{auto_id}", self.id)
    }
    #[must_use]
    pub fn busy_side_session_key(&self, chat_id: &str) -> String {
        format!("agent:{}:side:{chat_id}", self.id)
    }
    #[must_use]
    pub fn group_member_session_key(&self, group_id: &str, chat_id: &str) -> String {
        format!("agent:{}:group:{group_id}:{chat_id}", self.id)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentStore {
    pub saved: Vec<CustomAgent>,
}

/// Manages up to 30 persistent custom agents and up to 10 in-memory scratch agents.
pub struct AgentRegistry {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    saved: Mutex<Vec<CustomAgent>>,
    scratch: Mutex<VecDeque<CustomAgent>>,
    recent_stops: Mutex<BTreeMap<String, DateTime<Utc>>>,
}

impl AgentRegistry {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            saved: Mutex::new(Vec::new()),
            scratch: Mutex::new(VecDeque::with_capacity(MAX_SCRATCH_AGENTS)),
            recent_stops: Mutex::new(BTreeMap::new()),
        }
    }

    pub async fn load(&self) -> CoreResult<()> {
        let store = self
            .persistence
            .load_json_resilient::<AgentStore>(&self.path, true)
            .await?
            .value;
        *self.saved.lock().await = store.saved;
        Ok(())
    }

    pub async fn upsert_saved(
        &self,
        id: Option<&str>,
        name: &str,
        instructions: &str,
        speed_lane: Option<String>,
        avatar: Option<AgentAvatar>,
        now: DateTime<Utc>,
    ) -> CoreResult<CustomAgent> {
        let clean_name = clean_single_line_name(name)?;
        if instructions.chars().count() > AGENT_INSTRUCTIONS_MAX_CHARS {
            return Err(CoreError::InvalidInput(format!(
                "agent instructions exceed {AGENT_INSTRUCTIONS_MAX_CHARS} chars"
            )));
        }

        let mut list = self.saved.lock().await;
        if let Some(existing_id) = id {
            if let Some(pos) = list.iter().position(|a| a.id == existing_id) {
                if list
                    .iter()
                    .any(|a| a.id != existing_id && a.name.eq_ignore_ascii_case(&clean_name))
                {
                    return Err(CoreError::InvalidInput(format!(
                        "agent name '{clean_name}' already exists"
                    )));
                }
                let agent = &mut list[pos];
                agent.name = clean_name;
                agent.instructions = instructions.to_string();
                agent.speed_lane = speed_lane;
                if let Some(av) = avatar {
                    agent.avatar = av;
                }
                let updated = agent.clone();
                self.persistence
                    .save_json_atomic(
                        &self.path,
                        &AgentStore {
                            saved: list.clone(),
                        },
                    )
                    .await?;
                return Ok(updated);
            }
        }

        if list.len() >= MAX_CUSTOM_AGENTS {
            return Err(CoreError::QuotaExceeded(format!(
                "maximum {MAX_CUSTOM_AGENTS} custom agents reached"
            )));
        }
        if list
            .iter()
            .any(|a| a.name.eq_ignore_ascii_case(&clean_name))
        {
            return Err(CoreError::InvalidInput(format!(
                "agent name '{clean_name}' already exists"
            )));
        }

        let new_id = id
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("ag_{}", &Uuid::new_v4().simple().to_string()[..12]));
        let agent = CustomAgent {
            id: new_id,
            work_folder_slug: slugify(&clean_name),
            avatar: avatar.unwrap_or_else(|| AgentAvatar::deterministic_for(&clean_name)),
            name: clean_name,
            instructions: instructions.to_string(),
            speed_lane,
            scratch: false,
            last_conversation_id: None,
            created_at: now,
        };
        list.push(agent.clone());
        self.persistence
            .save_json_atomic(
                &self.path,
                &AgentStore {
                    saved: list.clone(),
                },
            )
            .await?;
        Ok(agent)
    }

    pub async fn create_scratch(
        &self,
        name: &str,
        instructions: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<CustomAgent> {
        let clean_name = clean_single_line_name(name)?;
        if instructions.chars().count() > AGENT_INSTRUCTIONS_MAX_CHARS {
            return Err(CoreError::InvalidInput(
                "scratch agent instructions exceed 8000 chars".into(),
            ));
        }
        let mut scratch = self.scratch.lock().await;
        if scratch.len() >= MAX_SCRATCH_AGENTS {
            scratch.pop_front();
        }
        let agent = CustomAgent {
            id: format!("scratch_{}", &Uuid::new_v4().simple().to_string()[..10]),
            work_folder_slug: slugify(&clean_name),
            avatar: AgentAvatar::deterministic_for(&clean_name),
            name: clean_name,
            instructions: instructions.to_string(),
            speed_lane: None,
            scratch: true,
            last_conversation_id: None,
            created_at: now,
        };
        scratch.push_back(agent.clone());
        Ok(agent)
    }

    pub async fn remove_saved(&self, id_or_name: &str) -> CoreResult<Option<CustomAgent>> {
        let mut list = self.saved.lock().await;
        let Some(pos) = list
            .iter()
            .position(|a| a.id == id_or_name || a.name.eq_ignore_ascii_case(id_or_name))
        else {
            return Ok(None);
        };
        let removed = list.remove(pos);
        self.persistence
            .save_json_atomic(
                &self.path,
                &AgentStore {
                    saved: list.clone(),
                },
            )
            .await?;
        Ok(Some(removed))
    }

    pub async fn get(&self, id_or_name: &str) -> Option<CustomAgent> {
        if let Some(a) = self
            .saved
            .lock()
            .await
            .iter()
            .find(|a| a.id == id_or_name || a.name.eq_ignore_ascii_case(id_or_name))
            .cloned()
        {
            return Some(a);
        }
        self.scratch
            .lock()
            .await
            .iter()
            .find(|a| a.id == id_or_name || a.name.eq_ignore_ascii_case(id_or_name))
            .cloned()
    }

    pub async fn list_visible(&self) -> Vec<CustomAgent> {
        self.saved.lock().await.clone()
    }

    pub async fn scratch_len(&self) -> usize {
        self.scratch.lock().await.len()
    }

    pub async fn record_stop(&self, session_key: &str, now: DateTime<Utc>) {
        let mut stops = self.recent_stops.lock().await;
        let cutoff = now - Duration::seconds(STOP_TIMESTAMP_MEMORY_SECS);
        stops.retain(|_, ts| *ts >= cutoff);
        stops.insert(session_key.to_string(), now);
    }

    pub async fn was_recently_stopped(&self, session_key: &str, now: DateTime<Utc>) -> bool {
        let mut stops = self.recent_stops.lock().await;
        let cutoff = now - Duration::seconds(STOP_TIMESTAMP_MEMORY_SECS);
        stops.retain(|_, ts| *ts >= cutoff);
        stops.contains_key(session_key)
    }
}

fn clean_single_line_name(raw: &str) -> CoreResult<String> {
    let clean: String = raw
        .replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if clean.is_empty() || clean.chars().count() > AGENT_NAME_MAX_CHARS {
        return Err(CoreError::InvalidInput(format!(
            "agent name must be 1..={AGENT_NAME_MAX_CHARS} chars"
        )));
    }
    Ok(clean)
}

fn slugify(name: &str) -> String {
    let mut s: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    s.trim_matches('-').to_string()
}
