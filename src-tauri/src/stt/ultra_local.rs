//! Owned project-local CUDA speech service. Taking the owner out of the warm slot
//! ensures dropping a cancelled inference closes the Job instead of retaining GPU work.
use super::{whisper_compat::WhisperCompatProvider, SttConfig, SttProvider, TranscriptEvent};
use crate::{
    error::AppError,
    local_process::{Limits, LocalProcess},
};
use async_trait::async_trait;
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

pub const BASE: &str = "http://127.0.0.1:17845/v1";
pub const MODEL: &str = "Systran/faster-whisper-large-v3";
const COHERE: &str = "CohereLabs/cohere-transcribe-2.0";
pub fn cohere_available() -> bool {
    let Some(root) = std::env::var_os("ULTRA_STT_ROOT")
        .map(std::path::PathBuf::from)
        .filter(|r| r.is_absolute())
    else {
        return false;
    };
    let dir = root.join("models/cohere-transcribe-2-fp16");
    [
        "common/features.onnx",
        "common/features.onnx.data",
        "common/vocab.json",
        "common/prompts.json",
        "2b-fp16/2b_encoder_fp16.onnx",
        "2b-fp16/2b_encoder_fp16.onnx.data",
        "2b-fp16/2b_first_fp16.onnx",
        "2b-fp16/2b_first_fp16.onnx.data",
        "2b-fp16/2b_step_fp16.onnx",
        "2b-fp16/2b_step_fp16.onnx.data",
    ]
    .iter()
    .all(|p| dir.join(p).is_file())
}
// A long CPU job must not own the CUDA live slot or its process lifetime.
static BATCH: OnceLock<Mutex<Option<Service>>> = OnceLock::new();
fn slot_for(cohere: bool) -> &'static Mutex<Option<Service>> {
    if cohere {
        BATCH.get_or_init(|| Mutex::new(None))
    } else {
        service()
    }
}

fn checked_port(endpoint: Option<&str>, cohere: bool) -> Result<u16, AppError> {
    let port = endpoint
        .and_then(|s| s.strip_prefix("http://127.0.0.1:"))
        .and_then(|s| s.strip_suffix("/v1"))
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| error("invalid local endpoint"))?;
    if (cohere && port >= 1024 && !matches!(port, 17845 | 17846))
        || (!cohere && endpoint == Some(BASE))
    {
        Ok(port)
    } else {
        Err(error("wrong local port"))
    }
}
const MAX_PCM: usize = 24 * 1024 * 1024;
struct Service {
    owner: LocalProcess,
    port: u16,
    secret: String,
}
static SERVICE: OnceLock<Mutex<Option<Service>>> = OnceLock::new();
static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
fn service() -> &'static Mutex<Option<Service>> {
    SERVICE.get_or_init(|| Mutex::new(None))
}
fn error(detail: impl std::fmt::Display) -> AppError {
    AppError::Config(format!("Local speech service: {detail}"))
}
fn client() -> Result<reqwest::Client, AppError> {
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(error)?;
    let _ = CLIENT.set(client.clone());
    Ok(client)
}
fn root() -> Result<std::path::PathBuf, AppError> {
    let path = std::env::var_os("ULTRA_STT_ROOT")
        .ok_or_else(|| error("ULTRA_STT_ROOT is unset; launch via start-ultra-stt.ps1"))?;
    let path = std::path::PathBuf::from(path);
    if !path.is_absolute() {
        return Err(error("ULTRA_STT_ROOT must be absolute"));
    }
    Ok(path)
}
async fn start(cohere: bool) -> Result<Service, AppError> {
    let started = Instant::now();
    let root = root()?;
    let interpreter = root.join(".venv/Scripts/python.exe");
    let app = root.join("opentypeless");
    let secret = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let limits = Limits {
        stdin: 256,
        stdout: 512,
        stderr: 16 * 1024,
        deadline: Duration::from_secs(120),
    };
    let mut owner = LocalProcess::spawn(interpreter, limits, |command| {
        command
            .args(["-m", "local_stt.server"])
            .current_dir(&app)
            .env("ULTRA_STT_ROOT", &root)
            .env("ULTRA_STT_BATCH_START", if cohere { "1" } else { "0" })
            .env("ULTRA_STT_COHERE", if cohere { "1" } else { "0" })
            .env("ULTRA_STT_PRIVATE_BATCH", if cohere { "1" } else { "0" })
            .env("HF_HUB_OFFLINE", "1");
    })
    .map_err(error)?;
    let bootstrap = serde_json::json!({"protocol":1,"session_secret":secret}).to_string() + "\n";
    let deadline = Instant::now() + limits.deadline;
    owner
        .send_stdin(bootstrap.as_bytes(), limits.stdin, limits.deadline)
        .await
        .map_err(error)?;
    let remaining = deadline.saturating_duration_since(Instant::now());
    let line = owner
        .ready_line(limits.stdout, remaining)
        .await
        .map_err(error)?;
    let ready: serde_json::Value = serde_json::from_slice(&line).map_err(error)?;
    if ready["event"] != "ready"
        || ready["protocol"] != 1
        || ready["pid"].as_u64().is_none_or(|pid| pid == 0)
    {
        return Err(error("invalid helper readiness event"));
    }
    tracing::info!(
        startup_ms = started.elapsed().as_millis() as u64,
        "Local speech service ready"
    );
    let port = checked_port(ready["endpoint"].as_str(), cohere)?;
    Ok(Service {
        owner,
        secret,
        port,
    })
}

async fn warm_slot(cohere: bool) -> Result<(), AppError> {
    let mut slot = slot_for(cohere).lock().await;
    if slot.is_none() {
        *slot = Some(start(cohere).await?);
    }
    Ok(())
}

pub async fn warm() -> Result<(), AppError> {
    warm_slot(cohere_available()).await
}

