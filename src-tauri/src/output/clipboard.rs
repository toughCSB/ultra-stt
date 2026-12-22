use async_trait::async_trait;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use std::sync::Arc;
use std::sync::Mutex;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "macos")]
use macos as native;
#[cfg(target_os = "windows")]
use windows as native;

use crate::error::AppError;

#[cfg(test)]
use super::InsertStatus;
use super::{InsertResult, InsertionStrategy, OutputMode, TextOutput};

/// Delay after writing to clipboard before simulating paste.
const CLIPBOARD_SETTLE_MS: u64 = 20;
const CLIPBOARD_RESTORE_DELAY_MS: u64 = 750;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteShortcut {
    CtrlV,
    CtrlShiftV,
    ShiftInsert,
}

impl PasteShortcut {
    pub fn from_config_value(value: &str) -> Self {
        match value {
            "ctrlShiftV" => Self::CtrlShiftV,
            "shiftInsert" => Self::ShiftInsert,
            _ => Self::CtrlV,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipboardOutputOptions {
    pub restore_after_paste: bool,
    pub paste_shortcut: PasteShortcut,
    pub auto_paste: bool,
}

impl Default for ClipboardOutputOptions {
    fn default() -> Self {
        Self {
            restore_after_paste: true,
            paste_shortcut: PasteShortcut::CtrlV,
            auto_paste: true,
        }
    }
}

pub struct ClipboardOutput {
    guard: super::OutputGuard,
    options: ClipboardOutputOptions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardRestoreScope {
    TextOnly,
    BoundedMultiFormat,
}

pub fn clipboard_restore_scope() -> ClipboardRestoreScope {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        ClipboardRestoreScope::BoundedMultiFormat
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        ClipboardRestoreScope::TextOnly
    }
}

pub fn clipboard_available() -> bool {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        native::available()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        arboard::Clipboard::new().is_ok()
    }
}

impl Default for ClipboardOutput {
    fn default() -> Self {
        Self::new()
    }
}

impl ClipboardOutput {
    pub fn new() -> Self {
        Self::with_options(ClipboardOutputOptions::default())
    }

    pub fn with_options(options: ClipboardOutputOptions) -> Self {
        Self {
            options,
            guard: Default::default(),
        }
    }

    pub(super) fn guarded(mut self, guard: super::OutputGuard) -> Self {
        self.guard = guard;
        self
    }
}

#[cfg(any(target_os = "linux", test))]
fn should_auto_paste_after_clipboard(session_type: &str) -> bool {
    !session_type.eq_ignore_ascii_case("wayland")
}

#[cfg(any(test, not(any(target_os = "windows", target_os = "macos"))))]
#[derive(Debug, Clone, PartialEq, Eq)]
enum ClipboardRestoreDecision {
    Restore(String),
    KeepOutput,
}

#[cfg(any(test, not(any(target_os = "windows", target_os = "macos"))))]
fn clipboard_restore_decision(
    restore_enabled: bool,
    paste_succeeded: bool,
    previous_text: Option<&str>,
    current_text: Option<&str>,
    inserted_text: &str,
) -> ClipboardRestoreDecision {
    if restore_enabled && paste_succeeded && current_text == Some(inserted_text) {
        if let Some(previous_text) = previous_text {
            return ClipboardRestoreDecision::Restore(previous_text.to_string());
        }
    }

    ClipboardRestoreDecision::KeepOutput
}

fn clipboard_insert_result(paste_succeeded: bool, inserted_text: &str) -> InsertResult {
    if paste_succeeded {
        InsertResult::inserted(
            InsertionStrategy::ClipboardPaste,
            inserted_text.chars().count(),
        )
    } else {
        InsertResult::copied_fallback(
            InsertionStrategy::ClipboardPaste,
            inserted_text.chars().count(),
        )
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
#[derive(Debug)]
struct PendingClipboardRestore {
    latest_restore_id: u64,
    original_text: Option<String>,
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
static NEXT_CLIPBOARD_RESTORE_ID: AtomicU64 = AtomicU64::new(1);
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
static PENDING_CLIPBOARD_RESTORE: Mutex<Option<PendingClipboardRestore>> = Mutex::new(None);

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn schedule_clipboard_restore(inserted_text: String, previous_text: Option<String>) {
    let (restore_id, original_text) = remember_pending_clipboard_restore(previous_text);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(CLIPBOARD_RESTORE_DELAY_MS));
        restore_clipboard_if_safe(inserted_text, original_text, restore_id);
    });
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn remember_pending_clipboard_restore(previous_text: Option<String>) -> (u64, Option<String>) {
    let restore_id = NEXT_CLIPBOARD_RESTORE_ID.fetch_add(1, Ordering::SeqCst);
    let original_text = {
        let mut pending = PENDING_CLIPBOARD_RESTORE
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let original = pending
            .as_ref()
            .map(|batch| batch.original_text.clone())
            .unwrap_or(previous_text);
        *pending = Some(PendingClipboardRestore {
            latest_restore_id: restore_id,
            original_text: original.clone(),
        });
        original
    };
    (restore_id, original_text)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn is_latest_clipboard_restore(restore_id: u64) -> bool {
    matches!(
        PENDING_CLIPBOARD_RESTORE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref(),
        Some(batch) if batch.latest_restore_id == restore_id
    )
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn clear_pending_clipboard_restore(restore_id: u64) {
    let mut pending = PENDING_CLIPBOARD_RESTORE
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if matches!(pending.as_ref(), Some(batch) if batch.latest_restore_id == restore_id) {
        pending.take();
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn restore_clipboard_if_safe(
    inserted_text: String,
    original_text: Option<String>,
    restore_id: u64,
) {
    if !is_latest_clipboard_restore(restore_id) {
        return;
    }

    let mut clipboard = match arboard::Clipboard::new() {
        Ok(clipboard) => clipboard,
        Err(error) => {
            tracing::warn!("Failed to reopen clipboard for restore: {error}");
            clear_pending_clipboard_restore(restore_id);
            return;
        }
    };
    let current_text = clipboard.get_text().ok();

    if let ClipboardRestoreDecision::Restore(value) = clipboard_restore_decision(
        true,
        true,
        original_text.as_deref(),
        current_text.as_deref(),
        &inserted_text,
    ) {
        if let Err(error) = clipboard.set_text(value) {
            tracing::warn!("Failed to restore previous clipboard text: {error}");
        }
    }

    clear_pending_clipboard_restore(restore_id);
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
struct NativePending {
    id: u64,
    generation: u64,
    snapshot: Arc<native::Snapshot>,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
static NATIVE_PENDING: Mutex<Option<NativePending>> = Mutex::new(None);
#[cfg(any(target_os = "windows", target_os = "macos"))]
static NATIVE_PASTE_LOCK: Mutex<()> = Mutex::new(());
#[cfg(any(target_os = "windows", target_os = "macos"))]
static NEXT_NATIVE_ID: AtomicU64 = AtomicU64::new(1);

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn discard_confirmed_changed<T>(
    pending: &mut Option<T>,
    observed: Option<u64>,
    generation: impl Fn(&T) -> u64,
) {
    if pending
        .as_ref()
        .is_some_and(|old| observed.is_some_and(|id| id != generation(old)))
    {
        pending.take();
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn generation_current(expected: u64, observed: Option<u64>) -> bool {
    observed == Some(expected)
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
struct NativeWrite {
    generation: u64,
    restore_id: Option<u64>,
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn native_write(text: &str, auto_paste: bool, restore: bool) -> Result<NativeWrite, AppError> {
    let mut pending = NATIVE_PENDING.lock().unwrap_or_else(|e| e.into_inner());
    let observed = native::generation();
    discard_confirmed_changed(&mut pending, observed, |old| old.generation);
    let (snapshot, expected) = if auto_paste && restore {
        match pending
            .as_ref()
            .filter(|old| observed == Some(old.generation))
        {
            Some(old) => (Some(Arc::clone(&old.snapshot)), Some(old.generation)),
            None => {
                let (snapshot, generation) = native::capture().ok_or_else(|| {
                    AppError::Output(
                        "Clipboard formats cannot be safely snapshotted; paste was not attempted"
                            .into(),
                    )
                })?;
                let original = match pending.as_ref() {
                    Some(old) if old.generation == generation => Arc::clone(&old.snapshot),
                    _ => Arc::new(snapshot),
                };
                (Some(original), Some(generation))
            }
        }
    } else {
        (None, None)
    };
    let (generation, same_source) =
        native::write_text(text, auto_paste, expected, snapshot.as_deref())
            .map_err(|e| AppError::Output(format!("Failed to set clipboard: {e}")))?;
    pending.take();
    if same_source {
        if let Some(snapshot) = snapshot {
            let id = NEXT_NATIVE_ID.fetch_add(1, Ordering::SeqCst);
            *pending = Some(NativePending {
                id,
                generation,
                snapshot,
            });
            return Ok(NativeWrite {
                generation,
                restore_id: Some(id),
            });
        }
    }
    Ok(NativeWrite {
        generation,
        restore_id: None,
    })
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn native_cancel(id: Option<u64>) {
    let mut pending = NATIVE_PENDING.lock().unwrap_or_else(|e| e.into_inner());
    if id.is_some_and(|id| pending.as_ref().is_some_and(|p| p.id == id)) {
        pending.take();
    }
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn schedule_native_restore(id: Option<u64>) {
    let Some(id) = id else {
        return;
    };
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(CLIPBOARD_RESTORE_DELAY_MS));
        for attempt in 0..3 {
            let paste_guard = NATIVE_PASTE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let mut pending = NATIVE_PENDING.lock().unwrap_or_else(|e| e.into_inner());
            let Some(old) = pending.as_ref().filter(|p| p.id == id) else {
                return;
            };
            match native::restore(&old.snapshot, old.generation) {
                Ok(()) => {
                    pending.take();
                    return;
                }
                Err(error)
                    if (error == "Clipboard is busy" || error == "Pasteboard unavailable")
                        && attempt < 2 =>
                {
                    drop(pending);
                    drop(paste_guard);
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(error) => {
                    tracing::warn!("Clipboard restore skipped or failed: {error}");
                    pending.take();
                    return;
                }
            }
        }
    });
}

#[cfg(not(target_os = "macos"))]
fn paste_keys(shortcut: PasteShortcut) -> (Vec<enigo::Key>, enigo::Key) {
    use enigo::Key;
    match shortcut {
        PasteShortcut::CtrlV => (vec![Key::Control], Key::Unicode('v')),
        PasteShortcut::CtrlShiftV => (vec![Key::Control, Key::Shift], Key::Unicode('v')),
        PasteShortcut::ShiftInsert => (vec![Key::Shift], Key::Insert),
    }
}

fn simulate_paste(
    shortcut: PasteShortcut,
    expected_generation: Option<u64>,
    guard: &super::OutputGuard,
) -> Result<(), AppError> {
    #[cfg(target_os = "macos")]
    super::ensure_accessibility_trusted()?;

    super::windows_modifier_guard::wait_for_modifier_release()?;
    if !guard.permits() {
        return Err(AppError::Output("Paste cancelled or target changed".into()));
    }
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    if expected_generation.is_some_and(|id| !generation_current(id, native::generation())) {
        return Err(AppError::Output(
            "Clipboard changed before paste; paste was not attempted".into(),
        ));
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let _ = expected_generation;

    use enigo::{Direction, Enigo, Keyboard, Settings};
    #[cfg(target_os = "macos")]
    let (modifiers, primary) = (vec![enigo::Key::Meta], enigo::Key::Other(0x09));
    #[cfg(not(target_os = "macos"))]
    let (modifiers, primary) = paste_keys(shortcut);
    #[cfg(target_os = "macos")]
    let _ = shortcut;
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| AppError::Output(format!("Failed to create Enigo: {:?}", e)))?;

    let mut pressed = 0usize;
    let mut first_error: Option<String> = None;

    for modifier in &modifiers {
        if let Err(error) = enigo.key(*modifier, Direction::Press) {
            first_error = Some(format!("Key press error: {:?}", error));
            break;
        }
        pressed += 1;
    }

    if first_error.is_none() {
        if let Err(error) = enigo.key(primary, Direction::Click) {
            first_error = Some(format!("Key click error: {:?}", error));
        }
    }

    for modifier in modifiers[..pressed].iter().rev() {
        if let Err(error) = enigo.key(*modifier, Direction::Release) {
            if first_error.is_none() {
                first_error = Some(format!("Key release error: {:?}", error));
            }
        }
    }

    match first_error {
        Some(error) => Err(AppError::Output(error)),
        None => Ok(()),
    }
}

#[async_trait]
impl TextOutput for ClipboardOutput {
    async fn type_text(&self, text: &str) -> Result<InsertResult, AppError> {
        let text = text.to_string();
        let options = self.options;
        let guard = self.guard.clone();
        tokio::task::spawn_blocking(move || -> Result<InsertResult, AppError> {
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            let _paste = NATIVE_PASTE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            let written = native_write(&text, options.auto_paste, options.restore_after_paste)?;

            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            let previous_text = {
                let mut clipboard = arboard::Clipboard::new()
                    .map_err(|e| AppError::Output(format!("Failed to access clipboard: {}", e)))?;
                let previous_text = clipboard.get_text().ok();

                clipboard
                    .set_text(&text)
                    .map_err(|e| AppError::Output(format!("Failed to set clipboard: {}", e)))?;
                previous_text
            };

            if !options.auto_paste {
                return Ok(InsertResult::copied_fallback(
                    InsertionStrategy::ClipboardCopyOnly,
                    text.chars().count(),
                ));
            }

            std::thread::sleep(std::time::Duration::from_millis(CLIPBOARD_SETTLE_MS));

            #[cfg(any(target_os = "windows", target_os = "macos"))]
            if !generation_current(written.generation, native::generation()) {
                native_cancel(written.restore_id);
                return Err(AppError::Output(
                    "Clipboard changed before paste; paste was not attempted".into(),
                ));
            }

            #[cfg(target_os = "linux")]
            if !should_auto_paste_after_clipboard(&crate::platform::current_session_type()) {
                return Ok(InsertResult::copied_fallback(
                    InsertionStrategy::ClipboardCopyOnly,
                    text.chars().count(),
                ));
            }

            #[cfg(any(target_os = "windows", target_os = "macos"))]
            let expected_generation = Some(written.generation);
            #[cfg(not(any(target_os = "windows", target_os = "macos")))]
            let expected_generation = None;
            if let Err(error) = simulate_paste(options.paste_shortcut, expected_generation, &guard)
            {
                #[cfg(any(target_os = "windows", target_os = "macos"))]
                {
                    native_cancel(written.restore_id);
                    if !generation_current(written.generation, native::generation()) {
                        return Err(error);
                    }
                }
                tracing::warn!("Clipboard paste failed; leaving output text on clipboard: {error}");
                let mut result = clipboard_insert_result(false, &text);
                result.message = Some(error.to_string());
                return Ok(result);
            }

            if options.restore_after_paste {
                #[cfg(any(target_os = "windows", target_os = "macos"))]
                schedule_native_restore(written.restore_id);
                #[cfg(not(any(target_os = "windows", target_os = "macos")))]
                schedule_clipboard_restore(text.clone(), previous_text);
            }

            Ok(clipboard_insert_result(true, &text))
        })
        .await
        .map_err(|e| AppError::Output(format!("Spawn blocking error: {}", e)))?
    }

    fn mode(&self) -> OutputMode {
        OutputMode::Clipboard
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wayland_clipboard_output_is_copy_only() {
        assert!(!should_auto_paste_after_clipboard("wayland"));
        assert!(!should_auto_paste_after_clipboard("WAYLAND"));
    }

    #[test]
    fn x11_clipboard_output_keeps_auto_paste() {
        assert!(should_auto_paste_after_clipboard("x11"));
        assert!(should_auto_paste_after_clipboard("unknown"));
    }

    #[test]
    fn clipboard_restore_decision_restores_only_after_successful_unchanged_paste() {
        assert_eq!(
            clipboard_restore_decision(true, true, Some("before"), Some("inserted"), "inserted"),
            ClipboardRestoreDecision::Restore("before".to_string())
        );
    }

    #[test]
    fn clipboard_restore_decision_keeps_output_when_paste_failed() {
        assert_eq!(
            clipboard_restore_decision(true, false, Some("before"), Some("inserted"), "inserted"),
            ClipboardRestoreDecision::KeepOutput
        );
    }

    #[test]
    fn clipboard_restore_decision_keeps_user_changed_clipboard() {
        assert_eq!(
            clipboard_restore_decision(
                true,
                true,
                Some("before"),
                Some("user-copied-something-else"),
                "inserted",
            ),
            ClipboardRestoreDecision::KeepOutput
        );
    }

    #[test]
    fn clipboard_restore_decision_respects_disabled_restore() {
        assert_eq!(
            clipboard_restore_decision(false, true, Some("before"), Some("inserted"), "inserted"),
            ClipboardRestoreDecision::KeepOutput
        );
    }

    #[test]
    fn paste_shortcut_defaults_unknown_values_to_ctrl_v() {
        assert_eq!(PasteShortcut::from_config_value(""), PasteShortcut::CtrlV);
        assert_eq!(
            PasteShortcut::from_config_value("something-else"),
            PasteShortcut::CtrlV
        );
    }

    #[test]
    fn paste_shortcut_parses_terminal_friendly_shortcuts() {
        assert_eq!(
            PasteShortcut::from_config_value("ctrlShiftV"),
            PasteShortcut::CtrlShiftV
        );
        assert_eq!(
            PasteShortcut::from_config_value("shiftInsert"),
            PasteShortcut::ShiftInsert
        );
    }

    #[test]
    fn clipboard_result_marks_paste_failure_as_copied_fallback() {
        let result = clipboard_insert_result(false, "typed text");

        assert_eq!(result.status, InsertStatus::CopiedFallback);
        assert_eq!(result.strategy_used, InsertionStrategy::ClipboardPaste);
        assert_eq!(result.chars_inserted, 0);
        assert_eq!(result.chars_copied, 10);
    }

    #[test]
    fn clipboard_restore_scope_matches_platform() {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        assert_eq!(
            clipboard_restore_scope(),
            ClipboardRestoreScope::BoundedMultiFormat
        );
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        assert_eq!(clipboard_restore_scope(), ClipboardRestoreScope::TextOnly);
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    #[test]
    fn busy_retry_keeps_prior_and_same_text_recopy_invalidates_generation() {
        let mut pending = Some((41u64, "original snapshot"));
        // A busy clipboard has no observed generation: the previous timer must survive.
        discard_confirmed_changed(&mut pending, None, |p| p.0);
        assert!(pending.is_some());
        discard_confirmed_changed(&mut pending, Some(41), |p| p.0);
        assert!(pending.is_some());
        assert!(!generation_current(41, Some(42))); // Same text copied again, new OS ID.
        discard_confirmed_changed(&mut pending, Some(42), |p| p.0);
        assert!(pending.is_none());
    }
}
