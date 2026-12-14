//! Contract 2.2: Windows DPAPI (`CryptProtectData`/`CryptUnprotectData`) + Credential Manager (`CredReadW`/`CredWriteW`/`CredDeleteW`) vault adapter.

#[cfg(target_os = "windows")]
mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    use async_trait::async_trait;
    use dictator_liberated_platform_common::{
        PlatformError, PlatformResult, SecretVault, SlotKind, SlotRead, SlotWrite,
    };
    use zeroize::Zeroizing;

    const CRED_TYPE_GENERIC: u32 = 1;
    const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x01;
    const ERROR_NOT_FOUND: u32 = 1168;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[repr(C)]
    struct CredentialW {
        flags: u32,
        cred_type: u32,
        target_name: *mut u16,
        comment: *mut u16,
        last_written: u64,
        credential_blob_size: u32,
        credential_blob: *mut u8,
        persist: u32,
        attribute_count: u32,
        attributes: *mut core::ffi::c_void,
        target_alias: *mut u16,
        user_name: *mut u16,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            pDataIn: *const DataBlob,
            szDataDescr: *const u16,
            pOptionalEntropy: *const DataBlob,
            pvReserved: *mut core::ffi::c_void,
            pPromptStruct: *mut core::ffi::c_void,
            dwFlags: u32,
            pDataOut: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            pDataIn: *const DataBlob,
            ppszDataDescr: *mut *mut u16,
            pOptionalEntropy: *const DataBlob,
            pvReserved: *mut core::ffi::c_void,
            pPromptStruct: *mut core::ffi::c_void,
            dwFlags: u32,
            pDataOut: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn CredReadW(
            TargetName: *const u16,
            Type: u32,
            Flags: u32,
            Credential: *mut *mut CredentialW,
        ) -> i32;
        fn CredWriteW(Credential: *const CredentialW, Flags: u32) -> i32;
        fn CredDeleteW(TargetName: *const u16, Type: u32, Flags: u32) -> i32;
        fn CredFree(Buffer: *mut core::ffi::c_void);
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(hMem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        fn GetLastError() -> u32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn dpapi_protect(plain: &[u8]) -> PlatformResult<Vec<u8>> {
        let in_blob = DataBlob {
            cb_data: plain.len() as u32,
            pb_data: plain.as_ptr() as *mut u8,
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };
        // SAFETY: Valid input/output DPAPI blobs with `CRYPTPROTECT_UI_FORBIDDEN`.
        let ok = unsafe {
            CryptProtectData(
                &raw const in_blob,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut out_blob,
            )
        };
        if ok == 0 {
            return Err(PlatformError::VaultLocked);
        }
        let bytes = unsafe {
            let s =
                std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec();
            LocalFree(out_blob.pb_data.cast());
            s
        };
        Ok(bytes)
    }

    fn dpapi_unprotect(cipher: &[u8]) -> PlatformResult<Vec<u8>> {
        let in_blob = DataBlob {
            cb_data: cipher.len() as u32,
            pb_data: cipher.as_ptr() as *mut u8,
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };
        // SAFETY: Non-interactive DPAPI decrypt (`CRYPTPROTECT_UI_FORBIDDEN`).
        let ok = unsafe {
            CryptUnprotectData(
                &raw const in_blob,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut out_blob,
            )
        };
        if ok == 0 {
            return Err(PlatformError::VaultLocked);
        }
        let bytes = unsafe {
            let s =
                std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec();
            LocalFree(out_blob.pb_data.cast());
            s
        };
        Ok(bytes)
    }

    #[derive(Debug, Default, Clone)]
    pub struct WindowsDpapiVault;

    impl WindowsDpapiVault {
        fn target_name(service: &str, account: &str) -> String {
            format!("Dictator/{service}/{account}")
        }

        fn chunk_target(base_target: &str, idx: usize) -> String {
            format!("{base_target}#c{idx}")
        }

        fn slot_account(base_key: &str, slot: SlotKind) -> String {
            match slot {
                SlotKind::Numbered(idx) => format!("{base_key}.slot.{idx}"),
                SlotKind::Spare => format!("{base_key}.slot.spare"),
            }
        }

        fn read_raw_cred(target_name: &str) -> PlatformResult<Option<Vec<u8>>> {
            let target = to_wide(target_name);
            let mut cred_ptr: *mut CredentialW = std::ptr::null_mut();
            let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &raw mut cred_ptr) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_NOT_FOUND {
                    return Ok(None);
                }
                return Err(PlatformError::Other(format!("CredReadW failed: {err}")));
            }
            let blob = unsafe {
                let cred = &*cred_ptr;
                let data = std::slice::from_raw_parts(
                    cred.credential_blob,
                    cred.credential_blob_size as usize,
                )
                .to_vec();
                CredFree(cred_ptr.cast());
                data
            };
            Ok(Some(blob))
        }

        fn write_raw_cred(target_name: &str, blob: &[u8]) -> PlatformResult<()> {
            let mut target = to_wide(target_name);
            let mut user = to_wide("dictator-liberated-host");
            let mut buf = blob.to_vec();
            let cred = CredentialW {
                flags: 0,
                cred_type: CRED_TYPE_GENERIC,
                target_name: target.as_mut_ptr(),
                comment: std::ptr::null_mut(),
                last_written: 0,
                credential_blob_size: buf.len() as u32,
                credential_blob: buf.as_mut_ptr(),
                persist: CRED_PERSIST_LOCAL_MACHINE,
                attribute_count: 0,
                attributes: std::ptr::null_mut(),
                target_alias: std::ptr::null_mut(),
                user_name: user.as_mut_ptr(),
            };
            let ok = unsafe { CredWriteW(&raw const cred, 0) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                return Err(PlatformError::Other(format!("CredWriteW failed: {err}")));
            }
            Ok(())
        }

        fn delete_raw_cred(target_name: &str) -> PlatformResult<()> {
            let target = to_wide(target_name);
            let ok = unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_NOT_FOUND {
                    return Err(PlatformError::Other(format!("CredDeleteW failed: {err}")));
                }
            }
            Ok(())
        }

        fn existing_chunk_count(primary_target: &str) -> usize {
            let Ok(Some(blob)) = Self::read_raw_cred(primary_target) else {
                return 0;
            };
            let Ok(plain) = dpapi_unprotect(&blob) else {
                return 0;
            };
            super::parse_chunk_manifest(&plain).unwrap_or(0)
        }
    }

    #[async_trait]
    impl SecretVault for WindowsDpapiVault {
        async fn probe_unlocked_non_interactive(&self) -> PlatformResult<()> {
            let sealed = dpapi_protect(b"dictator-liberated-dpapi-probe")?;
            let opened = dpapi_unprotect(&sealed)?;
            if opened != b"dictator-liberated-dpapi-probe" {
                return Err(PlatformError::VaultLocked);
            }
            Ok(())
        }

        async fn get(
            &self,
            service: &str,
            account: &str,
        ) -> PlatformResult<Option<Zeroizing<String>>> {
            let primary = Self::target_name(service, account);
            let Some(blob) = Self::read_raw_cred(&primary)? else {
                return Ok(None);
            };
            let plain = dpapi_unprotect(&blob)?;
            if let Some(chunk_count) = super::parse_chunk_manifest(&plain) {
                let mut combined = Vec::with_capacity(chunk_count * super::CHUNK_SIZE_BYTES);
                for idx in 0..chunk_count {
                    let Some(part) = Self::read_raw_cred(&Self::chunk_target(&primary, idx))? else {
                        return Ok(None);
                    };
                    combined.extend_from_slice(&part);
                }
                let full_plain = dpapi_unprotect(&combined)?;
                let text = String::from_utf8(full_plain)
                    .map_err(|e| PlatformError::Other(format!("invalid UTF-8 vault secret: {e}")))?;
                return Ok(Some(Zeroizing::new(text)));
            }
            let text = String::from_utf8(plain)
                .map_err(|e| PlatformError::Other(format!("invalid UTF-8 vault secret: {e}")))?;
            Ok(Some(Zeroizing::new(text)))
        }

        async fn set(&self, service: &str, account: &str, value: &str) -> PlatformResult<()> {
            let primary = Self::target_name(service, account);
            let old_chunks = Self::existing_chunk_count(&primary);
            let encrypted = dpapi_protect(value.as_bytes())?;

            if encrypted.len() <= super::MAX_DIRECT_CRED_BYTES {
                Self::write_raw_cred(&primary, &encrypted)?;
                for idx in 0..old_chunks {
                    let _ = Self::delete_raw_cred(&Self::chunk_target(&primary, idx));
                }
                return Ok(());
            }

            let chunks = super::split_chunks(&encrypted);
            for (idx, chunk) in chunks.iter().enumerate() {
                Self::write_raw_cred(&Self::chunk_target(&primary, idx), chunk)?;
            }
            let manifest = super::encode_chunk_manifest(chunks.len());
            let manifest_encrypted = dpapi_protect(manifest.as_bytes())?;
            Self::write_raw_cred(&primary, &manifest_encrypted)?;
            for idx in chunks.len()..old_chunks {
                let _ = Self::delete_raw_cred(&Self::chunk_target(&primary, idx));
            }
            Ok(())
        }

        async fn delete(&self, service: &str, account: &str) -> PlatformResult<()> {
            let primary = Self::target_name(service, account);
            let old_chunks = Self::existing_chunk_count(&primary);
            for idx in 0..old_chunks {
                let _ = Self::delete_raw_cred(&Self::chunk_target(&primary, idx));
            }
            Self::delete_raw_cred(&primary)
        }

        async fn read_owned_slot(
            &self,
            service: &str,
            base_key: &str,
            max_slots: u8,
        ) -> PlatformResult<SlotRead> {
            self.probe_unlocked_non_interactive().await?;
            let capped = max_slots.min(8);
            let mut foreign_skipped = 0u8;

            for idx in (0..capped).rev() {
                let slot = SlotKind::Numbered(idx);
                let account = Self::slot_account(base_key, slot);
                match self.get(service, &account).await {
                    Ok(Some(v)) => {
                        return Ok(SlotRead {
                            slot: Some(slot),
                            value: Some(v),
                            foreign_slots_skipped: foreign_skipped,
                        });
                    }
                    Ok(None) => {}
                    Err(PlatformError::VaultLocked) => {
                        foreign_skipped = foreign_skipped.saturating_add(1);
                    }
                    Err(e) => return Err(e),
                }
            }

            let spare_account = Self::slot_account(base_key, SlotKind::Spare);
            if let Ok(Some(v)) = self.get(service, &spare_account).await {
                return Ok(SlotRead {
                    slot: Some(SlotKind::Spare),
                    value: Some(v),
                    foreign_slots_skipped: foreign_skipped,
                });
            }

            Ok(SlotRead {
                slot: None,
                value: None,
                foreign_slots_skipped: foreign_skipped,
            })
        }

        async fn write_owned_slot(
            &self,
            service: &str,
            base_key: &str,
            max_slots: u8,
            value: &str,
        ) -> PlatformResult<SlotWrite> {
            self.probe_unlocked_non_interactive().await?;
            let capped = max_slots.min(8);
            for idx in 0..capped {
                let slot = SlotKind::Numbered(idx);
                let account = Self::slot_account(base_key, slot);
                self.set(service, &account, value).await?;
                return Ok(SlotWrite {
                    slot,
                    account_name: account,
                });
            }
            let spare_account = Self::slot_account(base_key, SlotKind::Spare);
            self.set(service, &spare_account, value).await?;
            Ok(SlotWrite {
                slot: SlotKind::Spare,
                account_name: spare_account,
            })
        }
    }
}