/// Only model initialization can outlive the caller. No audio or hints enter this task.
pub async fn warm_live() -> Result<(), AppError> {
    tokio::spawn(warm_slot(false)).await.map_err(error)?
}

pub async fn transcribe(pcm: &[u8], language: Option<&str>) -> Result<Option<String>, AppError> {
    request(pcm, language, None).await
}

/// Fast greedy pass for live typing; `prompt` carries earlier typed text and
/// `hotwords` the user's dictionary terms.
pub async fn transcribe_live(
    pcm: &[u8],
    language: Option<&str>,
    prompt: &str,
    hotwords: &str,
) -> Result<Option<String>, AppError> {
    request(pcm, language, Some((prompt, hotwords))).await
}

async fn request(
    pcm: &[u8],
    language: Option<&str>,
    live_hints: Option<(&str, &str)>,
) -> Result<Option<String>, AppError> {
    if pcm.len() > MAX_PCM || !pcm.len().is_multiple_of(2) {
        return Err(error("invalid PCM length"));
    }
    if pcm.is_empty() {
        return Ok(None);
    }
    let cohere = live_hints.is_none() && cohere_available();
    let mut slot = slot_for(cohere).lock().await;
    let owned = match slot.take() {
        Some(owned) => owned,
        None => start(cohere).await?,
    };
    // If this future is cancelled, `owned` is dropped and its Job kills all descendants.
    let wav = WhisperCompatProvider::build_wav(pcm, 16000);
    let file = reqwest::multipart::Part::bytes(wav)
        .file_name("audio.wav")
        .mime_str("audio/wav")
        .map_err(error)?;
    let mut form = reqwest::multipart::Form::new()
        .text("model", if cohere { COHERE } else { MODEL })
        .part("file", file);
    if let Some(lang) = language.filter(|lang| *lang != "multi") {
        form = form.text("language", lang.to_string());
    }
    if let Some((prompt, hotwords)) = live_hints {
        form = form.text("mode", "live");
        if !prompt.is_empty() {
            form = form.text("prompt", prompt.to_string());
        }
        if !hotwords.is_empty() {
            form = form.text("hotwords", hotwords.to_string());
        }
    }
    let request_start = Instant::now();
    let response = client()?
        .post(format!(
            "http://127.0.0.1:{}/v1/audio/transcriptions",
            owned.port
        ))
        .timeout(super::processing_budget::recognition(
            super::processing_budget::pcm_seconds(pcm.len(), 16000),
        ))
        .header("X-Ultra-STT-Session", &owned.secret)
        .multipart(form)
        .send()
        .await
        .map_err(error)?;
    if !response.status().is_success() {
        return Err(error(format!("HTTP {}", response.status())));
    }
    let payload: serde_json::Value = response.json().await.map_err(error)?;
    let text = payload["text"]
        .as_str()
        .ok_or_else(|| error("missing transcription"))?
        .trim()
        .to_owned();
    tracing::info!(
        request_ms = request_start.elapsed().as_millis() as u64,
        audio_ms = pcm.len() / 32,
        "Local speech transcription completed"
    );
    *slot = Some(owned); // successful inference retains the ready CUDA model
    Ok((!text.is_empty()).then_some(text))
}

#[derive(Default)]
pub struct UltraLocalProvider {
    buffer: Vec<u8>,
    config: Option<SttConfig>,
}
impl UltraLocalProvider {
    pub fn new() -> Self {
        Self::default()
    }
}
#[async_trait]
impl SttProvider for UltraLocalProvider {
    async fn connect(&mut self, config: &SttConfig) -> Result<(), AppError> {
        if config.sample_rate != 16000 {
            return Err(error("16 kHz PCM is required"));
        }
        self.config = Some(config.clone());
        self.buffer.clear();
        Ok(())
    }
    async fn send_audio(&mut self, chunk: &[u8]) -> Result<(), AppError> {
        if self.buffer.len().saturating_add(chunk.len()) > MAX_PCM {
            return Err(error("PCM limit exceeded"));
        }
        self.buffer.extend_from_slice(chunk);
        Ok(())
    }
    async fn recv_transcript(&mut self) -> Result<Option<TranscriptEvent>, AppError> {
        std::future::pending().await
    }
    async fn disconnect(&mut self) -> Result<Option<String>, AppError> {
        let config = self.config.take();
        let pcm = std::mem::take(&mut self.buffer);
        transcribe(
            &pcm,
            config
                .as_ref()
                .and_then(|config| config.language.as_deref()),
        )
        .await
    }
    fn name(&self) -> &str {
        "custom-whisper"
    }
}

/// Live typing timings, in milliseconds of 16 kHz audio.
const LIVE_PASS_INTERVAL: Duration = Duration::from_millis(450);
const LIVE_POLL: Duration = Duration::from_millis(40);
const LIVE_MIN_WINDOW_MS: usize = 800;
const LIVE_MIN_SPEECH_MS: usize = 250;
/// Silence that closes an utterance; its words are then typed without waiting.
const LIVE_PAUSE_MS: usize = 700;
const LIVE_MAX_UTTERANCE_MS: usize = 20_000;
/// Speech below this many milliseconds is too short to trust a lone stock phrase.
const LIVE_HALLUCINATION_GUARD_MS: usize = 900;
const LIVE_PROMPT_CHARS: usize = 120;
/// The local service accepts at most 400 characters per hint field.
const LIVE_HOTWORD_CHARS: usize = 400;
const LIVE_MAX_ERRORS: u32 = 3;
const LIVE_REMOTE_TIMEOUT: Duration = Duration::from_secs(10);
const FRAME_SAMPLES: usize = 320; // 20 ms
const SPEECH_RMS: f32 = 0.012;

fn pcm_ms(bytes: usize) -> usize {
    bytes / 32
}

