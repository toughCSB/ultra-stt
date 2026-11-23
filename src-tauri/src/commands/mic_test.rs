use std::time::Duration;

use serde::Serialize;
use tauri::{State, Window};

use crate::audio::capture::CaptureBusy;
use crate::audio::{AudioCaptureHandle, AudioConfig, STARTUP_TIMEOUT};
use crate::commands::ask::AskDictationState;
use crate::pipeline::{PipelineHandle, PipelineState};

const TEST_DURATION: Duration = Duration::from_secs(3);
const STOP_TIMEOUT: Duration = Duration::from_secs(2);
const SILENCE_FLOOR_DBFS: f64 = -90.0;
const SIGNAL_THRESHOLD_DBFS: f64 = -50.0;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MicrophoneInputTestResult {
    device_name: String,
    sample_rate: u32,
    peak_dbfs: f64,
    has_signal: bool,
    /// Number of samples received from the existing 16 kHz mono capture path.
    sample_count: u64,
}

#[derive(Default)]
struct SignalMetrics {
    sample_count: u64,
    peak_rms: f64,
}

impl SignalMetrics {
    fn observe_pcm16(&mut self, bytes: &[u8]) -> Result<(), String> {
        if !bytes.len().is_multiple_of(2) {
            return Err("microphone_capture_failed: malformed PCM chunk".into());
        }
        let samples = bytes.chunks_exact(2);
        let count = samples.len();
        if count == 0 {
            return Ok(());
        }
        let mut power = 0.0_f64;
        for sample in samples {
            let value = i16::from_le_bytes([sample[0], sample[1]]) as f64 / 32768.0;
            power += value * value;
        }
        self.sample_count += count as u64;
        self.peak_rms = self.peak_rms.max((power / count as f64).sqrt());
        Ok(())
    }

    fn peak_dbfs(&self) -> f64 {
        if self.peak_rms <= 0.0 {
            SILENCE_FLOOR_DBFS
        } else {
            (20.0 * self.peak_rms.log10()).max(SILENCE_FLOOR_DBFS)
        }
    }

    fn finish(
        self,
        device_name: String,
        sample_rate: u32,
    ) -> Result<MicrophoneInputTestResult, String> {
        if self.sample_count == 0 {
            return Err("microphone_no_samples".into());
        }
        let peak_dbfs = self.peak_dbfs();
        Ok(MicrophoneInputTestResult {
            device_name,
            sample_rate,
            peak_dbfs,
            has_signal: peak_dbfs > SIGNAL_THRESHOLD_DBFS,
            sample_count: self.sample_count,
        })
    }
}

fn ensure_can_test(
    window_label: &str,
    pipeline_state: PipelineState,
    ask_busy: bool,
) -> Result<(), String> {
    if window_label != "main" {
        return Err("microphone_unavailable: main window required".into());
    }
    if pipeline_state != PipelineState::Idle || ask_busy {
        return Err("microphone_busy".into());
    }
    Ok(())
}

fn map_start_error(error: anyhow::Error) -> String {
    if error.is::<CaptureBusy>() {
        "microphone_busy".to_string()
    } else {
        format!("microphone_unavailable: {error}")
    }
}

/// Only an explicit invocation from the main window starts this local capture.
/// PCM is reduced to counters in memory and never stored or sent to a provider.
#[tauri::command]
pub async fn test_microphone_input(
    window: Window,
    pipeline: State<'_, PipelineHandle>,
    ask: State<'_, AskDictationState>,
) -> Result<MicrophoneInputTestResult, String> {
    ensure_can_test(window.label(), pipeline.current_state(), ask.is_busy())?;
    capture_input_metrics().await
}

