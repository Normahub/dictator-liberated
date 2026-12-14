use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use dictator_liberated_platform_common::{NotesAdapter, PlatformError, RemindersAdapter};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::error::{CoreError, CoreResult};

pub const PIM_CONTACTS_PAGE_SIZE: usize = 25;
pub const PIM_CALENDARS_PAGE_SIZE: usize = 50;
pub const CONTACT_MAX_LIST_ITEMS: usize = 20;
pub const CONTACT_MAX_STRING_BYTES: usize = 512;
pub const CALENDAR_MAX_FREE_TIME_CALENDARS: usize = 50;
pub const CALENDAR_NATIVE_MAX_RANGE_YEARS: i64 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OsPermissionStatus {
    Undetermined,
    Denied,
    Granted,
    Inactive,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PimConnectionState {
    pub permission: OsPermissionStatus,
    pub connection_timestamp: i64,
}

impl PimConnectionState {
    pub fn ensure_granted(&self) -> CoreResult<()> {
        if self.permission != OsPermissionStatus::Granted {
            return Err(CoreError::Security(format!(
                "PIM permission not granted ({:?})",
                self.permission
            )));
        }
        Ok(())
    }
}

/// Ticket captured prior to user confirmation so post-approval execution can verify
/// that OS permission and `connection_timestamp` did not drift.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PimWriteTicket {
    pub domain: String,
    pub preview_summary: String,
    pub captured_connection_timestamp: i64,
    pub approved: bool,
}

