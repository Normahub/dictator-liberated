use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

pub const DEFAULT_MAX_MESSAGES_PER_READ: usize = 30;
pub const MIN_MESSAGES_PER_READ: usize = 1;
pub const MAX_MESSAGES_PER_READ: usize = 100;
pub const CACHE_TTL_SECS: i64 = 1_800; // 30 minutes
pub const MAX_CACHED_CHATS: usize = 100;
pub const MAX_CACHED_CONTACTS: usize = 500;

/// Clamps requested message batch size to `[1, 100]` (default `30`), bounded by `policy_cap`.
#[must_use]
pub fn clamp_messages_per_read(requested: Option<usize>, policy_cap: Option<usize>) -> usize {
    let cap = policy_cap
        .unwrap_or(DEFAULT_MAX_MESSAGES_PER_READ)
        .clamp(MIN_MESSAGES_PER_READ, MAX_MESSAGES_PER_READ);
    match requested {
        Some(n) => n
            .min(cap)
            .clamp(MIN_MESSAGES_PER_READ, MAX_MESSAGES_PER_READ),
        None => cap,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedDialogEntry {
    pub chat_id: i64,
    pub title: String,
    pub username: Option<String>,
    pub unread_count: u32,
    pub folder_id: Option<i32>,
    pub is_channel: bool,
    pub is_group: bool,
    pub is_user: bool,
    #[serde(default)]
    pub is_contact: bool,
    #[serde(default)]
    pub is_bot: bool,
    #[serde(default)]
    pub chat_type: String,
    pub topic_titles: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedContactEntry {
    pub user_id: i64,
    pub first_name: String,
    pub last_name: Option<String>,
    pub username: Option<String>,
    pub phone_masked: Option<String>,
}

#[derive(Debug, Clone)]
struct TimedSlot<T> {
    fetched_at: DateTime<Utc>,
    items: Vec<T>,
}

/// 30-minute TTL anti-spam read cache capping dialogs at 100 and contacts at 500.
#[derive(Debug, Default)]
pub struct AntiSpamReadCache {
    dialogs: Mutex<Option<TimedSlot<CachedDialogEntry>>>,
    contacts: Mutex<Option<TimedSlot<CachedContactEntry>>>,
}

impl AntiSpamReadCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn get_dialogs(&self, now: DateTime<Utc>) -> Option<Vec<CachedDialogEntry>> {
        let guard = self.dialogs.lock().await;
        let slot = guard.as_ref()?;
        if now < slot.fetched_at + Duration::seconds(CACHE_TTL_SECS) {
            Some(slot.items.clone())
        } else {
            None
        }
    }

    pub async fn put_dialogs(&self, mut items: Vec<CachedDialogEntry>, now: DateTime<Utc>) {
        items.truncate(MAX_CACHED_CHATS);
        *self.dialogs.lock().await = Some(TimedSlot {
            fetched_at: now,
            items,
        });
    }

    pub async fn get_contacts(&self, now: DateTime<Utc>) -> Option<Vec<CachedContactEntry>> {
        let guard = self.contacts.lock().await;
        let slot = guard.as_ref()?;
        if now < slot.fetched_at + Duration::seconds(CACHE_TTL_SECS) {
            Some(slot.items.clone())
        } else {
            None
        }
    }

    pub async fn put_contacts(&self, mut items: Vec<CachedContactEntry>, now: DateTime<Utc>) {
        items.truncate(MAX_CACHED_CONTACTS);
        *self.contacts.lock().await = Some(TimedSlot {
            fetched_at: now,
            items,
        });
    }

    pub async fn invalidate(&self) {
        *self.dialogs.lock().await = None;
        *self.contacts.lock().await = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_max_messages_per_read_1_to_100_default_30() {
        assert_eq!(clamp_messages_per_read(None, None), 30);
        assert_eq!(clamp_messages_per_read(Some(0), None), 1);
        assert_eq!(clamp_messages_per_read(Some(250), Some(100)), 100);
        assert_eq!(clamp_messages_per_read(Some(50), Some(20)), 20);
        assert_eq!(clamp_messages_per_read(Some(15), Some(60)), 15);
    }

    #[tokio::test]
    async fn enforces_30m_ttl_and_100_chats_500_contacts_caps() {
        let cache = AntiSpamReadCache::new();
        let now = Utc::now();

        let dialogs: Vec<CachedDialogEntry> = (0..150)
            .map(|i| CachedDialogEntry {
                chat_id: 1000 + i,
                title: format!("Chat {i}"),
                username: None,
                unread_count: 1,
                folder_id: None,
                is_channel: false,
                is_group: false,
                is_user: true,
                is_contact: false,
                is_bot: false,
                chat_type: "user".into(),
                topic_titles: Vec::new(),
            })
            .collect();
        cache.put_dialogs(dialogs, now).await;

        let got = cache
            .get_dialogs(now + Duration::seconds(60))
            .await
            .unwrap();
        assert_eq!(got.len(), MAX_CACHED_CHATS);

        // Expired at 1800s
        assert!(cache
            .get_dialogs(now + Duration::seconds(CACHE_TTL_SECS))
            .await
            .is_none());

        let contacts: Vec<CachedContactEntry> = (0..700)
            .map(|i| CachedContactEntry {
                user_id: 2000 + i,
                first_name: format!("User {i}"),
                last_name: None,
                username: None,
                phone_masked: None,
            })
            .collect();
        cache.put_contacts(contacts, now).await;
        let got_c = cache
            .get_contacts(now + Duration::seconds(1799))
            .await
            .unwrap();
        assert_eq!(got_c.len(), MAX_CACHED_CONTACTS);
    }
}
