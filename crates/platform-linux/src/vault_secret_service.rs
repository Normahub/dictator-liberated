//! Contract 2.2: Linux freedesktop Secret Service (`org.freedesktop.secrets`) vault adapter.
//!
//! Enforces strict non-interactive lock probing (`probe_unlocked_non_interactive` NEVER calls
//! `Service.Unlock`) and 8-slot caller-owned failover leaving foreign items untouched.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use dictator_liberated_platform_common::{
    PlatformError, PlatformResult, SecretVault, SlotKind, SlotRead, SlotWrite,
};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, Proxy};
use zeroize::Zeroizing;

const SECRET_SERVICE_DEST: &str = "org.freedesktop.secrets";
const SECRET_SERVICE_PATH: &str = "/org/freedesktop/secrets";
const DEFAULT_COLLECTION_PATH: &str = "/org/freedesktop/secrets/aliases/default";
const SERVICE_IFACE: &str = "org.freedesktop.Secret.Service";
const COLLECTION_IFACE: &str = "org.freedesktop.Secret.Collection";
const ITEM_IFACE: &str = "org.freedesktop.Secret.Item";
const SESSION_IFACE: &str = "org.freedesktop.Secret.Session";
const OWNER_TAG_VALUE: &str = "dictator-liberated-host";
const DBUS_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Default)]
struct CachedSessionConn {
    conn: Option<Connection>,
    generation: u64,
}

#[derive(Debug, Clone)]
pub struct SecretServiceVault {
    owner_tag: String,
    session_conn: Arc<Mutex<CachedSessionConn>>,
    /// In-memory SHA-256 digest cache of last-known caller-owned secret values per
    /// `(service, account)` and session `generation` so redundant writes are skipped
    /// without invoking `Collection.CreateItem` (NORM-706).
    written_cache: Arc<Mutex<HashMap<(String, String), (u64, [u8; 32])>>>,
}

impl Default for SecretServiceVault {
    fn default() -> Self {
        Self::new(OWNER_TAG_VALUE)
    }
}