async fn capture_input_metrics() -> Result<MicrophoneInputTestResult, String> {
    // AudioCaptureHandle::start owns a process-wide capture slot. A hotkey or Ask
    // starting after the state check cannot open a second microphone stream.
    let (mut handle, mut chunks) =
        AudioCaptureHandle::start(AudioConfig::default()).map_err(map_start_error)?;
    let ready_at = tokio::time::timeout(STARTUP_TIMEOUT, handle.wait_until_ready())
        .await
        .map_err(|_| "microphone_unavailable: capture startup timed out".to_string())?
        .map_err(|error| format!("microphone_unavailable: {error}"))?;
    let device = handle
        .device_info()
        .ok_or_else(|| "microphone_unavailable: capture device details missing".to_string())?;
    let device_name = device
        .device_name
        .ok_or_else(|| "microphone_unavailable: input device name unavailable".to_string())?;

    let mut metrics = SignalMetrics::default();
    let deadline = ready_at.monotonic + TEST_DURATION;
    loop {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, chunks.recv()).await {
            Ok(Some(bytes)) => metrics.observe_pcm16(&bytes)?,
            Ok(None) => {
                return Err(format!(
                    "microphone_capture_failed: {}",
                    handle
                        .runtime_error()
                        .unwrap_or_else(|| "capture ended before 3 seconds".into())
                ));
            }
            Err(_) => break,
        }
        if let Some(error) = handle.runtime_error() {
            return Err(format!("microphone_capture_failed: {error}"));
        }
    }

    handle.stop();
    tokio::time::timeout(STOP_TIMEOUT, async {
        while let Some(bytes) = chunks.recv().await {
            metrics.observe_pcm16(&bytes)?;
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|_| "microphone_capture_failed: capture stop timed out".to_string())??;
    if let Some(error) = handle.runtime_error() {
        return Err(format!("microphone_capture_failed: {error}"));
    }
    metrics.finish(device_name, device.sample_rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_has_finite_floor_and_samples() {
        let mut metrics = SignalMetrics::default();
        metrics.observe_pcm16(&[0; 640]).unwrap();
        let result = metrics.finish("fixture".into(), 48_000).unwrap();
        assert_eq!(result.sample_count, 320);
        assert_eq!(result.peak_dbfs, SILENCE_FLOOR_DBFS);
        assert!(!result.has_signal);
    }

    #[test]
    fn no_samples_and_busy_are_distinct_from_silence() {
        assert_eq!(
            SignalMetrics::default()
                .finish("fixture".into(), 48_000)
                .unwrap_err(),
            "microphone_no_samples"
        );
        assert_eq!(
            ensure_can_test("main", PipelineState::Recording, false),
            Err("microphone_busy".into())
        );
        assert_eq!(
            ensure_can_test("main", PipelineState::Idle, true),
            Err("microphone_busy".into())
        );
        assert!(ensure_can_test("main", PipelineState::Idle, false).is_ok());
        assert!(ensure_can_test("capsule", PipelineState::Idle, false).is_err());
        assert_eq!(
            map_start_error(anyhow::Error::new(CaptureBusy)),
            "microphone_busy"
        );
        assert_eq!(
            map_start_error(anyhow::anyhow!("no input device")),
            "microphone_unavailable: no input device"
        );
    }

    #[test]
    fn peak_uses_loudest_chunk_rms() {
        let mut metrics = SignalMetrics::default();
        metrics.observe_pcm16(&0_i16.to_le_bytes()).unwrap();
        metrics.observe_pcm16(&16384_i16.to_le_bytes()).unwrap();
        assert_eq!(metrics.sample_count, 2);
        assert!((metrics.peak_dbfs() + 6.0206).abs() < 0.001);
    }

    #[tokio::test]
    #[ignore = "requires ULTRA_STT_REAL_MIC_SMOKE=1 and OS microphone permission"]
    async fn real_microphone_smoke_without_storage_or_network() {
        assert!(
            matches!(
                std::env::var("ULTRA_STT_REAL_MIC_SMOKE").as_deref(),
                Ok("1")
            ),
            "Set ULTRA_STT_REAL_MIC_SMOKE=1 only when explicitly running this ignored test"
        );
        let result = capture_input_metrics().await.unwrap();
        assert!(!result.device_name.is_empty());
        assert!(result.sample_rate > 0);
        assert!(result.sample_count > 0);
        assert!(result.peak_dbfs.is_finite());
    }
}