impl PimWriteTicket {
    pub fn verify_post_approval(&self, current: &PimConnectionState) -> CoreResult<()> {
        if !self.approved {
            return Err(CoreError::Security(
                "PIM mutation rejected: user confirmation not approved".into(),
            ));
        }
        current.ensure_granted()?;
        if current.connection_timestamp != self.captured_connection_timestamp {
            return Err(CoreError::Security(format!(
                "PIM connection_timestamp drifted after approval ({} -> {})",
                self.captured_connection_timestamp, current.connection_timestamp
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactRecord {
    pub id: String,
    pub prefix: Option<String>,
    pub given_name: Option<String>,
    pub middle_name: Option<String>,
    pub family_name: Option<String>,
    pub suffix: Option<String>,
    pub nickname: Option<String>,
    pub organization: Option<String>,
    pub job_title: Option<String>,
    pub birthday: Option<String>, // YYYY-MM-DD or --MM-DD
    pub phones: Vec<String>,
    pub emails: Vec<String>,
    pub addresses: Vec<String>,
    pub groups: Vec<String>,
    pub revision_etag: String,
}

impl ContactRecord {
    pub fn validate(&self) -> CoreResult<()> {
        for field in [
            self.prefix.as_deref(),
            self.given_name.as_deref(),
            self.middle_name.as_deref(),
            self.family_name.as_deref(),
            self.suffix.as_deref(),
            self.nickname.as_deref(),
            self.organization.as_deref(),
            self.job_title.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if field.len() > CONTACT_MAX_STRING_BYTES {
                return Err(CoreError::InvalidInput(
                    "contact name field exceeds 512 bytes".into(),
                ));
            }
        }
        if self.phones.len() > CONTACT_MAX_LIST_ITEMS
            || self.emails.len() > CONTACT_MAX_LIST_ITEMS
            || self.addresses.len() > CONTACT_MAX_LIST_ITEMS
        {
            return Err(CoreError::InvalidInput(format!(
                "contact phones/emails/addresses capped at {CONTACT_MAX_LIST_ITEMS} items"
            )));
        }
        if let Some(bday) = &self.birthday {
            if !is_valid_gregorian_birthday(bday) {
                return Err(CoreError::InvalidInput(format!(
                    "invalid birthday '{bday}' (expected YYYY-MM-DD or --MM-DD)"
                )));
            }
        }
        Ok(())
    }
}

fn is_valid_gregorian_birthday(raw: &str) -> bool {
    if let Some(rest) = raw.strip_prefix("--") {
        let parts: Vec<&str> = rest.split('-').collect();
        if parts.len() != 2 || parts[0].len() != 2 || parts[1].len() != 2 {
            return false;
        }
        let Ok(m) = parts[0].parse::<u32>() else {
            return false;
        };
        let Ok(d) = parts[1].parse::<u32>() else {
            return false;
        };
        (1..=12).contains(&m) && (1..=31).contains(&d)
    } else {
        chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d").is_ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalendarBackendKind {
    NativeOs,
    GoogleCalendar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecurrenceSpan {
    Single,
    Future,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEventInput {
    pub calendar_id: String,
    pub title: String,
    pub start_iso: String,
    pub end_iso: String,
    pub timezone_iana: Option<String>,
    pub has_alarm: bool,
    pub recurrence_rule: Option<String>,
    pub span: Option<RecurrenceSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEventRecord {
    pub event_id: String,
    pub input: CalendarEventInput,
    pub snapshot_etag: String,
}

/// Mandatory cross-platform Contacts contract (EDS / CardDAV / Windows Contacts).
#[async_trait]
pub trait PimContactsBackend: Send + Sync {
    async fn connection_state(&self) -> PimConnectionState;
    async fn search(&self, query: &str, page: usize) -> CoreResult<Vec<ContactRecord>>;
    async fn list_groups(&self) -> CoreResult<Vec<String>>;
    async fn create(&self, contact: ContactRecord) -> CoreResult<ContactRecord>;
    async fn update(
        &self,
        contact: ContactRecord,
        expected_etag: &str,
    ) -> CoreResult<ContactRecord>;
    async fn delete(&self, id: &str, expected_etag: &str) -> CoreResult<()>;
}

/// Mandatory cross-platform Calendars contract (EDS / CalDAV / Outlook / Google Calendar OAuth).
#[async_trait]
pub trait PimCalendarBackend: Send + Sync {
    fn backend_kind(&self) -> CalendarBackendKind;
    async fn connection_state(&self) -> PimConnectionState;
    async fn list_calendars(&self, page: usize) -> CoreResult<Vec<String>>;
    async fn list_events(
        &self,
        calendar_id: Option<&str>,
        start_iso: &str,
        end_iso: &str,
    ) -> CoreResult<Vec<CalendarEventRecord>>;
    async fn find_free_time(
        &self,
        calendar_ids: &[String],
        start_iso: &str,
        end_iso: &str,
    ) -> CoreResult<Vec<(String, String)>>;
    async fn create_event(&self, input: CalendarEventInput) -> CoreResult<CalendarEventRecord>;
    async fn update_event(
        &self,
        event_id: &str,
        input: CalendarEventInput,
        expected_etag: &str,
    ) -> CoreResult<CalendarEventRecord>;
    async fn delete_event(
        &self,
        event_id: &str,
        span: Option<RecurrenceSpan>,
        expected_etag: &str,
    ) -> CoreResult<()>;
}

/// Deterministic in-memory Contacts backend for cross-platform core & mock testing.
pub struct InMemoryContactsBackend {
    state: Mutex<PimConnectionState>,
    records: Mutex<BTreeMap<String, ContactRecord>>,
    next_id: Mutex<u64>,
}

impl InMemoryContactsBackend {
    #[must_use]
    pub fn new(connection_timestamp: i64) -> Self {
        Self {
            state: Mutex::new(PimConnectionState {
                permission: OsPermissionStatus::Granted,
                connection_timestamp,
            }),
            records: Mutex::new(BTreeMap::new()),
            next_id: Mutex::new(1),
        }
    }

    pub async fn bump_connection_timestamp(&self, new_ts: i64) {
        self.state.lock().await.connection_timestamp = new_ts;
    }

    pub async fn set_permission(&self, perm: OsPermissionStatus) {
        self.state.lock().await.permission = perm;
    }
}

#[async_trait]
impl PimContactsBackend for InMemoryContactsBackend {
    async fn connection_state(&self) -> PimConnectionState {
        self.state.lock().await.clone()
    }

    async fn search(&self, query: &str, page: usize) -> CoreResult<Vec<ContactRecord>> {
        self.state.lock().await.ensure_granted()?;
        let q = query.trim().to_ascii_lowercase();
        let map = self.records.lock().await;
        let filtered: Vec<ContactRecord> = map
            .values()
            .filter(|c| {
                q.is_empty()
                    || c.given_name
                        .as_deref()
                        .is_some_and(|s| s.to_ascii_lowercase().contains(&q))
                    || c.family_name
                        .as_deref()
                        .is_some_and(|s| s.to_ascii_lowercase().contains(&q))
                    || c.emails.iter().any(|e| e.to_ascii_lowercase().contains(&q))
            })
            .cloned()
            .collect();
        let start = page * PIM_CONTACTS_PAGE_SIZE;
        Ok(filtered
            .into_iter()
            .skip(start)
            .take(PIM_CONTACTS_PAGE_SIZE)
            .collect())
    }

    async fn list_groups(&self) -> CoreResult<Vec<String>> {
        self.state.lock().await.ensure_granted()?;
        let map = self.records.lock().await;
        let mut groups: Vec<String> = map
            .values()
            .flat_map(|c| c.groups.iter().cloned())
            .collect();
        groups.sort();
        groups.dedup();
        Ok(groups)
    }

    async fn create(&self, mut contact: ContactRecord) -> CoreResult<ContactRecord> {
        self.state.lock().await.ensure_granted()?;
        contact.validate()?;
        let mut nid = self.next_id.lock().await;
        if contact.id.is_empty() {
            contact.id = format!("contact-{}", *nid);
        }
        *nid += 1;
        contact.revision_etag = format!("etag-{}", *nid);
        self.records
            .lock()
            .await
            .insert(contact.id.clone(), contact.clone());
        Ok(contact)
    }

    async fn update(
        &self,
        mut contact: ContactRecord,
        expected_etag: &str,
    ) -> CoreResult<ContactRecord> {
        self.state.lock().await.ensure_granted()?;
        contact.validate()?;
        let mut map = self.records.lock().await;
        let existing = map
            .get(&contact.id)
            .ok_or_else(|| CoreError::NotFound(format!("unknown contact '{}'", contact.id)))?;
        if existing.revision_etag != expected_etag {
            return Err(CoreError::Conflict(
                "contact modified concurrently (etag mismatch)".into(),
            ));
        }
        let mut nid = self.next_id.lock().await;
        *nid += 1;
        contact.revision_etag = format!("etag-{}", *nid);
        map.insert(contact.id.clone(), contact.clone());
        Ok(contact)
    }

    async fn delete(&self, id: &str, expected_etag: &str) -> CoreResult<()> {
        self.state.lock().await.ensure_granted()?;
        let mut map = self.records.lock().await;
        let existing = map
            .get(id)
            .ok_or_else(|| CoreError::NotFound(format!("unknown contact '{id}'")))?;
        if existing.revision_etag != expected_etag {
            return Err(CoreError::Conflict(
                "contact modified concurrently (etag mismatch)".into(),
            ));
        }
        map.remove(id);
        Ok(())
    }
}

/// Deterministic in-memory Calendar backend supporting both `NativeOs` & `GoogleCalendar` rules.
pub struct InMemoryCalendarBackend {
    kind: CalendarBackendKind,
    state: Mutex<PimConnectionState>,
    calendars: Vec<String>,
    events: Mutex<BTreeMap<String, CalendarEventRecord>>,
    next_id: Mutex<u64>,
}

impl InMemoryCalendarBackend {
    #[must_use]
    pub fn new(
        kind: CalendarBackendKind,
        connection_timestamp: i64,
        calendars: Vec<String>,
    ) -> Self {
        Self {
            kind,
            state: Mutex::new(PimConnectionState {
                permission: OsPermissionStatus::Granted,
                connection_timestamp,
            }),
            calendars,
            events: Mutex::new(BTreeMap::new()),
            next_id: Mutex::new(1),
        }
    }

    pub async fn bump_connection_timestamp(&self, new_ts: i64) {
        self.state.lock().await.connection_timestamp = new_ts;
    }
}

#[async_trait]
impl PimCalendarBackend for InMemoryCalendarBackend {
    fn backend_kind(&self) -> CalendarBackendKind {
        self.kind
    }

    async fn connection_state(&self) -> PimConnectionState {
        self.state.lock().await.clone()
    }

    async fn list_calendars(&self, page: usize) -> CoreResult<Vec<String>> {
        self.state.lock().await.ensure_granted()?;
        let start = page * PIM_CALENDARS_PAGE_SIZE;
        Ok(self
            .calendars
            .iter()
            .skip(start)
            .take(PIM_CALENDARS_PAGE_SIZE)
            .cloned()
            .collect())
    }

    async fn list_events(
        &self,
        calendar_id: Option<&str>,
        _start_iso: &str,
        _end_iso: &str,
    ) -> CoreResult<Vec<CalendarEventRecord>> {
        self.state.lock().await.ensure_granted()?;
        if self.kind == CalendarBackendKind::GoogleCalendar && calendar_id.is_none() {
            return Err(CoreError::InvalidInput(
                "Google Calendar search requires explicit calendar_id".into(),
            ));
        }
        let map = self.events.lock().await;
        Ok(map
            .values()
            .filter(|e| calendar_id.is_none_or(|cid| e.input.calendar_id == cid))
            .cloned()
            .collect())
    }

    async fn find_free_time(
        &self,
        calendar_ids: &[String],
        start_iso: &str,
        end_iso: &str,
    ) -> CoreResult<Vec<(String, String)>> {
        self.state.lock().await.ensure_granted()?;
        if calendar_ids.is_empty() || calendar_ids.len() > CALENDAR_MAX_FREE_TIME_CALENDARS {
            return Err(CoreError::InvalidInput(format!(
                "free-time lookup requires 1..={CALENDAR_MAX_FREE_TIME_CALENDARS} calendars"
            )));
        }
        Ok(vec![(start_iso.to_string(), end_iso.to_string())])
    }

    async fn create_event(&self, input: CalendarEventInput) -> CoreResult<CalendarEventRecord> {
        self.state.lock().await.ensure_granted()?;
        validate_calendar_input(self.kind, &input)?;
        let mut nid = self.next_id.lock().await;
        let id = format!("evt-{}", *nid);
        *nid += 1;
        let rec = CalendarEventRecord {
            event_id: id.clone(),
            input,
            snapshot_etag: format!("cal-etag-{}", *nid),
        };
        self.events.lock().await.insert(id, rec.clone());
        Ok(rec)
    }

    async fn update_event(
        &self,
        event_id: &str,
        input: CalendarEventInput,
        expected_etag: &str,
    ) -> CoreResult<CalendarEventRecord> {
        self.state.lock().await.ensure_granted()?;
        validate_calendar_input(self.kind, &input)?;
        let mut map = self.events.lock().await;
        let existing = map
            .get(event_id)
            .ok_or_else(|| CoreError::NotFound(format!("unknown event '{event_id}'")))?;
        if existing.snapshot_etag != expected_etag {
            return Err(CoreError::Conflict("calendar event etag mismatch".into()));
        }
        let mut nid = self.next_id.lock().await;
        *nid += 1;
        let rec = CalendarEventRecord {
            event_id: event_id.to_string(),
            input,
            snapshot_etag: format!("cal-etag-{}", *nid),
        };
        map.insert(event_id.to_string(), rec.clone());
        Ok(rec)
    }

    async fn delete_event(
        &self,
        event_id: &str,
        span: Option<RecurrenceSpan>,
        expected_etag: &str,
    ) -> CoreResult<()> {
        self.state.lock().await.ensure_granted()?;
        if self.kind == CalendarBackendKind::GoogleCalendar && span == Some(RecurrenceSpan::Future)
        {
            return Err(CoreError::InvalidInput(
                "Google Calendar backend rejects Future recurrence span".into(),
            ));
        }
        let mut map = self.events.lock().await;
        let existing = map
            .get(event_id)
            .ok_or_else(|| CoreError::NotFound(format!("unknown event '{event_id}'")))?;
        if existing.snapshot_etag != expected_etag {
            return Err(CoreError::Conflict("calendar event etag mismatch".into()));
        }
        map.remove(event_id);
        Ok(())
    }
}

fn validate_calendar_input(
    kind: CalendarBackendKind,
    input: &CalendarEventInput,
) -> CoreResult<()> {
    if input.title.trim().is_empty() {
        return Err(CoreError::InvalidInput(
            "calendar event title required".into(),
        ));
    }
    if kind == CalendarBackendKind::GoogleCalendar
        && (input.has_alarm
            || input.recurrence_rule.is_some()
            || input.span == Some(RecurrenceSpan::Future))
    {
        return Err(CoreError::InvalidInput(
            "Google Calendar backend rejects alarms, recurrence rules, and Future spans".into(),
        ));
    }
    Ok(())
}

/// Unified PIM facade binding mandatory Contacts/Calendars with optional Notes/Reminders
/// and enforcing post-approval `connection_timestamp` drift verification.
pub struct PimCoordinator {
    pub contacts: Arc<dyn PimContactsBackend>,
    pub calendars: Arc<dyn PimCalendarBackend>,
    pub notes: Option<Arc<dyn NotesAdapter>>,
    pub reminders: Option<Arc<dyn RemindersAdapter>>,
}

impl PimCoordinator {
    #[must_use]
    pub fn new(
        contacts: Arc<dyn PimContactsBackend>,
        calendars: Arc<dyn PimCalendarBackend>,
        notes: Option<Arc<dyn NotesAdapter>>,
        reminders: Option<Arc<dyn RemindersAdapter>>,
    ) -> Self {
        Self {
            contacts,
            calendars,
            notes,
            reminders,
        }
    }

    pub async fn prepare_contact_write_ticket(
        &self,
        preview_summary: String,
    ) -> CoreResult<PimWriteTicket> {
        let state = self.contacts.connection_state().await;
        state.ensure_granted()?;
        Ok(PimWriteTicket {
            domain: "contacts".into(),
            preview_summary,
            captured_connection_timestamp: state.connection_timestamp,
            approved: false,
        })
    }

    pub async fn execute_contact_create(
        &self,
        ticket: &PimWriteTicket,
        contact: ContactRecord,
    ) -> CoreResult<ContactRecord> {
        let current = self.contacts.connection_state().await;
        ticket.verify_post_approval(&current)?;
        self.contacts.create(contact).await
    }

    pub async fn prepare_calendar_write_ticket(
        &self,
        preview_summary: String,
    ) -> CoreResult<PimWriteTicket> {
        let state = self.calendars.connection_state().await;
        state.ensure_granted()?;
        Ok(PimWriteTicket {
            domain: "calendars".into(),
            preview_summary,
            captured_connection_timestamp: state.connection_timestamp,
            approved: false,
        })
    }

    pub async fn execute_calendar_create(
        &self,
        ticket: &PimWriteTicket,
        input: CalendarEventInput,
    ) -> CoreResult<CalendarEventRecord> {
        let current = self.calendars.connection_state().await;
        ticket.verify_post_approval(&current)?;
        self.calendars.create_event(input).await
    }

    pub async fn list_notes(&self, limit: usize) -> CoreResult<Vec<serde_json::Value>> {
        let adapter = self.notes.as_ref().ok_or_else(|| {
            CoreError::Platform(PlatformError::UnsupportedOnPlatform(
                "OS-native Notes adapter unavailable on this platform".into(),
            ))
        })?;
        Ok(adapter.list_notes(limit).await?)
    }

    pub async fn list_reminders(
        &self,
        include_completed: bool,
    ) -> CoreResult<Vec<serde_json::Value>> {
        let adapter = self.reminders.as_ref().ok_or_else(|| {
            CoreError::Platform(PlatformError::UnsupportedOnPlatform(
                "OS-native Reminders adapter unavailable on this platform".into(),
            ))
        })?;
        Ok(adapter.list_reminders(include_completed).await?)
    }
}
