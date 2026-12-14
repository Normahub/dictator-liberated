use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::agents::{AgentAvatar, AgentRegistry};
use crate::error::{CoreError, CoreResult};
use crate::persistence::PersistenceManager;

pub const MAX_GROUPS: usize = 20;
pub const MAX_GROUP_MEMBERS: usize = 8;
pub const GROUP_ROUND1_MAX_CONCURRENT: usize = 4;
pub const GROUP_NOTE_MAX_CHARS: usize = 1_500;
pub const GROUP_ROUND2_TOTAL_MAX_CHARS: usize = 8_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MultiAgentGroup {
    pub id: String,
    pub name: String,
    pub member_agent_ids: Vec<String>, // First is lead; 1..=8 unique visible non-scratch
    pub discussion_enabled: bool,
    pub summary_enabled: bool,
    pub avatar: AgentAvatar,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupStore {
    pub groups: Vec<MultiAgentGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupMemberReply {
    pub agent_id: String,
    pub agent_name: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupTurnResult {
    pub targeted_agent_ids: Vec<String>,
    pub round1_replies: Vec<GroupMemberReply>,
    pub round2_replies: Vec<GroupMemberReply>,
    pub lead_summary: Option<String>,
}

/// Multi-agent group manager (`<= 20` groups, `1..=8` members, Round 1 / Round 2 / Lead Summary).
pub struct GroupManager {
    path: PathBuf,
    persistence: Arc<PersistenceManager>,
    groups: Mutex<Vec<MultiAgentGroup>>,
}

impl GroupManager {
    #[must_use]
    pub fn new(path: PathBuf, persistence: Arc<PersistenceManager>) -> Self {
        Self {
            path,
            persistence,
            groups: Mutex::new(Vec::new()),
        }
    }

    pub async fn load(&self) -> CoreResult<()> {
        let store = self
            .persistence
            .load_json_resilient::<GroupStore>(&self.path, true)
            .await?
            .value;
        *self.groups.lock().await = store.groups;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_group(
        &self,
        agents: &AgentRegistry,
        id: Option<&str>,
        name: &str,
        member_agent_ids: Vec<String>,
        discussion_enabled: bool,
        summary_enabled: bool,
        avatar: Option<AgentAvatar>,
    ) -> CoreResult<MultiAgentGroup> {
        let clean_name = name.trim().to_string();
        if clean_name.is_empty() {
            return Err(CoreError::InvalidInput("group name cannot be empty".into()));
        }

        // Validate 1..=8 unique visible non-scratch members
        if member_agent_ids.is_empty() || member_agent_ids.len() > MAX_GROUP_MEMBERS {
            return Err(CoreError::InvalidInput(format!(
                "group must have 1..={MAX_GROUP_MEMBERS} members"
            )));
        }
        let mut seen = BTreeSet::new();
        for mid in &member_agent_ids {
            if !seen.insert(mid.clone()) {
                return Err(CoreError::InvalidInput(format!(
                    "duplicate member agent '{mid}' in group"
                )));
            }
            let ag = agents
                .get(mid)
                .await
                .ok_or_else(|| CoreError::NotFound(format!("unknown agent '{mid}'")))?;
            if ag.scratch {
                return Err(CoreError::InvalidInput(
                    "scratch agents cannot join persistent groups".into(),
                ));
            }
        }

        let mut list = self.groups.lock().await;
        if let Some(existing_id) = id {
            if let Some(pos) = list.iter().position(|g| g.id == existing_id) {
                if list
                    .iter()
                    .any(|g| g.id != existing_id && g.name.eq_ignore_ascii_case(&clean_name))
                {
                    return Err(CoreError::InvalidInput(format!(
                        "group name '{clean_name}' already exists"
                    )));
                }
                let grp = &mut list[pos];
                grp.name = clean_name;
                grp.member_agent_ids = member_agent_ids;
                grp.discussion_enabled = discussion_enabled;
                grp.summary_enabled = summary_enabled;
                if let Some(av) = avatar {
                    grp.avatar = av;
                }
                let updated = grp.clone();
                self.persistence
                    .save_json_atomic(
                        &self.path,
                        &GroupStore {
                            groups: list.clone(),
                        },
                    )
                    .await?;
                return Ok(updated);
            }
        }

        if list.len() >= MAX_GROUPS {
            return Err(CoreError::QuotaExceeded(format!(
                "maximum {MAX_GROUPS} multi-agent groups reached"
            )));
        }
        if list
            .iter()
            .any(|g| g.name.eq_ignore_ascii_case(&clean_name))
        {
            return Err(CoreError::InvalidInput(format!(
                "group name '{clean_name}' already exists"
            )));
        }

        let grp = MultiAgentGroup {
            id: id
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("grp_{}", &Uuid::new_v4().simple().to_string()[..12])),
            avatar: avatar.unwrap_or_else(|| AgentAvatar::deterministic_for(&clean_name)),
            name: clean_name,
            member_agent_ids,
            discussion_enabled,
            summary_enabled,
        };
        list.push(grp.clone());
        self.persistence
            .save_json_atomic(
                &self.path,
                &GroupStore {
                    groups: list.clone(),
                },
            )
            .await?;
        Ok(grp)
    }

    pub async fn remove_group(&self, id: &str) -> CoreResult<bool> {
        let mut list = self.groups.lock().await;
        let before = list.len();
        list.retain(|g| g.id != id);
        let removed = list.len() != before;
        if removed {
            self.persistence
                .save_json_atomic(
                    &self.path,
                    &GroupStore {
                        groups: list.clone(),
                    },
                )
                .await?;
        }
        Ok(removed)
    }

    /// Cascades agent deletion across all groups, removing empty groups. Returns removed group count.
    pub async fn cascade_remove_agent(&self, agent_id: &str) -> CoreResult<usize> {
        let mut list = self.groups.lock().await;
        let before = list.len();
        for g in list.iter_mut() {
            g.member_agent_ids.retain(|m| m != agent_id);
        }
        list.retain(|g| !g.member_agent_ids.is_empty());
        let removed_groups = before - list.len();
        self.persistence
            .save_json_atomic(
                &self.path,
                &GroupStore {
                    groups: list.clone(),
                },
            )
            .await?;
        Ok(removed_groups)
    }

    pub async fn list(&self) -> Vec<MultiAgentGroup> {
        self.groups.lock().await.clone()
    }

    /// Targeting priority (Section 8.4):
    /// explicit target IDs -> all/everyone -> longest-first @mention -> replied-to agent -> broadcast.
    #[must_use]
    pub fn resolve_targets(
        group: &MultiAgentGroup,
        member_names: &[(String, String)], // (id, name)
        explicit_target_ids: Option<&[String]>,
        message_text: &str,
        replied_to_agent_id: Option<&str>,
    ) -> Vec<String> {
        if let Some(ids) = explicit_target_ids {
            let filtered: Vec<String> = group
                .member_agent_ids
                .iter()
                .filter(|id| ids.contains(id))
                .cloned()
                .collect();
            if !filtered.is_empty() {
                return filtered;
            }
        }

        let lower = message_text.to_ascii_lowercase();
        if lower.contains("@all") || lower.contains("@everyone") {
            return group.member_agent_ids.clone();
        }

        // Longest-first @mention matching
        let mut sorted_names = member_names.to_vec();
        sorted_names.sort_by_key(|(_, n)| std::cmp::Reverse(n.len()));
        let mut mentioned = Vec::new();
        for (id, name) in sorted_names {
            let pat = format!("@{}", name.to_ascii_lowercase());
            if lower.contains(&pat)
                && group.member_agent_ids.contains(&id)
                && !mentioned.contains(&id)
            {
                mentioned.push(id);
            }
        }
        if !mentioned.is_empty() {
            return mentioned;
        }

        if let Some(rep) = replied_to_agent_id {
            if group.member_agent_ids.iter().any(|m| m == rep) {
                return vec![rep.to_string()];
            }
        }

        group.member_agent_ids.clone()
    }

    /// Executes Round 1 (`<= 4` concurrent), optional Round 2 discussion (`>= 2` answered, `<= 1500` each / `8000` total),
    /// and optional Lead Summary (`>= 2` answered).
    pub async fn run_group_turn<F, Fut>(
        group: &MultiAgentGroup,
        member_names: &[(String, String)],
        targeted_ids: &[String],
        prompt: &str,
        invoke_member: F,
    ) -> CoreResult<GroupTurnResult>
    where
        F: Fn(String, String, u8) -> Fut + Send + Sync,
        Fut: std::future::Future<Output = CoreResult<String>> + Send + 'static,
    {
        let name_for = |id: &str| {
            member_names
                .iter()
                .find(|(mid, _)| mid == id)
                .map_or_else(|| id.to_string(), |(_, n)| n.clone())
        };

        // Round 1 (batches of <= 4 concurrent via tokio::task::JoinSet)
        let mut round1_replies = Vec::new();
        for chunk in targeted_ids.chunks(GROUP_ROUND1_MAX_CONCURRENT) {
            let mut join_set = tokio::task::JoinSet::new();
            for (idx, id) in chunk.iter().enumerate() {
                let id_c = id.clone();
                let agent_name = name_for(&id_c);
                let p_c = prompt.to_string();
                let fut = invoke_member(id_c.clone(), p_c, 1);
                join_set.spawn(async move {
                    let txt = fut.await?;
                    Ok::<(usize, GroupMemberReply), CoreError>((
                        idx,
                        GroupMemberReply {
                            agent_id: id_c,
                            agent_name,
                            text: clip_chars(&txt, GROUP_NOTE_MAX_CHARS),
                        },
                    ))
                });
            }
            let mut batch_replies = Vec::new();
            while let Some(joined) = join_set.join_next().await {
                if let Ok(Ok((idx, rep))) = joined {
                    batch_replies.push((idx, rep));
                }
            }
            batch_replies.sort_by_key(|(idx, _)| *idx);
            for (_, rep) in batch_replies {
                round1_replies.push(rep);
            }
        }

        // Round 2 discussion
        let mut round2_replies = Vec::new();
        if group.discussion_enabled && round1_replies.len() >= 2 {
            let notes_block: String = round1_replies
                .iter()
                .map(|r| format!("[{}]: {}", r.agent_name, r.text))
                .collect::<Vec<_>>()
                .join("\n");
            let mut total_chars = 0_usize;
            for rep in &round1_replies {
                if total_chars >= GROUP_ROUND2_TOTAL_MAX_CHARS {
                    break;
                }
                let r2_prompt =
                    format!("Discuss peers' Round 1 notes:\n{notes_block}\nOriginal: {prompt}");
                if let Ok(txt) = invoke_member(rep.agent_id.clone(), r2_prompt, 2).await {
                    let clipped = clip_chars(
                        &txt,
                        GROUP_NOTE_MAX_CHARS.min(GROUP_ROUND2_TOTAL_MAX_CHARS - total_chars),
                    );
                    total_chars += clipped.chars().count();
                    round2_replies.push(GroupMemberReply {
                        agent_id: rep.agent_id.clone(),
                        agent_name: rep.agent_name.clone(),
                        text: clipped,
                    });
                }
            }
        }

        // Lead summary
        let lead_summary = if group.summary_enabled && round1_replies.len() >= 2 {
            if let Some(lead_id) = group.member_agent_ids.first() {
                let synth_input = format!(
                    "Synthesize group discussion for lead summary.\nRound 1: {:?}\nRound 2: {:?}",
                    round1_replies, round2_replies
                );
                invoke_member(lead_id.clone(), synth_input, 3).await.ok()
            } else {
                None
            }
        } else {
            None
        };

        Ok(GroupTurnResult {
            targeted_agent_ids: targeted_ids.to_vec(),
            round1_replies,
            round2_replies,
            lead_summary,
        })
    }
}

fn clip_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}