/// Dictionary terms as a Whisper hotword list, whole terms only, within the service limit.
fn live_hotwords(words: &[String]) -> String {
    let mut hotwords = String::new();
    for word in words
        .iter()
        .map(|word| word.trim())
        .filter(|word| !word.is_empty())
    {
        let separator = if hotwords.is_empty() { "" } else { ", " };
        if hotwords.chars().count() + separator.chars().count() + word.chars().count()
            > LIVE_HOTWORD_CHARS
        {
            break;
        }
        hotwords.push_str(separator);
        hotwords.push_str(word);
    }
    hotwords
}

/// User correction rules (pattern -> replacement), applied before text is typed.
pub(crate) fn apply_corrections(text: &str, rules: &[(String, String)]) -> String {
    rules
        .iter()
        .filter(|(pattern, _)| !pattern.is_empty())
        .fold(text.to_string(), |text, (pattern, replacement)| {
            text.replace(pattern.as_str(), replacement)
        })
}

/// Where live passes run: this PC's model, or the owner's recognition PC over the tailnet.
#[derive(Clone, Default)]
pub enum LiveBackend {
    #[default]
    Local,
    Remote {
        endpoint: String,
        token: String,
        client: reqwest::Client,
    },
    OpenAi {
        token: String,
        client: reqwest::Client,
    },
}

/// The remote live endpoint sits next to the remote transcription endpoint.
pub fn live_endpoint_for(transcription_endpoint: &str) -> String {
    let base = transcription_endpoint.trim_end_matches('/');
    let base = base.strip_suffix("/audio/transcriptions").unwrap_or(base);
    format!("{base}/audio/live")
}

async fn remote_live(
    endpoint: &str,
    token: &str,
    client: &reqwest::Client,
    pcm: &[u8],
    prompt: &str,
    hotwords: &str,
) -> Result<Option<String>, AppError> {
    let wav = WhisperCompatProvider::build_wav(pcm, 16000);
    let file = reqwest::multipart::Part::bytes(wav)
        .file_name("audio.wav")
        .mime_str("audio/wav")
        .map_err(error)?;
    let mut form = reqwest::multipart::Form::new().part("file", file);
    if !prompt.is_empty() {
        form = form.text("prompt", prompt.to_string());
    }
    if !hotwords.is_empty() {
        form = form.text("hotwords", hotwords.to_string());
    }
    let response = client
        .post(endpoint)
        .bearer_auth(token)
        .timeout(LIVE_REMOTE_TIMEOUT)
        .multipart(form)
        .send()
        .await
        .map_err(error)?;
    if !response.status().is_success() {
        return Err(error(format!("remote live HTTP {}", response.status())));
    }
    let payload: serde_json::Value = response.json().await.map_err(error)?;
    let text = payload["text"]
        .as_str()
        .ok_or_else(|| error("missing remote live transcription"))?
        .trim()
        .to_owned();
    Ok((!text.is_empty()).then_some(text))
}

async fn openai_utterance(
    token: &str,
    client: &reqwest::Client,
    pcm: &[u8],
    language: Option<&str>,
) -> Result<Option<String>, AppError> {
    let provider_config =
        super::config::build_known_whisper_config(super::config::OPENAI_TRANSCRIBE_PROVIDER)
            .expect("OpenAI transcription preset must exist");
    let mut provider = WhisperCompatProvider::with_client(provider_config, client.clone());
    provider
        .connect(&SttConfig {
            api_key: token.to_string(),
            language: language.map(str::to_string),
            ..SttConfig::default()
        })
        .await?;
    provider.send_audio(pcm).await?;
    provider.disconnect().await
}

/// Audio of the utterance being recognised plus a simple energy-based speech detector.
#[derive(Default)]
struct LiveAudio {
    pcm: Vec<u8>,
    frame: Vec<i16>,
    speech_ms: usize,
    trailing_silence_ms: usize,
    /// Silence since the last speech frame of the whole session (not reset per utterance).
    idle_ms: usize,
    stopping: bool,
}

fn is_speech_frame(samples: impl Iterator<Item = i16>) -> bool {
    let energy: f32 = samples
        .map(|sample| (f32::from(sample) / 32768.0).powi(2))
        .sum();
    (energy / FRAME_SAMPLES as f32).sqrt() >= SPEECH_RMS
}

impl LiveAudio {
    fn push(&mut self, chunk: &[u8]) {
        self.pcm.extend_from_slice(chunk);
        for sample in chunk.chunks_exact(2) {
            self.frame.push(i16::from_le_bytes([sample[0], sample[1]]));
            if self.frame.len() == FRAME_SAMPLES {
                if is_speech_frame(self.frame.iter().copied()) {
                    self.speech_ms += 20;
                    self.trailing_silence_ms = 0;
                    self.idle_ms = 0;
                } else {
                    self.trailing_silence_ms += 20;
                    self.idle_ms += 20;
                }
                self.frame.clear();
            }
        }
        // Leading silence carries no words; keep only a short lead-in before speech.
        if self.speech_ms == 0 && self.pcm.len() > 16_000 {
            let excess = self.pcm.len() - 9_600;
            self.pcm.drain(..excess);
        }
    }

    /// Remove the first `bytes` (already recognised) and restart speech detection.
    fn consume(&mut self, bytes: usize) {
        self.pcm.drain(..bytes.min(self.pcm.len()));
        self.speech_ms = 0;
        self.trailing_silence_ms = 0;
        self.frame.clear();
        for samples in self.pcm.chunks_exact(FRAME_SAMPLES * 2) {
            let frames = samples
                .chunks_exact(2)
                .map(|sample| i16::from_le_bytes([sample[0], sample[1]]));
            if is_speech_frame(frames) {
                self.speech_ms += 20;
                self.trailing_silence_ms = 0;
            } else {
                self.trailing_silence_ms += 20;
            }
        }
        let remaining = self.pcm.len() % (FRAME_SAMPLES * 2);
        if remaining > 0 {
            self.frame.extend(
                self.pcm[self.pcm.len() - remaining..]
                    .chunks_exact(2)
                    .map(|sample| i16::from_le_bytes([sample[0], sample[1]])),
            );
        }
    }
}

