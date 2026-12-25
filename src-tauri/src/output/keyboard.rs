use async_trait::async_trait;
use enigo::{Direction, Enigo, Key, Keyboard, Settings};

use crate::error::AppError;

use super::{InsertResult, InsertionStrategy, OutputMode, TextOutput};

/// Maximum characters per enigo.text() call to avoid input buffer overflow.
const TYPE_CHUNK_SIZE: usize = 200;
/// Delay between typing chunks.
const TYPE_CHUNK_DELAY_MS: u64 = 5;
/// Base timeout for macOS main-thread keyboard output.
#[cfg(target_os = "macos")]
const MACOS_TYPE_BASE_TIMEOUT_SECS: u64 = 30;
/// Maximum timeout for macOS main-thread keyboard output.
#[cfg(target_os = "macos")]
const MACOS_TYPE_MAX_TIMEOUT_SECS: u64 = 300;

pub struct KeyboardOutput {
    guard: super::OutputGuard,
    #[cfg(target_os = "macos")]
    app_handle: tauri::AppHandle,
}

impl KeyboardOutput {
    pub fn new(app_handle: &tauri::AppHandle) -> Self {
        #[cfg(target_os = "macos")]
        {
            Self {
                app_handle: app_handle.clone(),
                guard: Default::default(),
            }
        }

        #[cfg(not(target_os = "macos"))]
        {
            let _ = app_handle;
            Self {
                guard: Default::default(),
            }
        }
    }

    pub(super) fn guarded(mut self, guard: super::OutputGuard) -> Self {
        self.guard = guard;
        self
    }

    #[cfg(target_os = "macos")]
    async fn type_text_on_main_thread(&self, text: &str) -> Result<(), AppError> {
        let text = text.to_string();
        let timeout = macos_type_timeout(&text);
        let app_handle = self.app_handle.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();

        app_handle
            .run_on_main_thread(move || {
                let mut sent = 0;
                let result = type_text_sync(&text, || false, &mut sent);
                let _ = tx.send(result);
            })
            .map_err(|e| {
                AppError::Output(format!(
                    "Failed to schedule keyboard output on main thread: {}",
                    e
                ))
            })?;

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(AppError::Output(
                "Main thread keyboard output task was dropped".to_string(),
            )),
            Err(_) => Err(AppError::Output(format!(
                "Main thread keyboard output timed out after {:.0}s",
                timeout.as_secs_f64()
            ))),
        }
    }
}

#[async_trait]
impl TextOutput for KeyboardOutput {
    async fn type_text(&self, text: &str) -> Result<InsertResult, AppError> {
        let chars_inserted = text.chars().count();

        #[cfg(target_os = "macos")]
        {
            self.type_text_on_main_thread(text).await?;
            return Ok(InsertResult::inserted(
                InsertionStrategy::Keyboard,
                chars_inserted,
            ));
        }

        #[cfg(not(target_os = "macos"))]
        {
            let text = text.to_string();
            // A blocking OS call can outlive the async insertion after Esc.
            // Closing the receiver prevents subsequent batches from being sent.
            let (alive, receiver) = tokio::sync::oneshot::channel::<()>();
            let guard = self.guard.clone();
            let result = tokio::task::spawn_blocking(move || {
                let mut sent = 0;
                let blocked = std::cell::Cell::new(false);
                let result = type_text_sync(
                    &text,
                    || {
                        let stop = alive.is_closed() || !guard.permits();
                        blocked.set(stop);
                        stop
                    },
                    &mut sent,
                );
                (result, sent, blocked.get())
            })
            .await;
            drop(receiver);
            let (result, sent, blocked) =
                result.map_err(|e| AppError::Output(format!("Spawn blocking error: {e}")))?;
            // Once a prefix is in the receiving app, never replay it as a full paste.
            if result.is_err() && sent != 0 {
                return Ok(InsertResult::partially_inserted(
                    InsertionStrategy::Keyboard,
                    sent,
                ));
            }
            if blocked {
                return Ok(InsertResult::failed(InsertionStrategy::Keyboard));
            }
            result?;
            Ok(InsertResult::inserted(
                InsertionStrategy::Keyboard,
                chars_inserted,
            ))
        }
    }

    fn mode(&self) -> OutputMode {
        OutputMode::Keyboard
    }
}

fn type_text_sync(
    text: &str,
    cancelled: impl Fn() -> bool,
    sent: &mut usize,
) -> Result<(), AppError> {
    #[cfg(target_os = "macos")]
    super::ensure_accessibility_trusted()?;

    super::windows_modifier_guard::wait_for_modifier_release()?;

    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| AppError::Output(format!("Failed to create Enigo: {:?}", e)))?;

    write_batches(text, cancelled, |chunk| {
        if let Some(s) = chunk {
            enigo
                .text(s)
                .map_err(|e| AppError::Output(format!("Failed to type text: {e:?}")))?;
        } else {
            enigo
                .key(Key::Shift, Direction::Press)
                .map_err(|e| AppError::Output(format!("Key error: {:?}", e)))?;
            let click = enigo.key(Key::Return, Direction::Click);
            let release = enigo.key(Key::Shift, Direction::Release);
            click
                .and(release)
                .map_err(|e| AppError::Output(format!("Key error: {e:?}")))?;
        }
        *sent += chunk.map_or(1, |s| s.chars().count());
        Ok(())
    })
}

/// None represents the existing Shift+Enter newline operation.
fn write_batches(
    text: &str,
    cancelled: impl Fn() -> bool,
    mut write: impl FnMut(Option<&str>) -> Result<(), AppError>,
) -> Result<(), AppError> {
    let mut lines = text.split('\n').peekable();
    while let Some(line) = lines.next() {
        let mut chars = line.chars().peekable();
        while chars.peek().is_some() {
            let chunk: String = chars.by_ref().take(TYPE_CHUNK_SIZE).collect();
            if cancelled() {
                return Err(AppError::Output("Keyboard output cancelled".into()));
            }
            write(Some(&chunk))?;
            if !cfg!(target_os = "windows") || chars.peek().is_some() || lines.peek().is_some() {
                std::thread::sleep(std::time::Duration::from_millis(TYPE_CHUNK_DELAY_MS));
            }
        }
        if lines.peek().is_some() {
            if cancelled() {
                return Err(AppError::Output("Keyboard output cancelled".into()));
            }
            write(None)?;
        }
    }

    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_type_timeout(text: &str) -> std::time::Duration {
    let char_count = text.chars().count();
    let chunk_count = if char_count == 0 {
        0
    } else {
        ((char_count - 1) / TYPE_CHUNK_SIZE) + 1
    };
    let seconds =
        (MACOS_TYPE_BASE_TIMEOUT_SECS + chunk_count as u64).min(MACOS_TYPE_MAX_TIMEOUT_SECS);

    std::time::Duration::from_secs(seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_batches_keep_newlines_and_stop_after_cancellation() {
        let rendered = std::cell::RefCell::new(String::new());
        let message = format!(
            "{}\n\n최서준, 137,500원. 취소하지 마세요.",
            "가🧪".repeat(135)
        );
        let append = |part: Option<&str>| {
            rendered.borrow_mut().push_str(part.unwrap_or("\n"));
            Ok(())
        };
        write_batches(&message, || false, append).unwrap();
        assert_eq!(*rendered.borrow(), message);
        rendered.borrow_mut().clear();
        assert!(write_batches(&message, || !rendered.borrow().is_empty(), append).is_err());
        assert_eq!(*rendered.borrow(), "가🧪".repeat(TYPE_CHUNK_SIZE / 2));
    }
}