#[cfg(target_os = "windows")]
pub use win::WindowsDpapiVault;

/// Maximum DPAPI-encrypted blob size stored directly in a single Windows Credential Manager entry
/// (staying safely below Win32 `CRED_MAX_CREDENTIAL_BLOB_SIZE = 2560`).
pub const MAX_DIRECT_CRED_BYTES: usize = 2400;
/// Size of each chunk when splitting DPAPI-encrypted payloads larger than `MAX_DIRECT_CRED_BYTES`.
pub const CHUNK_SIZE_BYTES: usize = 1800;
const CHUNK_MANIFEST_PREFIX: &str = "SEN_DPAPI_CHUNKED_V1:";

#[must_use]
pub fn encode_chunk_manifest(chunk_count: usize) -> String {
    format!("{CHUNK_MANIFEST_PREFIX}{chunk_count}")
}

#[must_use]
pub fn parse_chunk_manifest(plain: &[u8]) -> Option<usize> {
    let text = std::str::from_utf8(plain).ok()?;
    let rest = text.strip_prefix(CHUNK_MANIFEST_PREFIX)?;
    let count = rest.trim().parse::<usize>().ok()?;
    if count > 0 && count <= 512 {
        Some(count)
    } else {
        None
    }
}

#[must_use]
pub fn split_chunks(data: &[u8]) -> Vec<&[u8]> {
    data.chunks(CHUNK_SIZE_BYTES).collect()
}

#[cfg(test)]
mod tests {
    use super::{
        encode_chunk_manifest, parse_chunk_manifest, split_chunks, CHUNK_SIZE_BYTES,
        MAX_DIRECT_CRED_BYTES,
    };

    #[test]
    fn dpapi_chunk_manifest_and_split_roundtrip_large_telegram_payload() {
        let payload = vec![0xABu8; 50_000];
        assert!(payload.len() > MAX_DIRECT_CRED_BYTES);
        let chunks = split_chunks(&payload);
        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|c| c.len() <= CHUNK_SIZE_BYTES));

        let manifest = encode_chunk_manifest(chunks.len());
        assert_eq!(parse_chunk_manifest(manifest.as_bytes()), Some(chunks.len()));
        assert_eq!(parse_chunk_manifest(b"ordinary-secret"), None);
        assert_eq!(parse_chunk_manifest(b"SEN_DPAPI_CHUNKED_V1:0"), None);

        let reassembled: Vec<u8> = chunks.into_iter().flatten().copied().collect();
        assert_eq!(reassembled, payload);
    }
}