enum LiveStep {
    Wait,
    Pass(Vec<u8>, usize),
    Finish(Vec<u8>, usize),
    Stop,
}

fn next_live_step(
    audio: &LiveAudio,
    since_pass: Duration,
    recognised_bytes: usize,
    allow_pass: bool,
) -> LiveStep {
    let utterance_ms = pcm_ms(audio.pcm.len());
    let has_speech = audio.speech_ms >= LIVE_MIN_SPEECH_MS;
    if audio.stopping {
        return if has_speech {
            LiveStep::Finish(audio.pcm.clone(), audio.speech_ms)
        } else {
            LiveStep::Stop
        };
    }
    if has_speech
        && (audio.trailing_silence_ms >= LIVE_PAUSE_MS || utterance_ms >= LIVE_MAX_UTTERANCE_MS)
    {
        return LiveStep::Finish(audio.pcm.clone(), audio.speech_ms);
    }
    if allow_pass
        && has_speech
        && utterance_ms >= LIVE_MIN_WINDOW_MS
        && since_pass >= LIVE_PASS_INTERVAL
        && audio.pcm.len() > recognised_bytes
    {
        return LiveStep::Pass(audio.pcm.clone(), audio.speech_ms);
    }
    LiveStep::Wait
}

struct LiveWorker {
    audio: std::sync::Arc<std::sync::Mutex<LiveAudio>>,
    events: tokio::sync::mpsc::UnboundedSender<TranscriptEvent>,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    language: Option<String>,
    backend: LiveBackend,
    /// Silence that ends the session; 0 keeps it open.
    idle_stop_ms: usize,
    hotwords: String,
    corrections: Vec<(String, String)>,
    agreement: super::live_agreement::LiveAgreement,
    typed: String,
    /// Length of `typed` when the current utterance began. Only earlier text is used as
    /// the prompt: Whisper skips audio it believes the prompt already contains.
    utterance_start: usize,
    errors: u32,
}

impl LiveWorker {
    fn prompt(&self) -> String {
        let before = &self.typed[..self.utterance_start];
        let skip = before.chars().count().saturating_sub(LIVE_PROMPT_CHARS);
        before.chars().skip(skip).collect()
    }

    fn commit(&mut self, words: Vec<String>) {
        if words.is_empty() {
            return;
        }
        let separator = if self.typed.is_empty() { "" } else { " " };
        let text = format!(
            "{separator}{}",
            apply_corrections(&words.join(" "), &self.corrections)
        );
        self.typed.push_str(&text);
        let _ = self.events.send(TranscriptEvent::Committed { text });
    }

    fn preview(&self) {
        let pending = self.agreement.pending().join(" ");
        let text = [self.typed.as_str(), pending.as_str()]
            .iter()
            .filter(|part| !part.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" ");
        let _ = self.events.send(TranscriptEvent::Partial { text });
    }

    /// Recognise `pcm`; a failure is retried on the next pass until it repeats.
    async fn recognise(
        &mut self,
        pcm: &[u8],
        speech_ms: usize,
    ) -> Result<Option<String>, AppError> {
        let prompt = self.prompt();
        let result = match &self.backend {
            LiveBackend::Local => {
                transcribe_live(pcm, self.language.as_deref(), &prompt, &self.hotwords).await
            }
            LiveBackend::Remote {
                endpoint,
                token,
                client,
            } => remote_live(endpoint, token, client, pcm, &prompt, &self.hotwords).await,
            LiveBackend::OpenAi { token, client } => {
                openai_utterance(token, client, pcm, self.language.as_deref()).await
            }
        };
        match result {
            Ok(text) => {
                self.errors = 0;
                Ok(text.filter(|text| {
                    speech_ms >= LIVE_HALLUCINATION_GUARD_MS
                        || !super::live_agreement::is_hallucination(text)
                }))
            }
            Err(error) => {
                self.errors += 1;
                tracing::warn!(
                    attempt = self.errors,
                    "Live recognition pass failed: {error}"
                );
                if matches!(self.backend, LiveBackend::OpenAi { .. })
                    || self.errors >= LIVE_MAX_ERRORS
                {
                    return Err(error);
                }
                Ok(None)
            }
        }
    }

    async fn run(mut self) -> Result<String, AppError> {
        let mut last_pass = Instant::now() - LIVE_PASS_INTERVAL;
        let mut recognised_bytes = 0usize;
        let mut idle_reported = false;
        loop {
            if self.cancelled.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let (step, idle) = {
                let audio = self.audio.lock().unwrap_or_else(|e| e.into_inner());
                (
                    next_live_step(
                        &audio,
                        last_pass.elapsed(),
                        recognised_bytes,
                        !matches!(self.backend, LiveBackend::OpenAi { .. }),
                    ),
                    !audio.stopping && self.idle_stop_ms > 0 && audio.idle_ms >= self.idle_stop_ms,
                )
            };
            if idle && !idle_reported {
                idle_reported = true;
                let _ = self.events.send(TranscriptEvent::SpeechEnded);
            }
            match step {
                LiveStep::Wait => tokio::time::sleep(LIVE_POLL).await,
                LiveStep::Stop => break,
                LiveStep::Pass(pcm, speech_ms) => {
                    last_pass = Instant::now();
                    recognised_bytes = pcm.len();
                    let result = self.recognise(&pcm, speech_ms).await;
                    if self.cancelled.load(std::sync::atomic::Ordering::SeqCst) {
                        break;
                    }
                    match result {
                        Ok(Some(text)) => {
                            let words = self.agreement.update(&text);
                            self.commit(words);
                            self.preview();
                        }
                        Ok(None) => {}
                        Err(error) => {
                            let _ = self.events.send(TranscriptEvent::Error {
                                message: error.to_string(),
                            });
                            return Err(error);
                        }
                    }
                }
                LiveStep::Finish(pcm, speech_ms) => {
                    let result = self.recognise(&pcm, speech_ms).await;
                    if self.cancelled.load(std::sync::atomic::Ordering::SeqCst) {
                        break;
                    }
                    let text = match result {
                        Ok(None) if self.errors > 0 => {
                            tokio::time::sleep(LIVE_PASS_INTERVAL).await;
                            continue;
                        }
                        Ok(text) => text.unwrap_or_default(),
                        Err(error) => {
                            let _ = self.events.send(TranscriptEvent::Error {
                                message: error.to_string(),
                            });
                            return Err(error);
                        }
                    };
                    let words = self.agreement.finish(&text);
                    self.commit(words);
                    self.preview();
                    self.audio
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .consume(pcm.len());
                    recognised_bytes = 0;
                    self.utterance_start = self.typed.len();
                }
            }
        }
        Ok(self.typed)
    }
}