impl SecretServiceVault {
    #[must_use]
    pub fn new(owner_tag: impl Into<String>) -> Self {
        Self {
            owner_tag: owner_tag.into(),
            session_conn: Arc::new(Mutex::new(CachedSessionConn::default())),
            written_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn secret_digest(value: &str) -> [u8; 32] {
        Sha256::digest(value.as_bytes()).into()
    }

    async fn is_cached_write_unchanged(
        &self,
        service: &str,
        account: &str,
        generation: u64,
        digest: [u8; 32],
    ) -> bool {
        let guard = self.written_cache.lock().await;
        guard
            .get(&(service.to_string(), account.to_string()))
            .is_some_and(|&(cached_gen, cached_digest)| {
                cached_gen == generation && cached_digest == digest
            })
    }

    async fn remember_secret_digest(
        &self,
        service: &str,
        account: &str,
        generation: u64,
        digest: [u8; 32],
    ) {
        let mut guard = self.written_cache.lock().await;
        guard.insert((service.to_string(), account.to_string()), (generation, digest));
    }

    async fn evict_secret_digest(&self, service: &str, account: &str) {
        let mut guard = self.written_cache.lock().await;
        guard.remove(&(service.to_string(), account.to_string()));
    }

    fn slot_account(base_key: &str, slot: SlotKind) -> String {
        match slot {
            SlotKind::Numbered(idx) => format!("{base_key}.slot.{idx}"),
            SlotKind::Spare => format!("{base_key}.slot.spare"),
        }
    }

    fn is_transport_error(err: &zbus::Error) -> bool {
        matches!(
            err,
            zbus::Error::InputOutput(_) | zbus::Error::Connection(_, _) | zbus::Error::Handshake(_)
        )
    }

    async fn connect_session_with_dialer<F, Fut>(
        &self,
        dial: F,
    ) -> PlatformResult<(Connection, u64, bool)>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = PlatformResult<Connection>>,
    {
        let mut guard = self.session_conn.lock().await;
        if let Some(conn) = guard.conn.as_ref() {
            if !conn.is_closed() {
                return Ok((conn.clone(), guard.generation, true));
            }
            guard.conn = None;
        }
        let conn = dial().await?;
        guard.generation = guard.generation.wrapping_add(1);
        guard.conn = Some(conn.clone());
        Ok((conn, guard.generation, false))
    }

    async fn connect_session_with_meta(&self) -> PlatformResult<(Connection, u64, bool)> {
        self.connect_session_with_dialer(|| async {
            if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
                return Err(PlatformError::VaultLocked);
            }
            tokio::time::timeout(DBUS_TIMEOUT, Connection::session())
                .await
                .map_err(|_| PlatformError::VaultLocked)?
                .map_err(|_| PlatformError::VaultLocked)
        })
        .await
    }

    async fn invalidate_session_conn(&self, generation: u64) {
        let mut guard = self.session_conn.lock().await;
        if guard.generation == generation {
            guard.conn = None;
        }
        drop(guard);
        let mut cache = self.written_cache.lock().await;
        cache.retain(|_, (cached_gen, _)| *cached_gen != generation);
    }

    async fn invalidate_if_stale(&self, generation: u64, conn: &Connection, err: &zbus::Error) {
        if conn.is_closed() || Self::is_transport_error(err) {
            self.invalidate_session_conn(generation).await;
        }
    }

    async fn check_collection_unlocked_raw(
        &self,
        conn: &Connection,
    ) -> Result<(), (PlatformError, bool)> {
        let proxy = tokio::time::timeout(
            DBUS_TIMEOUT,
            Proxy::new(
                conn,
                SECRET_SERVICE_DEST,
                DEFAULT_COLLECTION_PATH,
                COLLECTION_IFACE,
            ),
        )
        .await
        .map_err(|_| (PlatformError::VaultLocked, true))?
        .map_err(|e| {
            let stale = conn.is_closed() || Self::is_transport_error(&e);
            (PlatformError::VaultLocked, stale)
        })?;

        let locked: bool = tokio::time::timeout(DBUS_TIMEOUT, proxy.get_property("Locked"))
            .await
            .map_err(|_| (PlatformError::VaultLocked, true))?
            .map_err(|e| {
                let stale = conn.is_closed() || Self::is_transport_error(&e);
                (PlatformError::VaultLocked, stale)
            })?;
        if locked {
            return Err((PlatformError::VaultLocked, false));
        }
        Ok(())
    }

    async fn connect_and_check_unlocked(&self) -> PlatformResult<(Connection, u64)> {
        let (conn, generation, from_cache) = self.connect_session_with_meta().await?;
        match self.check_collection_unlocked_raw(&conn).await {
            Ok(()) => Ok((conn, generation)),
            Err((err, stale)) => {
                if stale {
                    self.invalidate_session_conn(generation).await;
                    if from_cache {
                        let (fresh_conn, fresh_gen, _) = self.connect_session_with_meta().await?;
                        return match self.check_collection_unlocked_raw(&fresh_conn).await {
                            Ok(()) => Ok((fresh_conn, fresh_gen)),
                            Err((fresh_err, fresh_stale)) => {
                                if fresh_stale {
                                    self.invalidate_session_conn(fresh_gen).await;
                                }
                                Err(fresh_err)
                            }
                        };
                    }
                }
                Err(err)
            }
        }
    }

    async fn open_plain_session(
        &self,
        conn: &Connection,
        generation: u64,
    ) -> PlatformResult<OwnedObjectPath> {
        let service = match tokio::time::timeout(
            DBUS_TIMEOUT,
            Proxy::new(
                conn,
                SECRET_SERVICE_DEST,
                SECRET_SERVICE_PATH,
                SERVICE_IFACE,
            ),
        )
        .await
        {
            Ok(Ok(proxy)) => proxy,
            Ok(Err(e)) => {
                self.invalidate_if_stale(generation, conn, &e).await;
                return Err(PlatformError::Other(format!(
                    "secret service proxy error: {e}"
                )));
            }
            Err(_) => {
                self.invalidate_session_conn(generation).await;
                return Err(PlatformError::Other(
                    "secret service proxy timed out".into(),
                ));
            }
        };
        let empty = Value::from("");
        let (_output, session_path): (OwnedValue, OwnedObjectPath) =
            match tokio::time::timeout(DBUS_TIMEOUT, service.call("OpenSession", &("plain", empty)))
                .await
            {
                Ok(Ok(res)) => res,
                Ok(Err(e)) => {
                    self.invalidate_if_stale(generation, conn, &e).await;
                    return Err(PlatformError::Other(format!("OpenSession failed: {e}")));
                }
                Err(_) => {
                    self.invalidate_session_conn(generation).await;
                    return Err(PlatformError::Other("OpenSession timed out".into()));
                }
            };
        Ok(session_path)
    }

    async fn close_session(conn: &Connection, session_path: &ObjectPath<'_>) {
        if let Ok(Ok(session)) = tokio::time::timeout(
            DBUS_TIMEOUT,
            Proxy::new(conn, SECRET_SERVICE_DEST, session_path, SESSION_IFACE),
        )
        .await
        {
            let _ = tokio::time::timeout(DBUS_TIMEOUT, session.call::<_, _, ()>("Close", &())).await;
        }
    }

    async fn search_items(
        &self,
        conn: &Connection,
        generation: u64,
        service: &str,
        account: &str,
    ) -> PlatformResult<Vec<OwnedObjectPath>> {
        let svc_proxy = match tokio::time::timeout(
            DBUS_TIMEOUT,
            Proxy::new(
                conn,
                SECRET_SERVICE_DEST,
                SECRET_SERVICE_PATH,
                SERVICE_IFACE,
            ),
        )
        .await
        {
            Ok(Ok(proxy)) => proxy,
            Ok(Err(e)) => {
                self.invalidate_if_stale(generation, conn, &e).await;
                return Err(PlatformError::Other(format!(
                    "secret service proxy error: {e}"
                )));
            }
            Err(_) => {
                self.invalidate_session_conn(generation).await;
                return Err(PlatformError::Other(
                    "secret service proxy timed out".into(),
                ));
            }
        };
        let mut attrs: HashMap<&str, &str> = HashMap::new();
        attrs.insert("service", service);
        attrs.insert("account", account);
        let (unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) =
            match tokio::time::timeout(DBUS_TIMEOUT, svc_proxy.call("SearchItems", &attrs)).await {
                Ok(Ok(res)) => res,
                Ok(Err(e)) => {
                    self.invalidate_if_stale(generation, conn, &e).await;
                    return Err(PlatformError::Other(format!("SearchItems failed: {e}")));
                }
                Err(_) => {
                    self.invalidate_session_conn(generation).await;
                    return Err(PlatformError::Other("SearchItems timed out".into()));
                }
            };
        if unlocked.is_empty() && !locked.is_empty() {
            return Err(PlatformError::VaultLocked);
        }
        Ok(unlocked)
    }

    async fn read_item_owner_and_secret(
        &self,
        conn: &Connection,
        generation: u64,
        session_path: &ObjectPath<'_>,
        item_path: &ObjectPath<'_>,
    ) -> PlatformResult<(bool, Zeroizing<String>)> {
        let item = match tokio::time::timeout(
            DBUS_TIMEOUT,
            Proxy::new(conn, SECRET_SERVICE_DEST, item_path, ITEM_IFACE),
        )
        .await
        {
            Ok(Ok(proxy)) => proxy,
            Ok(Err(e)) => {
                self.invalidate_if_stale(generation, conn, &e).await;
                return Err(PlatformError::Other(format!(
                    "secret item proxy error: {e}"
                )));
            }
            Err(_) => {
                self.invalidate_session_conn(generation).await;
                return Err(PlatformError::Other("secret item proxy timed out".into()));
            }
        };
        let attrs: HashMap<String, String> =
            match tokio::time::timeout(DBUS_TIMEOUT, item.get_property("Attributes")).await {
                Ok(Ok(attrs)) => attrs,
                Ok(Err(e)) => {
                    self.invalidate_if_stale(generation, conn, &e).await;
                    return Err(PlatformError::Other(format!("read Attributes failed: {e}")));
                }
                Err(_) => {
                    self.invalidate_session_conn(generation).await;
                    return Err(PlatformError::Other("read Attributes timed out".into()));
                }
            };
        let owned_by_caller = attrs
            .get("dictator_liberated_owner")
            .is_some_and(|v| v == &self.owner_tag);

        let secret_struct: (OwnedObjectPath, Vec<u8>, Vec<u8>, String) =
            match tokio::time::timeout(DBUS_TIMEOUT, item.call("GetSecret", &(session_path,))).await
            {
                Ok(Ok(res)) => res,
                Ok(Err(e)) => {
                    self.invalidate_if_stale(generation, conn, &e).await;
                    return Err(PlatformError::Other(format!("GetSecret failed: {e}")));
                }
                Err(_) => {
                    self.invalidate_session_conn(generation).await;
                    return Err(PlatformError::Other("GetSecret timed out".into()));
                }
            };
        let val = String::from_utf8(secret_struct.2)
            .map_err(|e| PlatformError::Other(format!("secret payload is not valid UTF-8: {e}")))?;
        Ok((owned_by_caller, Zeroizing::new(val)))
    }

    async fn item_is_owned_by_caller(
        &self,
        conn: &Connection,
        generation: u64,
        item_path: &ObjectPath<'_>,
    ) -> PlatformResult<bool> {
        let item = match tokio::time::timeout(
            DBUS_TIMEOUT,
            Proxy::new(conn, SECRET_SERVICE_DEST, item_path, ITEM_IFACE),
        )
        .await
        {
            Ok(Ok(proxy)) => proxy,
            Ok(Err(e)) => {
                self.invalidate_if_stale(generation, conn, &e).await;
                return Err(PlatformError::Other(format!(
                    "secret item proxy error: {e}"
                )));
            }
            Err(_) => {
                self.invalidate_session_conn(generation).await;
                return Err(PlatformError::Other("secret item proxy timed out".into()));
            }
        };
        let attrs: HashMap<String, String> =
            match tokio::time::timeout(DBUS_TIMEOUT, item.get_property("Attributes")).await {
                Ok(Ok(attrs)) => attrs,
                Ok(Err(e)) => {
                    self.invalidate_if_stale(generation, conn, &e).await;
                    return Err(PlatformError::Other(format!("read Attributes failed: {e}")));
                }
                Err(_) => {
                    self.invalidate_session_conn(generation).await;
                    return Err(PlatformError::Other("read Attributes timed out".into()));
                }
            };
        Ok(attrs
            .get("dictator_liberated_owner")
            .is_some_and(|v| v == &self.owner_tag))
    }

    async fn update_existing_item_secret(
        &self,
        conn: &Connection,
        generation: u64,
        item_path: &ObjectPath<'_>,
        secret: &(ObjectPath<'_>, Vec<u8>, Vec<u8>, &str),
    ) -> PlatformResult<()> {
        let item = match tokio::time::timeout(
            DBUS_TIMEOUT,
            Proxy::new(conn, SECRET_SERVICE_DEST, item_path, ITEM_IFACE),
        )
        .await
        {
            Ok(Ok(proxy)) => proxy,
            Ok(Err(e)) => {
                self.invalidate_if_stale(generation, conn, &e).await;
                return Err(PlatformError::Other(format!(
                    "secret item proxy error: {e}"
                )));
            }
            Err(_) => {
                self.invalidate_session_conn(generation).await;
                return Err(PlatformError::Other("secret item proxy timed out".into()));
            }
        };
        match tokio::time::timeout(DBUS_TIMEOUT, item.call::<_, _, ()>("SetSecret", &(secret,)))
            .await
        {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => {
                self.invalidate_if_stale(generation, conn, &e).await;
                Err(PlatformError::Other(format!("SetSecret failed: {e}")))
            }
            Err(_) => {
                self.invalidate_session_conn(generation).await;
                Err(PlatformError::Other("SetSecret timed out".into()))
            }
        }
    }
}

#[async_trait]
impl SecretVault for SecretServiceVault {
    async fn probe_unlocked_non_interactive(&self) -> PlatformResult<()> {
        self.connect_and_check_unlocked().await.map(|_| ())
    }

    async fn get(&self, service: &str, account: &str) -> PlatformResult<Option<Zeroizing<String>>> {
        let (conn, generation) = self.connect_and_check_unlocked().await?;
        let items = self
            .search_items(&conn, generation, service, account)
            .await?;
        let Some(first) = items.first() else {
            return Ok(None);
        };
        let session_path = self.open_plain_session(&conn, generation).await?;
        let res = self
            .read_item_owner_and_secret(&conn, generation, &session_path.as_ref(), &first.as_ref())
            .await;
        Self::close_session(&conn, &session_path.as_ref()).await;
        match res {
            Ok((owned, v)) => {
                if owned {
                    self.remember_secret_digest(service, account, generation, Self::secret_digest(&v))
                        .await;
                }
                Ok(Some(v))
            }
            Err(e) => Err(e),
        }
    }

    async fn set(&self, service: &str, account: &str, value: &str) -> PlatformResult<()> {
        let (conn, generation) = self.connect_and_check_unlocked().await?;
        let digest = Self::secret_digest(value);
        if self
            .is_cached_write_unchanged(service, account, generation, digest)
            .await
        {
            return Ok(());
        }

        let existing_items = self
            .search_items(&conn, generation, service, account)
            .await?;
        let session_path = self.open_plain_session(&conn, generation).await?;

        let secret = (
            session_path.as_ref(),
            Vec::<u8>::new(),
            value.as_bytes().to_vec(),
            "text/plain; charset=utf8",
        );

        // If a caller-owned item already exists, skip redundant writes when bytes match, or
        // update in-place via `Item.SetSecret` instead of `Collection.CreateItem(..., replace=true)`
        // so `gnome-keyring-daemon` never logs `already registered` conflicts (NORM-706).
        for item_path in &existing_items {
            if let Ok((true, existing_val)) = self
                .read_item_owner_and_secret(
                    &conn,
                    generation,
                    &session_path.as_ref(),
                    &item_path.as_ref(),
                )
                .await
            {
                if existing_val.as_bytes() == value.as_bytes() {
                    self.remember_secret_digest(service, account, generation, digest)
                        .await;
                    Self::close_session(&conn, &session_path.as_ref()).await;
                    return Ok(());
                }
                let update_res = self
                    .update_existing_item_secret(&conn, generation, &item_path.as_ref(), &secret)
                    .await;
                Self::close_session(&conn, &session_path.as_ref()).await;
                if update_res.is_ok() {
                    self.remember_secret_digest(service, account, generation, digest)
                        .await;
                }
                return update_res;
            }
        }

        let coll = match tokio::time::timeout(
            DBUS_TIMEOUT,
            Proxy::new(
                &conn,
                SECRET_SERVICE_DEST,
                DEFAULT_COLLECTION_PATH,
                COLLECTION_IFACE,
            ),
        )
        .await
        {
            Ok(Ok(proxy)) => proxy,
            Ok(Err(e)) => {
                self.invalidate_if_stale(generation, &conn, &e).await;
                Self::close_session(&conn, &session_path.as_ref()).await;
                return Err(PlatformError::Other(format!("collection proxy error: {e}")));
            }
            Err(_) => {
                self.invalidate_session_conn(generation).await;
                Self::close_session(&conn, &session_path.as_ref()).await;
                return Err(PlatformError::Other("collection proxy timed out".into()));
            }
        };

        let mut attrs: HashMap<&str, &str> = HashMap::new();
        attrs.insert("service", service);
        attrs.insert("account", account);
        attrs.insert("dictator_liberated_owner", &self.owner_tag);

        let mut props: HashMap<&str, Value<'_>> = HashMap::new();
        let label = format!("Dictator ({service}:{account})");
        props.insert(
            "org.freedesktop.Secret.Item.Label",
            Value::from(label.as_str()),
        );
        props.insert("org.freedesktop.Secret.Item.Attributes", Value::from(attrs));

        let result: Result<Result<(OwnedObjectPath, OwnedObjectPath), _>, _> =
            tokio::time::timeout(DBUS_TIMEOUT, coll.call("CreateItem", &(props, secret, true)))
                .await;
        match &result {
            Ok(Err(e)) => self.invalidate_if_stale(generation, &conn, e).await,
            Err(_) => self.invalidate_session_conn(generation).await,
            Ok(Ok(_)) => {
                self.remember_secret_digest(service, account, generation, digest)
                    .await;
            }
        }
        Self::close_session(&conn, &session_path.as_ref()).await;
        match result {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(e)) => Err(PlatformError::Other(format!("CreateItem failed: {e}"))),
            Err(_) => Err(PlatformError::Other("CreateItem timed out".into())),
        }
    }

    async fn delete(&self, service: &str, account: &str) -> PlatformResult<()> {
        self.evict_secret_digest(service, account).await;
        let (conn, generation) = self.connect_and_check_unlocked().await?;
        let items = self
            .search_items(&conn, generation, service, account)
            .await?;
        for item_path in items {
            let item = match tokio::time::timeout(
                DBUS_TIMEOUT,
                Proxy::new(&conn, SECRET_SERVICE_DEST, item_path.as_ref(), ITEM_IFACE),
            )
            .await
            {
                Ok(Ok(proxy)) => proxy,
                Ok(Err(e)) => {
                    self.invalidate_if_stale(generation, &conn, &e).await;
                    return Err(PlatformError::Other(format!(
                        "secret item proxy error: {e}"
                    )));
                }
                Err(_) => {
                    self.invalidate_session_conn(generation).await;
                    return Err(PlatformError::Other("secret item proxy timed out".into()));
                }
            };
            let _prompt: OwnedObjectPath =
                match tokio::time::timeout(DBUS_TIMEOUT, item.call("Delete", &())).await {
                    Ok(Ok(prompt)) => prompt,
                    Ok(Err(e)) => {
                        self.invalidate_if_stale(generation, &conn, &e).await;
                        return Err(PlatformError::Other(format!("Delete item failed: {e}")));
                    }
                    Err(_) => {
                        self.invalidate_session_conn(generation).await;
                        return Err(PlatformError::Other("Delete item timed out".into()));
                    }
                };
        }
        Ok(())
    }

    async fn read_owned_slot(
        &self,
        service: &str,
        base_key: &str,
        max_slots: u8,
    ) -> PlatformResult<SlotRead> {
        let (conn, generation) = self.connect_and_check_unlocked().await?;
        let session_path = self.open_plain_session(&conn, generation).await?;
        let capped = max_slots.min(8);
        let mut foreign_slots_skipped = 0u8;

        for idx in (0..capped).rev() {
            let slot = SlotKind::Numbered(idx);
            let account = Self::slot_account(base_key, slot);
            let items = self
                .search_items(&conn, generation, service, &account)
                .await?;
            if let Some(first) = items.first() {
                if !self
                    .item_is_owned_by_caller(&conn, generation, &first.as_ref())
                    .await?
                {
                    foreign_slots_skipped = foreign_slots_skipped.saturating_add(1);
                    continue;
                }
                let (owned, val) = self
                    .read_item_owner_and_secret(
                        &conn,
                        generation,
                        &session_path.as_ref(),
                        &first.as_ref(),
                    )
                    .await?;
                if owned {
                    Self::close_session(&conn, &session_path.as_ref()).await;
                    return Ok(SlotRead {
                        slot: Some(slot),
                        value: Some(val),
                        foreign_slots_skipped,
                    });
                }
                foreign_slots_skipped = foreign_slots_skipped.saturating_add(1);
            }
        }

        let spare_account = Self::slot_account(base_key, SlotKind::Spare);
        let spare_items = self
            .search_items(&conn, generation, service, &spare_account)
            .await?;
        if let Some(first) = spare_items.first() {
            if !self
                .item_is_owned_by_caller(&conn, generation, &first.as_ref())
                .await?
            {
                foreign_slots_skipped = foreign_slots_skipped.saturating_add(1);
            } else {
                let (owned, val) = self
                    .read_item_owner_and_secret(
                        &conn,
                        generation,
                        &session_path.as_ref(),
                        &first.as_ref(),
                    )
                    .await?;
                if owned {
                    Self::close_session(&conn, &session_path.as_ref()).await;
                    return Ok(SlotRead {
                        slot: Some(SlotKind::Spare),
                        value: Some(val),
                        foreign_slots_skipped,
                    });
                }
                foreign_slots_skipped = foreign_slots_skipped.saturating_add(1);
            }
        }

        Self::close_session(&conn, &session_path.as_ref()).await;
        Ok(SlotRead {
            slot: None,
            value: None,
            foreign_slots_skipped,
        })
    }

    async fn write_owned_slot(
        &self,
        service: &str,
        base_key: &str,
        max_slots: u8,
        value: &str,
    ) -> PlatformResult<SlotWrite> {
        let (conn, generation) = self.connect_and_check_unlocked().await?;
        let capped = max_slots.min(8);

        for idx in 0..capped {
            let slot = SlotKind::Numbered(idx);
            let account = Self::slot_account(base_key, slot);
            let items = self
                .search_items(&conn, generation, service, &account)
                .await?;
            let can_use = if let Some(first) = items.first() {
                self.item_is_owned_by_caller(&conn, generation, &first.as_ref())
                    .await?
            } else {
                true
            };
            if can_use {
                self.set(service, &account, value).await?;
                return Ok(SlotWrite {
                    slot,
                    account_name: account,
                });
            }
        }

        let spare_account = Self::slot_account(base_key, SlotKind::Spare);
        let spare_items = self
            .search_items(&conn, generation, service, &spare_account)
            .await?;
        if let Some(first) = spare_items.first() {
            if !self
                .item_is_owned_by_caller(&conn, generation, &first.as_ref())
                .await?
            {
                return Err(PlatformError::Conflict(
                    "all numbered and spare vault slots are foreign-owned".into(),
                ));
            }
        }
        self.set(service, &spare_account, value).await?;
        Ok(SlotWrite {
            slot: SlotKind::Spare,
            account_name: spare_account,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::net::UnixStream;
    use zbus::connection::Builder;

    use super::*;

    async fn make_test_connection(seq: u128) -> (Connection, UnixStream) {
        let (client, server) = UnixStream::pair().expect("unix stream pair");
        let guid = format!("{seq:032x}");
        let conn = Builder::authenticated_socket(client, guid.as_str())
            .expect("authenticated socket builder")
            .build()
            .await
            .expect("build zbus connection");
        (conn, server)
    }

    #[tokio::test]
    async fn cached_session_connection_reuses_open_and_reconnects_when_closed() {
        let vault = SecretServiceVault::default();
        let vault_clone = vault.clone();
        let dial_count = Arc::new(AtomicUsize::new(0));
        let peers = Arc::new(Mutex::new(Vec::<UnixStream>::new()));

        let dial = || {
            let dial_count = Arc::clone(&dial_count);
            let peers = Arc::clone(&peers);
            async move {
                let seq = dial_count.fetch_add(1, Ordering::SeqCst) + 1;
                let (conn, peer) = make_test_connection(seq as u128).await;
                peers.lock().await.push(peer);
                Ok(conn)
            }
        };

        let (conn1, gen1, cached1) = vault.connect_session_with_dialer(dial).await.unwrap();
        assert!(!cached1);
        assert_eq!(gen1, 1);
        assert_eq!(dial_count.load(Ordering::SeqCst), 1);

        // Subsequent call (even via a clone) reuses the cached open connection without redialing.
        let (conn2, gen2, cached2) = vault_clone.connect_session_with_dialer(dial).await.unwrap();
        assert!(cached2);
        assert_eq!(gen2, gen1);
        assert_eq!(dial_count.load(Ordering::SeqCst), 1);
        assert_eq!(conn1.server_guid(), conn2.server_guid());

        // Closing the connection evicts the stale cache entry on the next call and reconnects.
        conn1.close().await.unwrap();
        let (conn3, gen3, cached3) = vault.connect_session_with_dialer(dial).await.unwrap();
        assert!(!cached3);
        assert_eq!(gen3, 2);
        assert_eq!(dial_count.load(Ordering::SeqCst), 2);
        assert_ne!(conn2.server_guid(), conn3.server_guid());

        // Stale generation invalidation must not evict a newer connection; matching generation does.
        vault.invalidate_session_conn(gen1).await;
        let (_conn4, gen4, cached4) = vault.connect_session_with_dialer(dial).await.unwrap();
        assert!(cached4);
        assert_eq!(gen4, gen3);
        assert_eq!(dial_count.load(Ordering::SeqCst), 2);

        vault.invalidate_session_conn(gen3).await;
        let (_conn5, gen5, cached5) = vault.connect_session_with_dialer(dial).await.unwrap();
        assert!(!cached5);
        assert_eq!(gen5, 3);
        assert_eq!(dial_count.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn written_digest_cache_skips_redundant_writes_and_invalidates_cleanly() {
        let vault = SecretServiceVault::default();
        let svc = "dictator-liberated.test";
        let acct = "slot.0";
        let d1 = SecretServiceVault::secret_digest("payload-v1");
        let d2 = SecretServiceVault::secret_digest("payload-v2");
        assert_ne!(d1, d2);

        // Cold cache misses
        assert!(!vault.is_cached_write_unchanged(svc, acct, 1, d1).await);

        // After remembering digest for generation 1, identical write hits and skips D-Bus write
        vault.remember_secret_digest(svc, acct, 1, d1).await;
        assert!(vault.is_cached_write_unchanged(svc, acct, 1, d1).await);

        // Changed value or newer session generation misses so update proceeds
        assert!(!vault.is_cached_write_unchanged(svc, acct, 1, d2).await);
        assert!(!vault.is_cached_write_unchanged(svc, acct, 2, d1).await);

        // Invalidating generation 1 evicts entries from generation 1
        vault.invalidate_session_conn(1).await;
        assert!(!vault.is_cached_write_unchanged(svc, acct, 1, d1).await);

        // Re-populating and calling evict_secret_digest (used by delete) clears the entry
        vault.remember_secret_digest(svc, acct, 2, d2).await;
        assert!(vault.is_cached_write_unchanged(svc, acct, 2, d2).await);
        vault.evict_secret_digest(svc, acct).await;
        assert!(!vault.is_cached_write_unchanged(svc, acct, 2, d2).await);
    }
}
