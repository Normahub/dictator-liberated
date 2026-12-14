use std::time::Duration;

use dictator_liberated_platform_common::{
    ClipboardGuard, ClipboardSnapshot, FocusSnapshot, InputAndAccessibility,
};

use crate::error::CoreResult;

pub const MAX_UNICODE_CHUNK_UTF16: usize = 20;
pub const REACTIVATE_APP_TIMEOUT_MS: u64 = 220;
pub const CLIPBOARD_RESTORE_DELAY_MS: u64 = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertionContext {
    pub origin_app_pid: u32,
    pub copy_only: bool,
    pub accessibility_granted: bool,
    pub restore_clipboard: bool,
    pub vm_takeover_active: bool,
    pub pre_snapshot: Option<ClipboardSnapshot>,
    pub restore_delay_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InsertionOutcome {
    InsertedViaPaste {
        clipboard_restored: bool,
    },
    InsertedViaUnicodeChunks,
    InsertedViaUiAutomationFallback,
    CopiedOnly {
        notice: String,
    },
    FocusMovedCopied {
        interrupting_app: String,
        notice: String,
    },
    VmDesktopCopied {
        notice: String,
    },
    AbortedSecureField {
        warning: String,
    },
}

/// 5-priority smart insertion router with password/secure protection and `ClipboardGuard`
/// concealed-data & change-counter safety (Ch 12.5.3).
pub async fn route_final_insertion(
    text: &str,
    ctx: InsertionContext,
    input: &dyn InputAndAccessibility,
    clipboard: &dyn ClipboardGuard,
) -> CoreResult<InsertionOutcome> {
    let focus: FocusSnapshot = input.query_focus_snapshot(300).await?;
    let os_secure_locked = input.is_secure_keyboard_locked().await.unwrap_or(false);

    // Priority 1: Password / secure field -> abort unconditionally with security warning
    if focus.is_password_or_secure {
        return Ok(InsertionOutcome::AbortedSecureField {
            warning: "Dictation blocked in password or secure input field".into(),
        });
    }

    // Priority 2: Copy-only, missing Accessibility, or OS secure keyboard lock -> persistent copy
    if ctx.copy_only || !ctx.accessibility_granted || os_secure_locked {
        clipboard.write_transient_text(text).await?;
        let reason = if os_secure_locked {
            "OS secure input active — copied to clipboard"
        } else if !ctx.accessibility_granted {
            "Accessibility permission missing — copied to clipboard"
        } else {
            "Copied to clipboard"
        };
        return Ok(InsertionOutcome::CopiedOnly {
            notice: reason.to_string(),
        });
    }

    // Priority 3: VM desktop viewport takeover -> copy instead of blind paste
    if ctx.vm_takeover_active {
        clipboard.write_transient_text(text).await?;
        return Ok(InsertionOutcome::VmDesktopCopied {
            notice: "VM desktop takeover active — copied to clipboard".into(),
        });
    }

    // Priority 4: Focus moved to another process -> copy + notice naming interrupting app
    if focus.app_pid != ctx.origin_app_pid {
        clipboard.write_transient_text(text).await?;
        return Ok(InsertionOutcome::FocusMovedCopied {
            interrupting_app: focus.app_name.clone(),
            notice: format!("Focus moved to {} — copied to clipboard", focus.app_name),
        });
    }

    // Priority 5: Host app frontmost -> reactivate if needed, check off-focus, paste & restore clipboard
    let _ = input
        .reactivate_app(ctx.origin_app_pid, REACTIVATE_APP_TIMEOUT_MS)
        .await;

    let pre_paste_focus = input.query_focus_snapshot(300).await?;
    if pre_paste_focus.is_password_or_secure {
        return Ok(InsertionOutcome::AbortedSecureField {
            warning: "Dictation blocked in password or secure input field".into(),
        });
    }
    if pre_paste_focus.off_focus && input.mutate_focused_text(text, None).await.is_ok() {
        return Ok(InsertionOutcome::InsertedViaUiAutomationFallback);
    }

    if text.encode_utf16().count() <= MAX_UNICODE_CHUNK_UTF16 * 3 && ctx.pre_snapshot.is_none() {
        input
            .send_unicode_chunks(text, MAX_UNICODE_CHUNK_UTF16)
            .await?;
        return Ok(InsertionOutcome::InsertedViaUnicodeChunks);
    }

    let snapshot = match ctx.pre_snapshot {
        Some(s) => s,
        None => clipboard.capture_snapshot().await?,
    };
    let expected_after_write = clipboard.write_transient_text(text).await?;
    input.send_paste_shortcut().await?;

    let mut restored = false;
    if ctx.restore_clipboard && snapshot.is_restorable {
        if ctx.restore_delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(ctx.restore_delay_ms)).await;
        }
        let current_cc = clipboard.change_count().await?;
        if current_cc == expected_after_write {
            restored = clipboard.restore_if_unchanged(&snapshot).await?;
        }
    }

    Ok(InsertionOutcome::InsertedViaPaste {
        clipboard_restored: restored,
    })
}