/// Live typing provider: words are emitted as `Committed` while the user speaks.
/// It reuses the warm local model with short greedy passes over the current utterance.
#[derive(Default)]
pub struct UltraLocalLiveProvider {
    audio: std::sync::Arc<std::sync::Mutex<LiveAudio>>,
    events: Option<tokio::sync::mpsc::UnboundedReceiver<TranscriptEvent>>,
    worker: Option<tokio::task::JoinHandle<Result<String, AppError>>>,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    hotwords: String,
    corrections: Vec<(String, String)>,
    backend: LiveBackend,
    idle_stop_ms: usize,
}

impl UltraLocalLiveProvider {
    /// `dictionary` terms guide recognition; `corrections` fix text before it is typed.
    pub fn new(
        dictionary: &[String],
        corrections: Vec<(String, String)>,
        backend: LiveBackend,
        idle_stop_ms: usize,
    ) -> Self {
        Self {
            hotwords: live_hotwords(dictionary),
            corrections,
            backend,
            idle_stop_ms,
            audio: Default::default(),
            events: None,
            worker: None,
            cancelled: Default::default(),
        }
    }
}

impl Drop for UltraLocalLiveProvider {
    fn drop(&mut self) {
        // An in-flight pass completes on its own; aborting it would kill the warm model.
        self.cancelled
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[async_trait]
impl SttProvider for UltraLocalLiveProvider {
    async fn connect(&mut self, config: &SttConfig) -> Result<(), AppError> {
        if config.sample_rate != 16000 {
            return Err(error("16 kHz PCM is required"));
        }
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        self.events = Some(receiver);
        let worker = LiveWorker {
            audio: self.audio.clone(),
            events: sender,
            cancelled: self.cancelled.clone(),
            language: config.language.clone(),
            backend: self.backend.clone(),
            idle_stop_ms: self.idle_stop_ms,
            hotwords: self.hotwords.clone(),
            corrections: self.corrections.clone(),
            agreement: Default::default(),
            typed: String::new(),
            utterance_start: 0,
            errors: 0,
        };
        self.worker = Some(tokio::spawn(worker.run()));
        Ok(())
    }
    async fn send_audio(&mut self, chunk: &[u8]) -> Result<(), AppError> {
        let mut audio = self.audio.lock().unwrap_or_else(|e| e.into_inner());
        if audio.pcm.len().saturating_add(chunk.len()) > MAX_PCM {
            return Err(error("PCM limit exceeded"));
        }
        audio.push(chunk);
        Ok(())
    }
    async fn recv_transcript(&mut self) -> Result<Option<TranscriptEvent>, AppError> {
        match self.events.as_mut() {
            Some(events) => match events.recv().await {
                Some(event) => Ok(Some(event)),
                None => std::future::pending().await,
            },
            None => std::future::pending().await,
        }
    }
    async fn disconnect(&mut self) -> Result<Option<String>, AppError> {
        self.audio
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stopping = true;
        let Some(worker) = self.worker.take() else {
            return Ok(None);
        };
        let typed = worker.await.map_err(error)??;
        Ok((!typed.is_empty()).then_some(typed))
    }
    fn name(&self) -> &str {
        "custom-whisper-live"
    }
}

pub async fn shutdown() {
    for slot in [service(), slot_for(true)] {
        if let Some(mut owned) = slot.lock().await.take() {
            let _ = owned.owner.kill(Duration::from_secs(5)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn read_live_request(connection: &mut tokio::net::TcpStream) -> Vec<u8> {
        let mut request = Vec::new();
        loop {
            let mut chunk = [0_u8; 4096];
            let count = connection.read(&mut chunk).await.unwrap();
            assert!(count > 0);
            request.extend_from_slice(&chunk[..count]);
            if let Some(head_end) = request.windows(4).position(|part| part == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&request[..head_end]);
                let length = head
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap();
                if request.len() >= head_end + 4 + length {
                    return request[head_end + 4..].to_vec();
                }
            }
        }
    }

    async fn write_live_reply(connection: &mut tokio::net::TcpStream, text: &str) {
        let body = serde_json::json!({ "text": text }).to_string();
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        connection.write_all(reply.as_bytes()).await.unwrap();
    }

    #[tokio::test]
    async fn buffered_capture_starts_while_another_request_owns_the_recognizer() {
        let _busy_recognizer = service().lock().await;
        let mut provider = UltraLocalProvider::new();
        tokio::time::timeout(
            Duration::from_millis(100),
            provider.connect(&SttConfig::default()),
        )
        .await
        .expect("Recording startup must not wait for a different inference")
        .unwrap();
        provider.send_audio(&[1, 0, 2, 0]).await.unwrap();
        assert_eq!(provider.buffer, [1, 0, 2, 0]);
    }

    #[tokio::test]
    async fn live_capture_starts_while_another_request_owns_the_recognizer() {
        let _busy_recognizer = service().lock().await;
        let mut provider = UltraLocalLiveProvider::new(&[], Vec::new(), LiveBackend::Local, 30_000);
        tokio::time::timeout(
            Duration::from_millis(100),
            provider.connect(&SttConfig::default()),
        )
        .await
        .expect("Live recording startup must not wait for a different inference")
        .unwrap();
        provider
            .cancelled
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(provider.worker.take().unwrap().await.unwrap().unwrap(), "");
    }
    #[tokio::test]
    async fn repeated_local_requests_reuse_one_tcp_connection() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut connection, _) = listener.accept().await.unwrap();
            for _request in 0..2 {
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(connection.read_u8().await.unwrap());
                    assert!(head.len() < 8192);
                }
                connection
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK")
                    .await
                    .unwrap();
            }
        });
        let requests = async {
            for _request in 0..2 {
                let response = client().unwrap().get(&endpoint).send().await.unwrap();
                assert_eq!(response.bytes().await.unwrap().as_ref(), b"OK");
            }
            server.await.unwrap();
        };
        tokio::time::timeout(Duration::from_secs(3), requests)
            .await
            .unwrap();
    }

    #[test]
    fn local_endpoint_is_exact() {
        assert_eq!(checked_port(Some(BASE), false).unwrap(), 17845);
        assert!(checked_port(Some(BASE), true).is_err());
        assert_eq!(MODEL, "Systran/faster-whisper-large-v3");
    }

    #[test]
    fn batch_accepts_only_child_loopback_port() {
        assert_eq!(
            checked_port(Some("http://127.0.0.1:55555/v1"), true).unwrap(),
            55555
        );
        for addr in [
            "http://localhost:55555/v1",
            "http://127.0.0.1:0/v1",
            "http://127.0.0.1:17846/v1",
            "http://127.0.0.1:55555@evil/v1",
            "https://127.0.0.1:55555/v1",
            "http://127.0.0.1:65536/v1",
        ] {
            assert!(checked_port(Some(addr), true).is_err());
        }
    }

    #[tokio::test]
    async fn cpu_batch_cannot_block_cuda_live() {
        let _cpu = slot_for(true).lock().await;
        let _gpu = tokio::time::timeout(Duration::from_secs(1), slot_for(false).lock())
            .await
            .unwrap();
        assert!(std::ptr::eq(slot_for(false), service()));
    }

    fn pcm(ms: usize, amplitude: i16) -> Vec<u8> {
        (0..ms * 16)
            .flat_map(|i| {
                let sample = if i % 2 == 0 { amplitude } else { -amplitude };
                sample.to_le_bytes()
            })
            .collect()
    }

    fn step_name(step: LiveStep) -> &'static str {
        match step {
            LiveStep::Wait => "wait",
            LiveStep::Pass(..) => "pass",
            LiveStep::Finish(..) => "finish",
            LiveStep::Stop => "stop",
        }
    }

    #[test]
    fn remote_live_endpoint_sits_next_to_transcriptions() {
        assert_eq!(
            live_endpoint_for("https://pc.example.ts.net:10443/v1/audio/transcriptions"),
            "https://pc.example.ts.net:10443/v1/audio/live"
        );
        assert_eq!(
            live_endpoint_for("https://pc.example.ts.net:10443/v1/"),
            "https://pc.example.ts.net:10443/v1/audio/live"
        );
    }

    #[test]
    fn idle_time_spans_utterances_and_resets_on_speech() {
        let mut audio = LiveAudio::default();
        audio.push(&pcm(500, 8_000));
        audio.push(&pcm(1_000, 0));
        audio.consume(audio.pcm.len());
        audio.push(&pcm(1_000, 0));
        assert_eq!(audio.idle_ms, 2_000);
        audio.push(&pcm(100, 8_000));
        assert_eq!(audio.idle_ms, 0);
    }

    #[test]
    fn dictionary_hotwords_keep_whole_terms_within_the_service_limit() {
        let words = vec![" 슬관절 ".to_string(), String::new(), "비급여".to_string()];
        assert_eq!(live_hotwords(&words), "슬관절, 비급여");
        let many: Vec<String> = (0..200).map(|i| format!("용어{i:03}")).collect();
        let hotwords = live_hotwords(&many);
        assert!(hotwords.chars().count() <= LIVE_HOTWORD_CHARS);
        assert!(hotwords
            .split(", ")
            .all(|term| term.starts_with("용어") && term.len() == "용어000".len()));
    }

    #[test]
    fn correction_rules_rewrite_text_in_order_and_skip_empty_patterns() {
        let rules = vec![
            ("다리미".to_string(), "다리 및".to_string()),
            (String::new(), "x".to_string()),
            ("오픈 타입".to_string(), "OpenType".to_string()),
        ];
        assert_eq!(
            apply_corrections("다리미 수직 간격 오픈 타입", &rules),
            "다리 및 수직 간격 OpenType"
        );
    }

    #[test]
    fn leading_silence_is_trimmed_and_never_recognised() {
        let mut audio = LiveAudio::default();
        audio.push(&pcm(3_000, 0));
        assert_eq!(pcm_ms(audio.pcm.len()), 300);
        assert_eq!(audio.speech_ms, 0);
        assert_eq!(
            step_name(next_live_step(&audio, LIVE_PASS_INTERVAL, 0, true)),
            "wait"
        );
    }

    #[test]
    fn speech_triggers_paced_passes_then_a_pause_finishes_the_utterance() {
        let mut audio = LiveAudio::default();
        audio.push(&pcm(1_000, 8_000));
        assert_eq!(audio.speech_ms, 1_000);
        assert_eq!(
            step_name(next_live_step(&audio, LIVE_PASS_INTERVAL, 0, true)),
            "pass"
        );
        // Too soon after the previous pass, or nothing new since it.
        assert_eq!(
            step_name(next_live_step(&audio, Duration::from_millis(100), 0, true)),
            "wait"
        );
        assert_eq!(
            step_name(next_live_step(
                &audio,
                LIVE_PASS_INTERVAL,
                audio.pcm.len(),
                true
            )),
            "wait"
        );
        audio.push(&pcm(LIVE_PAUSE_MS, 0));
        assert_eq!(
            step_name(next_live_step(&audio, Duration::ZERO, 0, true)),
            "finish"
        );
        audio.consume(audio.pcm.len());
        assert_eq!(
            step_name(next_live_step(&audio, LIVE_PASS_INTERVAL, 0, true)),
            "wait"
        );
    }

    #[test]
    fn stopping_finishes_speech_or_stops_on_silence() {
        let mut audio = LiveAudio::default();
        audio.push(&pcm(500, 8_000));
        audio.stopping = true;
        assert_eq!(
            step_name(next_live_step(&audio, Duration::ZERO, 0, true)),
            "finish"
        );
        let mut silent = LiveAudio::default();
        silent.push(&pcm(500, 0));
        silent.stopping = true;
        assert_eq!(
            step_name(next_live_step(&silent, Duration::ZERO, 0, true)),
            "stop"
        );
    }

    #[test]
    fn openai_waits_for_one_committed_utterance_and_keeps_the_next_tail() {
        let mut audio = LiveAudio::default();
        audio.push(&pcm(1_000, 8_000));
        assert_eq!(
            step_name(next_live_step(&audio, LIVE_PASS_INTERVAL, 0, false)),
            "wait"
        );
        audio.push(&pcm(500, 8_000));
        assert_eq!(
            step_name(next_live_step(&audio, LIVE_PASS_INTERVAL, 0, false)),
            "wait"
        );
        audio.push(&pcm(LIVE_PAUSE_MS, 0));
        let first_len = audio.pcm.len();
        assert_eq!(
            step_name(next_live_step(&audio, Duration::ZERO, 0, false)),
            "finish"
        );
        audio.push(&pcm(900, 8_000));
        audio.consume(first_len);
        assert_eq!(audio.pcm, pcm(900, 8_000));
        assert!(audio.speech_ms >= LIVE_MIN_SPEECH_MS);
        audio.stopping = true;
        assert_eq!(
            step_name(next_live_step(&audio, Duration::ZERO, 0, false)),
            "finish"
        );
    }

    fn remote_worker(
        audio: std::sync::Arc<std::sync::Mutex<LiveAudio>>,
        events: tokio::sync::mpsc::UnboundedSender<TranscriptEvent>,
        cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
        endpoint: String,
    ) -> LiveWorker {
        LiveWorker {
            audio,
            events,
            cancelled,
            language: Some("ko".into()),
            backend: LiveBackend::Remote {
                endpoint,
                token: "fixture-only".into(),
                client: reqwest::Client::builder().no_proxy().build().unwrap(),
            },
            idle_stop_ms: 0,
            hotwords: String::new(),
            corrections: Vec::new(),
            agreement: Default::default(),
            typed: String::new(),
            utterance_start: 0,
            errors: 0,
        }
    }

    #[tokio::test]
    async fn final_response_precedes_buffered_tail_even_when_eof_arrives_during_upload() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/audio/live", listener.local_addr().unwrap());
        let (first_seen, received_first) = tokio::sync::oneshot::channel();
        let (release_first, released_first) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (mut first, _) = listener.accept().await.unwrap();
            let first_body = read_live_request(&mut first).await;
            let first_wav = first_body
                .windows(4)
                .position(|part| part == b"RIFF")
                .unwrap();
            assert_eq!(
                &first_body[first_wav + 44..first_wav + 44 + 32_000],
                pcm(1_000, 8_000)
            );
            first_seen.send(()).unwrap();
            released_first.await.unwrap();
            write_live_reply(&mut first, "첫째").await;
            let (mut second, _) = listener.accept().await.unwrap();
            let second_body = read_live_request(&mut second).await;
            let second_wav = second_body
                .windows(4)
                .position(|part| part == b"RIFF")
                .unwrap();
            assert_eq!(
                &second_body[second_wav + 44..second_wav + 44 + 28_800],
                pcm(900, 8_000)
            );
            write_live_reply(&mut second, "둘째").await;
        });
        let mut buffered = LiveAudio::default();
        buffered.push(&pcm(1_000, 8_000));
        buffered.push(&pcm(LIVE_PAUSE_MS, 0));
        let audio = std::sync::Arc::new(std::sync::Mutex::new(buffered));
        let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let worker = remote_worker(audio.clone(), events, Default::default(), endpoint);
        let running = tokio::spawn(worker.run());
        tokio::time::timeout(Duration::from_secs(3), received_first)
            .await
            .unwrap()
            .unwrap();
        {
            let mut buffered = audio.lock().unwrap();
            buffered.push(&pcm(900, 8_000));
            buffered.stopping = true;
        }
        release_first.send(()).unwrap();
        let typed = tokio::time::timeout(Duration::from_secs(3), running)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        server.await.unwrap();
        assert_eq!(typed, "첫째 둘째");
        assert!(audio.lock().unwrap().pcm.is_empty());
        let mut committed = Vec::new();
        while let Ok(event) = receiver.try_recv() {
            if let TranscriptEvent::Committed { text } = event {
                committed.push(text);
            }
        }
        assert_eq!(committed, vec!["첫째".to_string(), " 둘째".to_string()]);
    }

    #[tokio::test]
    async fn cancellation_during_final_request_prevents_committed_text() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/audio/live", listener.local_addr().unwrap());
        let (request_seen, received_request) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (mut connection, _) = listener.accept().await.unwrap();
            read_live_request(&mut connection).await;
            request_seen.send(()).unwrap();
            released.await.unwrap();
            write_live_reply(&mut connection, "should not type").await;
        });
        let mut buffered = LiveAudio::default();
        buffered.push(&pcm(1_000, 8_000));
        buffered.stopping = true;
        let audio = std::sync::Arc::new(std::sync::Mutex::new(buffered));
        let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let worker = remote_worker(audio.clone(), events, cancelled.clone(), endpoint);
        let running = tokio::spawn(worker.run());
        tokio::time::timeout(Duration::from_secs(3), received_request)
            .await
            .unwrap()
            .unwrap();
        cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
        release.send(()).unwrap();
        assert!(tokio::time::timeout(Duration::from_secs(3), running)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .is_empty());
        server.await.unwrap();
        assert_eq!(audio.lock().unwrap().pcm, pcm(1_000, 8_000));
        assert!(receiver.try_recv().is_err());
    }

    #[tokio::test]
    async fn disconnect_propagates_final_error_even_when_prefix_was_already_typed() {
        let mut provider = UltraLocalLiveProvider::default();
        provider.audio.lock().unwrap().push(&pcm(500, 8_000));
        let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
        let worker = LiveWorker {
            audio: provider.audio.clone(),
            events,
            cancelled: provider.cancelled.clone(),
            language: Some("ko".into()),
            backend: LiveBackend::OpenAi {
                token: String::new(),
                client: reqwest::Client::new(),
            },
            idle_stop_ms: 0,
            hotwords: String::new(),
            corrections: Vec::new(),
            agreement: Default::default(),
            typed: "이미 입력된 앞 문장".into(),
            utterance_start: 0,
            errors: 0,
        };
        provider.events = Some(receiver);
        provider.worker = Some(tokio::spawn(worker.run()));
        let result = tokio::time::timeout(Duration::from_secs(3), provider.disconnect())
            .await
            .unwrap();
        assert!(result.is_err());
        assert_eq!(provider.audio.lock().unwrap().pcm, pcm(500, 8_000));
    }

    #[tokio::test]
    async fn openai_final_failure_keeps_audio_and_reports_error() {
        let mut buffered = LiveAudio::default();
        buffered.push(&pcm(500, 8_000));
        buffered.stopping = true;
        let audio = std::sync::Arc::new(std::sync::Mutex::new(buffered));
        let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let worker = LiveWorker {
            audio: audio.clone(),
            events,
            cancelled: Default::default(),
            language: Some("ko".into()),
            backend: LiveBackend::OpenAi {
                token: String::new(),
                client: reqwest::Client::builder().no_proxy().build().unwrap(),
            },
            idle_stop_ms: 0,
            hotwords: String::new(),
            corrections: Vec::new(),
            agreement: Default::default(),
            typed: String::new(),
            utterance_start: 0,
            errors: 0,
        };
        let typed = tokio::time::timeout(Duration::from_secs(3), worker.run())
            .await
            .unwrap();
        assert!(typed.is_err());
        assert_eq!(audio.lock().unwrap().pcm, pcm(500, 8_000));
        assert!(matches!(
            receiver.recv().await,
            Some(TranscriptEvent::Error { .. })
        ));
        assert!(receiver.try_recv().is_err());
    }

    async fn check_final_live_pass_failures(failures: usize) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/audio/live", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut uploads = Vec::new();
            for attempt in 0..(failures + 1).min(LIVE_MAX_ERRORS as usize) {
                let (mut connection, _) = listener.accept().await.unwrap();
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(connection.read_u8().await.unwrap());
                    assert!(head.len() < 8192);
                }
                let head = String::from_utf8(head).unwrap();
                let length: usize = head
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse().unwrap())
                    })
                    .unwrap();
                let mut body = vec![0; length];
                connection.read_exact(&mut body).await.unwrap();
                uploads.push(body);
                let (status, payload) = if attempt < failures {
                    ("503 Service Unavailable", "{}")
                } else {
                    ("200 OK", r#"{"text":"최종 문장을 보존합니다."}"#)
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                connection.write_all(reply.as_bytes()).await.unwrap();
            }
            for body in uploads {
                let offset = body.windows(4).position(|bytes| bytes == b"RIFF").unwrap() + 44;
                assert_eq!(&body[offset..offset + 32_000], pcm(1_000, 8_000));
            }
        });
        let mut audio = LiveAudio::default();
        audio.push(&pcm(1_000, 8_000));
        audio.stopping = true;
        let audio = std::sync::Arc::new(std::sync::Mutex::new(audio));
        let (events, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let worker = LiveWorker {
            audio: audio.clone(),
            events,
            cancelled: Default::default(),
            language: Some("ko".to_string()),
            backend: LiveBackend::Remote {
                endpoint,
                token: "fixture-only".to_string(),
                client: reqwest::Client::new(),
            },
            idle_stop_ms: 0,
            hotwords: String::new(),
            corrections: Vec::new(),
            agreement: Default::default(),
            typed: String::new(),
            utterance_start: 0,
            errors: 0,
        };
        let typed = tokio::time::timeout(Duration::from_secs(3), worker.run())
            .await
            .unwrap();
        server.await.unwrap();
        if failures < LIVE_MAX_ERRORS as usize {
            let typed = typed.unwrap();
            assert_eq!(typed, "최종 문장을 보존합니다.");
            assert!(audio.lock().unwrap().pcm.is_empty());
            assert!(matches!(
                receiver.recv().await,
                Some(TranscriptEvent::Committed { text }) if text == typed
            ));
        } else {
            assert!(typed.is_err());
            assert_eq!(audio.lock().unwrap().pcm, pcm(1_000, 8_000));
            assert!(matches!(
                receiver.recv().await,
                Some(TranscriptEvent::Error { .. })
            ));
        }
    }

    #[tokio::test]
    async fn final_live_pass_retries_a_transient_failure_without_losing_audio() {
        for failures in 1..=2 {
            check_final_live_pass_failures(failures).await;
        }
    }

    #[tokio::test]
    async fn final_live_pass_reports_repeated_failure_without_consuming_audio() {
        check_final_live_pass_failures(LIVE_MAX_ERRORS as usize).await;
    }
}
