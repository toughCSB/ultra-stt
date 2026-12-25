//! Gemini Live dictation: one recording is sent as a chain of short verbatim turns.
//!
//! Google ends a turn by itself after a few minutes, closes a connection after ten and drops
//! senders that run far ahead of real time. So a turn is closed at a pause every half minute,
//! its text is kept, and only audio without confirmed text is sent again after a failure.
//! Revisions are never typed, and a recording never yields a silently shortened text.
use super::{SttConfig, SttProvider, TranscriptEvent};
use crate::{
    api_usage::{ApiUsageAttempt, ObservedUsage},
    error::AppError,
};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, Notify},
    task::JoinHandle,
    time::{sleep_until, timeout, Instant},
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

pub const MODEL: &str = "gemini-transcribe-live-1";
const ENDPOINT:&str="wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
/// 16 kHz mono 16-bit PCM.
const SECOND: usize = 32_000;
/// 100 ms, the chunk size Google recommends.
const FRAME: usize = SECOND / 10;
/// 20 ms, the unit for loudness.
const TICK: usize = SECOND / 50;
/// As much as the recovery archive can hold, so every saved recording can be sent again.
const CAP: usize = 24 * 1024 * 1024;
/// Louder than this always counts as speech for the idle stop.
const LOUD: f32 = 0.012;

fn failure(detail: &str) -> AppError {
    AppError::Config(format!("Gemini Live: {detail}"))
}

#[cfg(windows)]
fn key() -> Result<String, AppError> {
    // Use the provisioned Windows target read-only. No copy in the app vault or settings.
    let raw = keyring::Entry::new_with_target("CSBJarvis.Google.Gemini", "Ultra_STT", "Gemini")
        .and_then(|entry| entry.get_secret())
        .map_err(|_| failure("이 PC에서 공유 Google 키를 읽을 수 없습니다."))?;
    decode_key(raw)
}
#[cfg(target_os = "macos")]
fn key() -> Result<String, AppError> {
    let raw = crate::macos_openai_key::google_key_bytes()
        .map_err(|_| failure("Mac의 Google 키 파일과 접근 권한을 확인하세요."))?
        .ok_or_else(|| failure("이 Mac에 Google 키가 설정되어 있지 않습니다."))?;
    decode_key(raw)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn key() -> Result<String, AppError> {
    Err(failure(
        "이 기기에는 공유 Google 키가 설정되어 있지 않습니다.",
    ))
}

#[cfg(any(windows, target_os = "macos", test))]
fn decode_key(raw: Vec<u8>) -> Result<String, AppError> {
    let invalid = || failure("저장된 키 형식을 확인하세요.");
    let s = if raw.contains(&0)
        && raw.len().is_multiple_of(2)
        && raw.chunks_exact(2).all(|b| b[1] == 0)
    {
        String::from_utf16(
            &raw.chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect::<Vec<_>>(),
        )
        .map_err(|_| invalid())?
    } else {
        String::from_utf8(raw).map_err(|_| invalid())?
    };
    let k = s.trim_matches('\0').trim();
    if !(24..=500).contains(&k.len()) || !k.bytes().all(|c| c.is_ascii_graphic()) {
        return Err(invalid());
    }
    Ok(k.to_owned())
}

pub(crate) fn available() -> bool {
    key().is_ok()
}

/// SMART mode is not used: it executes dictated phrases such as "delete that" or "start over"
/// as editing commands and removes the text, and Google offers no way to turn that off.
fn setup(language: Option<&str>) -> Value {
    let languages = match language {
        Some("ko") => vec!["ko-KR"],
        Some("en") => vec!["en-US"],
        Some("ja") => vec!["ja-JP"],
        _ => vec![],
    };
    json!({"setup":{"model":format!("models/{MODEL}"),"generationConfig":{"responseModalities":["TEXT"]},
            "realtimeInputConfig":{"automaticActivityDetection":{"disabled":true}},
            "inputAudioTranscription":{"languageCodes":languages,"mode":"VERBATIM"}}})
}
type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
async fn send(ws: &mut Socket, message: Message) -> Result<(), AppError> {
    timeout(Duration::from_secs(8), ws.send(message))
        .await
        .map_err(|_| failure("전송 시간 초과"))?
        .map_err(|_| failure("전송 실패"))
}
async fn send_input(ws: &mut Socket, input: Value) -> Result<(), AppError> {
    let message = json!({ "realtimeInput": input }).to_string();
    send(ws, Message::Text(message)).await
}
fn parse(msg: Message) -> Result<Option<Value>, AppError> {
    match msg {
        Message::Text(_) | Message::Binary(_) => {
            let v: Value =
                serde_json::from_slice(&msg.into_data()).map_err(|_| failure("응답 형식 오류"))?;
            if v.get("error").is_some() {
                return Err(failure("세션이 중단되었습니다."));
            }
            Ok(Some(v))
        }
        Message::Close(frame) => {
            let code = frame.as_ref().map_or(0, |frame| u16::from(frame.code));
            let reason = frame.map(|frame| frame.reason.chars().take(120).collect::<String>());
            tracing::warn!(code, ?reason, "Gemini Live closed the connection");
            Err(failure(&format!("완료 전 연결이 끊겼습니다. ({code})")))
        }
        _ => Ok(None),
    }
}
async fn open(endpoint: &str, key: &str, init: &Value) -> Result<Socket, AppError> {
    let mut req = endpoint
        .into_client_request()
        .map_err(|_| failure("주소 오류"))?;
    let mut header = http::HeaderValue::from_str(key).map_err(|_| failure("인증 형식 오류"))?;
    header.set_sensitive(true);
    req.headers_mut().insert("x-goog-api-key", header);
    timeout(Duration::from_secs(10), async {
        let (mut ws, _) = connect_async(req)
            .await
            .map_err(|_| failure("Google 연결 실패. 네트워크와 공유 키를 확인하세요."))?;
        send(&mut ws, Message::Text(init.to_string())).await?;
        while let Some(Ok(msg)) = ws.next().await {
            if parse(msg)?.is_some_and(|v| v.get("setupComplete").is_some()) {
                return Ok(ws);
            }
        }
        Err(failure("모델 연결 실패"))
    })
    .await
    .map_err(|_| failure("연결 시간 초과"))?
}

pub async fn probe() -> Result<(), AppError> {
    let mut ws = open(ENDPOINT, &key()?, &setup(Some("ko"))).await?;
    let _ = timeout(Duration::from_millis(500), ws.close(None)).await;
    Ok(())
}

/// Loudness of every 20 ms.
fn ticks(pcm: &[u8]) -> impl Iterator<Item = f32> + '_ {
    pcm.chunks(TICK).map(|tick| {
        let sum: f32 = tick
            .chunks_exact(2)
            .map(|b| (i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.).powi(2))
            .sum();
        (sum / (tick.len() / 2).max(1) as f32).sqrt()
    })
}
/// The loudness of speech in `pcm`, whatever the microphone gain: its 90th percentile.
fn voice_level(pcm: &[u8]) -> f32 {
    let mut levels: Vec<f32> = ticks(pcm).collect();
    levels.sort_by(f32::total_cmp);
    levels.get(levels.len() * 9 / 10).copied().unwrap_or(0.)
}
/// The speaker pauses at the end of `turn`. A long turn accepts a noisier pause, and in the
/// end any point, because Google would cut it off otherwise.
fn turn_is_over(turn: &[u8], target: usize) -> bool {
    if turn.len() < target {
        return false;
    }
    if turn.len() >= target * 5 / 2 {
        return true;
    }
    let ratio = if turn.len() < target * 5 / 3 {
        0.2
    } else {
        0.45
    };
    let limit = voice_level(&turn[turn.len().saturating_sub(10 * SECOND)..]) * ratio;
    ticks(&turn[turn.len().saturating_sub(SECOND / 2)..]).all(|level| level <= limit)
}
/// Letters and digits only, to compare how much two versions of a text say.
fn substance(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

/// What Google has reported for the current turn.
#[derive(Default)]
struct TurnText {
    confirmed: String,
    /// Latest hypothesis not confirmed yet. Used only if its confirmation never comes.
    interim: String,
    most: usize,
}
impl TurnText {
    /// True when more speech has been recognized than before.
    fn receive(&mut self, msg: &Value) -> Result<bool, AppError> {
        let sc = &msg["serverContent"];
        if sc["interrupted"] == true {
            return Err(failure("음성 처리 중단"));
        }
        if let Some(text) = sc["interimInputTranscription"]["text"].as_str() {
            self.interim = text.to_owned();
        }
        if let Some(text) = sc["inputTranscription"]["text"].as_str() {
            let (confirmed, interim) = (substance(text), substance(&self.interim));
            // A confirmation that lost a large part of what was already recognized.
            if interim > confirmed + 12 && confirmed * 10 < interim * 7 {
                self.confirmed.push_str(&self.interim);
            } else {
                self.confirmed.push_str(text);
            }
            self.interim.clear();
        }
        let now = substance(&self.confirmed) + substance(&self.interim);
        let grew = now > self.most;
        self.most = self.most.max(now);
        Ok(grew)
    }
    fn heard(&self) -> bool {
        self.most > 0
    }
    fn into_text(self) -> String {
        self.confirmed + &self.interim
    }
}
fn completed(msg: &Value) -> bool {
    let sc = &msg["serverContent"];
    sc["generationComplete"] == true || sc["turnComplete"] == true
}

/// Asks for the end of the recording after a while without speech.
struct IdleStop {
    limit: usize,
    quiet: usize,
    signal: Arc<Notify>,
}
impl IdleStop {
    fn sent(&mut self, frame: &[u8]) {
        for level in ticks(frame) {
            self.quiet = if level > LOUD { 0 } else { self.quiet + TICK };
        }
        if self.limit > 0 && self.quiet >= self.limit {
            self.limit = 0;
            self.signal.notify_one();
        }
    }
}

/// Limits measured against the service on 2026-12-25: a turn was ended by Google after 222 s,
/// a connection announced its end after 540 s, and 4x real time was still accepted.
#[derive(Clone, Copy)]
struct Limits {
    /// Bytes after which a turn ends at the next pause.
    turn: usize,
    /// Shorter turns are left unanswered unless they are the first of their connection.
    short: usize,
    connection: Duration,
    /// Speed for audio that is behind, as a multiple of real time.
    catch_up: usize,
    /// Wait for the text of a finished turn.
    confirm: Duration,
    /// Wait when nothing was recognized: Google does not answer a silent turn.
    silent: Duration,
    /// First pause between connection attempts; doubles up to 5 s.
    retry: Duration,
    /// Failures in a row after the recording ended before giving up.
    attempts: u32,
}
const LIMITS: Limits = Limits {
    turn: 30 * SECOND,
    short: 3 * SECOND / 2,
    connection: Duration::from_secs(300),
    catch_up: 3,
    confirm: Duration::from_secs(6),
    silent: Duration::from_secs(3),
    retry: Duration::from_millis(500),
    attempts: 4,
};

enum Packet {
    Audio(Vec<u8>),
    Finish,
}

/// One recording: keeps the audio until its text is confirmed and reconnects as needed.
struct Recording {
    endpoint: String,
    key: fn() -> Result<String, AppError>,
    init: Value,
    limits: Limits,
    rx: mpsc::Receiver<Packet>,
    /// Audio without confirmed text, from the start of the current turn.
    pcm: Vec<u8>,
    ended: bool,
    text: String,
    confirmed: usize,
    /// Speech level of the last turn with text.
    voice: f32,
    /// Start of the turn that was sent again because its answer was doubtful. Once is enough.
    repeated: Option<usize>,
    /// Google announced the end of this connection.
    leaving: bool,
    idle: IdleStop,
}
impl Recording {
    fn take(&mut self, packet: Option<Packet>) -> Result<(), AppError> {
        match packet {
            Some(Packet::Audio(chunk)) => self.pcm.extend_from_slice(&chunk),
            Some(Packet::Finish) => self.ended = true,
            None => return Err(failure("취소됨")),
        }
        Ok(())
    }
    fn take_waiting(&mut self) -> Result<(), AppError> {
        while !self.ended {
            match self.rx.try_recv() {
                Ok(packet) => self.take(Some(packet))?,
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => self.take(None)?,
            }
        }
        Ok(())
    }
    fn finished(&self) -> bool {
        self.ended && self.pcm.is_empty()
    }

    async fn run(mut self) -> Result<String, AppError> {
        let mut failures = 0u32;
        let mut late = 0u32;
        loop {
            self.take_waiting()?;
            if self.finished() {
                return Ok(self.text);
            }
            // A missing key cannot recover, so it ends the recording's transcription.
            let key = (self.key)()?;
            let confirmed = self.confirmed;
            let Err(error) = self.connection(&key).await else {
                failures = 0;
                continue;
            };
            if self.confirmed > confirmed {
                (failures, late) = (0, 0);
            }
            failures += 1;
            self.take_waiting()?;
            if self.ended {
                late += 1;
                if late >= self.limits.attempts {
                    return Err(error);
                }
            }
            tracing::warn!(
                failures,
                waiting_seconds = self.pcm.len() / SECOND,
                "Gemini Live connection failed and will be retried: {error}"
            );
            self.wait_to_retry(failures).await?;
        }
    }

    /// The first retry is immediate. The end of the recording cuts a longer wait short.
    async fn wait_to_retry(&mut self, failures: u32) -> Result<(), AppError> {
        if failures < 2 {
            return Ok(());
        }
        let ended = self.ended;
        let wait = self.limits.retry * 2u32.pow((failures - 2).min(4));
        let until = Instant::now() + wait.min(Duration::from_secs(5));
        while ended || !self.ended {
            tokio::select! {
                _ = sleep_until(until) => break,
                packet = self.rx.recv(), if !self.ended => self.take(packet)?,
            }
        }
        Ok(())
    }

    /// Sends turns over one connection until the recording is complete or a new one is due.
    async fn connection(&mut self, key: &str) -> Result<(), AppError> {
        let mut ws = open(&self.endpoint, key, &self.init).await?;
        let opened = Instant::now();
        let from = self.confirmed;
        let mut attempt = ApiUsageAttempt::new("stt", MODEL, "default", true);
        self.leaving = false;
        loop {
            let reusable = self.turn(&mut ws, self.confirmed == from).await?;
            self.take_waiting()?;
            if self.finished()
                || !reusable
                || self.leaving
                || opened.elapsed() >= self.limits.connection
            {
                let duration_seconds = (self.confirmed - from) as f64 / SECOND as f64;
                attempt.finish(
                    "default",
                    Some(ObservedUsage {
                        duration_seconds,
                        duration_reported: true,
                        ..Default::default()
                    }),
                    false,
                    true,
                );
                return Ok(());
            }
        }
    }

    /// When the byte at `sent` may leave, counted from the start of its turn.
    fn pace(&self, sent: usize) -> Duration {
        let ahead = sent.saturating_sub(2 * SECOND) as u64;
        Duration::from_micros(ahead * 1_000_000 / (SECOND * self.limits.catch_up) as u64)
    }

    /// `pcm` holds nothing but pauses and at most a key click, compared with earlier speech.
    fn is_silence(&self, sent: usize) -> bool {
        let loud = ticks(&self.pcm[..sent])
            .filter(|level| *level > self.voice * 0.15)
            .count();
        loud * TICK <= SECOND / 25
    }

    fn confirm(&mut self, sent: usize, text: TurnText) {
        let text = text.into_text();
        let text = text.trim();
        if !text.is_empty() {
            if !self.text.is_empty() && !self.text.ends_with(['。', '？', '！', '、']) {
                self.text.push(' ');
            }
            self.text.push_str(text);
            self.voice = voice_level(&self.pcm[..sent]);
        }
        self.pcm.drain(..sent);
        self.confirmed += sent;
    }

    /// One turn. Its audio leaves `pcm` only together with its text. Returns whether the
    /// connection can carry another turn.
    async fn turn(&mut self, ws: &mut Socket, first: bool) -> Result<bool, AppError> {
        send_input(ws, json!({"activityStart":{}})).await?;
        let started = Instant::now();
        let mut sent = 0;
        let mut text = TurnText::default();
        // Set once the turn is closed; the wait for its text ends then.
        let mut deadline: Option<Instant> = None;
        let mut answered = false;
        let mut alive = false;
        let mut last_message: Option<Instant> = None;
        loop {
            if deadline.is_none() {
                let last = self.ended && sent == self.pcm.len();
                let target = if self.leaving {
                    self.limits.turn / 3
                } else {
                    self.limits.turn
                };
                // Without recognized speech there is nothing to secure yet.
                let target = if text.heard() { target } else { target * 5 / 2 };
                if last || turn_is_over(&self.pcm[..sent], target) {
                    if last && !text.heard() && self.is_silence(sent) {
                        self.confirm(sent, text);
                        return Ok(false);
                    }
                    if last && !first && sent < self.limits.short {
                        return Ok(false);
                    }
                    send(ws, Message::Ping(Vec::new())).await?;
                    send_input(ws, json!({"activityEnd":{}})).await?;
                    let wait = if text.heard() {
                        self.limits.confirm
                    } else {
                        self.limits.silent
                    };
                    deadline = Some(Instant::now() + wait);
                }
            }
            let waiting = self.pcm.len() - sent;
            let ready = deadline.is_none() && (waiting >= FRAME || (self.ended && waiting > 0));
            let due = started + self.pace(sent);
            tokio::select! {
                message = ws.next() => {
                    let message = message
                        .and_then(Result::ok)
                        .ok_or_else(|| failure("연결이 종료되었습니다."))?;
                    alive |= message.is_pong();
                    let Some(data) = parse(message)? else { continue };
                    self.leaving |= data.get("goAway").is_some();
                    let grew = text.receive(&data)?;
                    // Updates only flow steadily once speech has been recognized.
                    last_message = text.heard().then(Instant::now);
                    if grew {
                        self.idle.quiet = 0;
                        if deadline.is_some() && !answered {
                            deadline = Some(Instant::now() + self.limits.confirm);
                        }
                    }
                    // Google closed the turn early and ignores what follows. Pings are answered at
                    // once, so a completion ahead of the pong was sent before our activityEnd.
                    let early = if deadline.is_none() {
                        text.heard()
                    } else {
                        !alive && self.repeated != Some(self.confirmed)
                    };
                    answered |= deadline.is_some() && completed(&data);
                    if completed(&data) && early {
                        self.repeated = Some(self.confirmed);
                        self.limits.turn = (self.limits.turn / 2).max(5 * SECOND);
                        return Err(failure("서버가 발화를 먼저 마쳤습니다."));
                    }
                    if answered {
                        if text.interim.is_empty() {
                            self.confirm(sent, text);
                            return Ok(true);
                        }
                        // The order of text and completion is not guaranteed.
                        deadline = Some(Instant::now() + self.limits.silent / 2);
                    }
                }
                _ = sleep_until(due), if ready => {
                    if last_message.is_some_and(|at| at.elapsed() > Duration::from_secs(10)) {
                        return Err(failure("서버 응답이 멈췄습니다."));
                    }
                    let end = (sent + FRAME).min(self.pcm.len());
                    let frame = &self.pcm[sent..end];
                    if waiting < 2 * SECOND {
                        self.idle.sent(frame);
                    } else {
                        self.idle.quiet = 0;
                    }
                    let audio = json!({"audio":{"mimeType":"audio/pcm;rate=16000","data":STANDARD.encode(frame)}});
                    send_input(ws, audio).await?;
                    sent = end;
                }
                packet = self.rx.recv(), if !self.ended => self.take(packet)?,
                _ = sleep_until(deadline.unwrap_or(started)), if deadline.is_some() => {
                    if !answered && !alive {
                        return Err(failure("확정 시간 초과"));
                    }
                    // Sounds without text and text without confirmation get one more try. Then
                    // the first count as noise and the second is taken as last reported.
                    let doubtful = if text.heard() {
                        !answered
                    } else {
                        !self.is_silence(sent)
                    };
                    if doubtful && self.repeated != Some(self.confirmed) {
                        self.repeated = Some(self.confirmed);
                        return Err(failure("발화에 대한 응답이 없습니다."));
                    }
                    self.confirm(sent, text);
                    return Ok(false);
                }
            }
        }
    }
}

/// Drops hesitation sounds that stand apart ("음, ", "어... "). Everything else stays.
fn tidy(text: &str) -> String {
    let kept = text
        .split(' ')
        .filter(|word| {
            let sound = word.trim_end_matches([',', '.', '…']);
            sound.len() == word.len() || !matches!(sound, "음" | "어" | "흠" | "으음" | "어어")
        })
        .collect::<Vec<_>>()
        .join(" ");
    if substance(&kept) == 0 {
        return text.to_owned();
    }
    kept
}

pub struct Gemini {
    /// Typed as recognized, without an AI editor afterwards.
    direct: bool,
    idle_limit: usize,
    count: usize,
    pcm: Vec<u8>,
    silence: Arc<Notify>,
    sender: Option<mpsc::Sender<Packet>>,
    worker: Option<JoinHandle<Result<String, AppError>>>,
}
impl Gemini {
    pub fn new(direct: bool, idle_secs: u32) -> Self {
        Self {
            direct,
            idle_limit: if direct {
                idle_secs as usize * SECOND
            } else {
                0
            },
            count: 0,
            pcm: Vec::new(),
            silence: Arc::default(),
            sender: None,
            worker: None,
        }
    }
    fn start(
        &mut self,
        endpoint: &str,
        key: fn() -> Result<String, AppError>,
        language: Option<&str>,
        limits: Limits,
    ) {
        let (tx, rx) = mpsc::channel(CAP / FRAME + 2);
        self.sender = Some(tx);
        let recording = Recording {
            endpoint: endpoint.to_owned(),
            key,
            init: setup(language),
            limits,
            rx,
            pcm: Vec::new(),
            ended: false,
            text: String::new(),
            confirmed: 0,
            voice: 0.,
            repeated: None,
            leaving: false,
            idle: IdleStop {
                limit: self.idle_limit,
                quiet: 0,
                signal: self.silence.clone(),
            },
        };
        // The microphone and the local recovery journal must not wait for TLS or DNS.
        self.worker = Some(tokio::spawn(recording.run()));
    }
    fn enqueue(&mut self) {
        let frame = std::mem::take(&mut self.pcm);
        // Continue journalling to disk even after the worker gave up. Never publish a prefix.
        if let Some(tx) = &self.sender {
            if tx.try_send(Packet::Audio(frame)).is_err() {
                self.sender = None
            }
        }
    }
}
impl Drop for Gemini {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.abort()
        }
    }
}
#[async_trait]
impl SttProvider for Gemini {
    async fn connect(&mut self, config: &SttConfig) -> Result<(), AppError> {
        if config.sample_rate != 16000 || self.worker.is_some() {
            return Err(failure("녹음 설정 오류"));
        }
        self.start(ENDPOINT, key, config.language.as_deref(), LIMITS);
        Ok(())
    }
    async fn send_audio(&mut self, mut chunk: &[u8]) -> Result<(), AppError> {
        self.count = self.count.saturating_add(chunk.len());
        if self.count > CAP || !chunk.len().is_multiple_of(2) {
            return Err(failure("녹음 길이 또는 PCM 형식 오류"));
        }
        while !chunk.is_empty() {
            let take = (FRAME - self.pcm.len()).min(chunk.len());
            self.pcm.extend_from_slice(&chunk[..take]);
            chunk = &chunk[take..];
            if self.pcm.len() == FRAME {
                self.enqueue()
            }
        }
        Ok(())
    }
    async fn recv_transcript(&mut self) -> Result<Option<TranscriptEvent>, AppError> {
        self.silence.notified().await;
        Ok(Some(TranscriptEvent::SpeechEnded))
    }
    async fn disconnect(&mut self) -> Result<Option<String>, AppError> {
        if !self.pcm.is_empty() {
            self.enqueue()
        }
        if let Some(tx) = self.sender.take() {
            let _ = tx.try_send(Packet::Finish);
        }
        let worker = self.worker.as_mut().ok_or_else(|| failure("세션 없음"))?;
        // Usually a fraction of a second. After an outage the unconfirmed audio is sent again.
        let budget = Duration::from_secs(45 + (self.count / SECOND / 2) as u64);
        let text = timeout(budget, worker)
            .await
            .map_err(|_| failure("확정 시간 초과"))?
            .map_err(|_| failure("세션이 중단되었습니다."))??;
        self.worker = None;
        let text = if self.direct { tidy(&text) } else { text };
        Ok((!text.trim().is_empty()).then(|| text.trim().to_owned()))
    }
    fn name(&self) -> &str {
        MODEL
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio_tungstenite::accept_async;

    fn interim(text: &str) -> Value {
        json!({"serverContent":{"interimInputTranscription":{"text":text}}})
    }
    fn confirmed(text: &str) -> Value {
        json!({"serverContent":{"inputTranscription":{"text":text}}})
    }

    // ─── A Google stand-in that "hears" the number stamped on every 100 ms frame ───

    /// What the stand-in does wrong. Turn and connection numbers start at 0.
    #[derive(Clone, Copy, PartialEq)]
    enum Fault {
        None,
        /// Drops the connection after this many frames, on the first connections only.
        Drop {
            frames: usize,
            connections: usize,
        },
        /// Ends every turn by itself once it has this many frames, like the real service.
        TurnCap(usize),
        /// Announces its end after this many frames and closes ten frames later.
        GoAway(usize),
        /// Reports completion without ever confirming the text.
        Unconfirmed,
        /// Confirms the text only after reporting completion.
        LateText,
        /// Leaves turns of up to six frames unanswered unless they open the connection.
        IgnoreShort,
        /// Recognizes speech but never completes a turn.
        Incomplete,
        /// Reports nothing at all on the first connections.
        Mute {
            connections: usize,
        },
        /// Refuses every connection.
        Refuse,
    }

    #[derive(Default)]
    struct Seen {
        connections: AtomicUsize,
        turns: AtomicUsize,
    }

    async fn google(fault: Fault) -> (String, Arc<Seen>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("ws://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Seen::default());
        let counts = seen.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let number = counts.connections.fetch_add(1, Ordering::SeqCst);
                if fault == Fault::Refuse {
                    continue;
                }
                let counts = counts.clone();
                tokio::spawn(async move {
                    let _ = serve(accept_async(stream).await.unwrap(), fault, number, counts).await;
                });
            }
        });
        (address, seen)
    }

    async fn serve(
        mut ws: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
        fault: Fault,
        connection: usize,
        seen: Arc<Seen>,
    ) -> Option<()> {
        let done = json!({"serverContent":{"generationComplete":true}});
        let (mut open, mut total) = (false, 0);
        let mut words: Vec<String> = Vec::new();
        let (mut frames, mut turn) = (0, 0);
        while let Some(Ok(message)) = ws.next().await {
            let Message::Text(message) = message else {
                continue;
            };
            let message: Value = serde_json::from_str(&message).unwrap();
            let mut replies = Vec::new();
            if message.get("setup").is_some() {
                replies.push(json!({"setupComplete":{}}));
            }
            let input = &message["realtimeInput"];
            if input.get("activityStart").is_some() {
                assert!(!open, "a turn was opened twice");
                (open, frames, turn) = (true, 0, turn + 1);
                words.clear();
                seen.turns.fetch_add(1, Ordering::SeqCst);
            }
            if let Some(audio) = input["audio"]["data"].as_str() {
                (frames, total) = (frames + 1, total + 1);
                let pcm = STANDARD.decode(audio).unwrap();
                let stamp = i16::from_le_bytes([pcm[0], pcm[1]]);
                if open && stamp > 0 {
                    words.push(stamp.to_string());
                    replies.push(interim(&words.join(" ")));
                }
                match fault {
                    Fault::Drop {
                        frames,
                        connections,
                    } if connection < connections && total == frames => {
                        return None;
                    }
                    Fault::TurnCap(cap) if open && frames == cap => {
                        open = false;
                        replies.push(confirmed(&words.join(" ")));
                        replies.push(done.clone());
                    }
                    Fault::GoAway(at) if total == at => {
                        replies.push(json!({"goAway":{"timeLeft":"1s"}}));
                    }
                    Fault::GoAway(at) if total == at + 10 => return None,
                    _ => {}
                }
            }
            if input.get("activityEnd").is_some() && open {
                open = false;
                // The real service stays silent after a turn without speech.
                if !words.is_empty() {
                    let text = confirmed(&words.join(" "));
                    match fault {
                        Fault::Unconfirmed => replies.push(done.clone()),
                        Fault::Incomplete => {}
                        Fault::IgnoreShort if turn > 1 && frames <= 6 => {}
                        Fault::LateText => replies.extend([done.clone(), text]),
                        _ => replies.extend([text, done.clone()]),
                    }
                }
            }
            if matches!(fault, Fault::Mute { connections } if connection < connections) {
                replies.retain(|reply| reply.get("setupComplete").is_some());
            }
            for reply in replies {
                ws.send(Message::Text(reply.to_string())).await.ok()?;
            }
        }
        None
    }

    /// `frames` of 100 ms: speech stamped 1, 2, 3… with a silent half second after every
    /// 2.5 s, at the given loudness. Returns the audio and the text a perfect service reports.
    fn speech(frames: usize, loudness: i16) -> (Vec<u8>, String) {
        let (mut pcm, mut words) = (Vec::new(), Vec::new());
        for frame in 0..frames {
            let talking = frame % 30 < 25;
            let mut samples = vec![if talking { loudness } else { 0 }; FRAME / 2];
            samples[0] = 0;
            if talking {
                samples[0] = words.len() as i16 + 1;
                words.push(samples[0].to_string());
            }
            pcm.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
        }
        (pcm, words.join(" "))
    }

    const OVERDUE: Duration = Duration::from_secs(20);
    fn fast() -> Limits {
        Limits {
            turn: 6 * SECOND,
            catch_up: 2000,
            confirm: Duration::from_secs(2),
            silent: Duration::from_millis(300),
            retry: Duration::from_millis(10),
            ..LIMITS
        }
    }
    fn dictation(endpoint: &str, idle_secs: u32, limits: Limits) -> Gemini {
        let mut provider = Gemini::new(true, idle_secs);
        provider.start(endpoint, || Ok("test-key".into()), Some("ko"), limits);
        provider
    }
    async fn dictate(
        fault: Fault,
        frames: usize,
    ) -> (Result<Option<String>, AppError>, String, Arc<Seen>) {
        let (endpoint, seen) = google(fault).await;
        let (pcm, expected) = speech(frames, 3000);
        let mut limits = fast();
        match fault {
            // Slow enough for replies to overtake the audio, as they do at real speed.
            Fault::TurnCap(_) => (limits.turn, limits.catch_up) = (20 * SECOND, 20),
            // Waiting for an answer that never comes would be obvious.
            Fault::IgnoreShort => (limits.confirm, limits.silent) = (OVERDUE, OVERDUE),
            _ => {}
        }
        let mut provider = dictation(&endpoint, 0, limits);
        for chunk in pcm.chunks(640) {
            provider.send_audio(chunk).await.unwrap();
        }
        (provider.disconnect().await, expected, seen)
    }
    async fn assert_nothing_lost(fault: Fault, frames: usize) -> Arc<Seen> {
        let (text, expected, seen) = dictate(fault, frames).await;
        assert_eq!(text.unwrap().unwrap(), expected);
        seen
    }

    #[tokio::test]
    async fn a_ten_minute_dictation_is_split_at_pauses_without_losing_or_repeating_audio() {
        let seen = assert_nothing_lost(Fault::None, 6000).await;
        assert_eq!(seen.connections.load(Ordering::SeqCst), 1);
        // 6 s each, or up to 15 s when the text of a turn has not come back yet.
        assert!((40..=100).contains(&seen.turns.load(Ordering::SeqCst)));
    }
    #[tokio::test]
    async fn a_dropped_connection_sends_only_unconfirmed_audio_again() {
        for frames in [1, 7, 59, 60, 61, 150] {
            let fault = Fault::Drop {
                frames,
                connections: 2,
            };
            let seen = assert_nothing_lost(fault, 400).await;
            // Two dropped ones, the one that worked and maybe one for a short last turn.
            let connections = seen.connections.load(Ordering::SeqCst);
            assert!(
                (3..=4).contains(&connections),
                "drop at {frames}: {connections}"
            );
        }
    }
    #[tokio::test]
    async fn a_turn_ended_by_google_is_sent_again_in_shorter_turns() {
        let seen = assert_nothing_lost(Fault::TurnCap(150), 400).await;
        assert!(seen.connections.load(Ordering::SeqCst) > 1);
    }
    #[tokio::test]
    async fn an_announced_disconnect_moves_to_a_new_connection() {
        let seen = assert_nothing_lost(Fault::GoAway(90), 400).await;
        assert!(seen.connections.load(Ordering::SeqCst) > 1);
    }
    #[tokio::test]
    async fn text_that_arrives_late_or_never_is_not_lost() {
        assert_nothing_lost(Fault::LateText, 200).await;
        assert_nothing_lost(Fault::Unconfirmed, 200).await;
    }
    #[tokio::test]
    async fn speech_without_any_answer_is_sent_again_instead_of_dropped() {
        assert_nothing_lost(Fault::Mute { connections: 1 }, 20).await;
        assert_nothing_lost(Fault::Mute { connections: 1 }, 400).await;
    }
    #[tokio::test]
    async fn a_last_word_after_a_pause_is_not_lost_or_waited_for() {
        for frames in 61..=66 {
            let started = Instant::now();
            assert_nothing_lost(Fault::IgnoreShort, frames).await;
            let took = started.elapsed();
            assert!(took < OVERDUE / 2, "{frames}: {took:?}");
        }
        assert_nothing_lost(Fault::Incomplete, 20).await;
    }
    #[tokio::test]
    async fn a_permanent_outage_reports_an_error_instead_of_a_shortened_text() {
        let started = Instant::now();
        assert!(dictate(Fault::Refuse, 100).await.0.is_err());
        // The first turns get through, the rest never does.
        let fault = Fault::Drop {
            frames: 150,
            connections: usize::MAX,
        };
        let (text, expected, _) = dictate(fault, 150 + 1).await;
        assert!(text.is_err() || text.unwrap().unwrap() == expected);
        assert!(started.elapsed() < Duration::from_secs(10));
    }
    #[tokio::test]
    async fn an_outage_during_the_recording_is_bridged() {
        let (endpoint, _) = google(Fault::Refuse).await;
        let (pcm, expected) = speech(200, 3000);
        // Nothing listens on this address until the recording is half over.
        let address = endpoint.trim_start_matches("ws://").to_owned();
        let spare = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let later = spare.local_addr().unwrap();
        assert_ne!(later.to_string(), address);
        drop(spare);
        let mut provider = dictation(&format!("ws://{later}"), 0, fast());
        for chunk in pcm[..pcm.len() / 2].chunks(640) {
            provider.send_audio(chunk).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let listener = tokio::net::TcpListener::bind(later).await.unwrap();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let ws = accept_async(stream).await.unwrap();
                tokio::spawn(serve(ws, Fault::None, 0, Arc::default()));
            }
        });
        for chunk in pcm[pcm.len() / 2..].chunks(640) {
            provider.send_audio(chunk).await.unwrap();
        }
        assert_eq!(provider.disconnect().await.unwrap().unwrap(), expected);
    }
    #[tokio::test]
    async fn silence_after_the_last_sentence_does_not_delay_or_fail_the_result() {
        let (endpoint, _) = google(Fault::None).await;
        let (mut pcm, expected) = speech(70, 3000);
        // Longer than a turn, so the end of the recording is a turn of pure silence.
        pcm.extend(vec![0; 20 * SECOND]);
        let mut provider = dictation(&endpoint, 0, fast());
        provider.send_audio(&pcm).await.unwrap();
        assert_eq!(provider.disconnect().await.unwrap().unwrap(), expected);

        // One short word right after a turn is not mistaken for silence.
        let (pcm, expected) = speech(61, 3000);
        let mut provider = dictation(&endpoint, 0, fast());
        provider.send_audio(&pcm).await.unwrap();
        assert_eq!(provider.disconnect().await.unwrap().unwrap(), expected);

        let mut nothing = dictation(&endpoint, 0, fast());
        nothing.send_audio(&vec![0; 3 * SECOND]).await.unwrap();
        assert!(nothing.disconnect().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_quiet_microphone_never_ends_a_recording_while_speech_is_recognized() {
        let (endpoint, _) = google(Fault::None).await;
        // About a third of the loudness that counts as speech by itself.
        let (pcm, expected) = speech(300, 130);
        assert!(voice_level(&pcm) < LOUD / 2.);
        let limits = Limits {
            catch_up: 20,
            ..fast()
        };
        let mut provider = dictation(&endpoint, 2, limits);
        let mut stopped = false;
        for chunk in pcm.chunks(FRAME) {
            provider.send_audio(chunk).await.unwrap();
            let pause = Duration::from_millis(5);
            stopped |= timeout(pause, provider.recv_transcript()).await.is_ok();
        }
        assert!(!stopped, "the recording was cut off while speaking");
        // Real silence still ends it.
        for _ in 0..30 {
            provider.send_audio(&[0; FRAME]).await.unwrap();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let event = timeout(Duration::from_secs(2), provider.recv_transcript()).await;
        assert!(matches!(event, Ok(Ok(Some(TranscriptEvent::SpeechEnded)))));
        assert_eq!(provider.disconnect().await.unwrap().unwrap(), expected);
    }

    #[test]
    fn turns_end_in_pauses_at_any_microphone_level() {
        for loudness in [100, 3000, 20000] {
            let (pcm, _) = speech(60, loudness);
            assert!(!turn_is_over(&pcm[..5 * SECOND], 6 * SECOND));
            assert!(
                !turn_is_over(&pcm[..5 * SECOND], 4 * SECOND),
                "mid-sentence"
            );
            assert!(turn_is_over(&pcm, 5 * SECOND), "in the pause");
        }
        // Without any pause the turn still ends long before Google's own limit.
        let steady: Vec<u8> = std::iter::repeat_n(3000i16.to_le_bytes(), 75 * 16000)
            .flatten()
            .collect();
        assert!(!turn_is_over(&steady[..74 * SECOND], LIMITS.turn));
        assert!(turn_is_over(&steady, LIMITS.turn));
    }
    #[test]
    fn audio_that_is_behind_stays_below_the_rate_google_rejects() {
        let (_tx, rx) = mpsc::channel(1);
        let recording = Recording {
            endpoint: String::new(),
            key: || Ok(String::new()),
            init: Value::Null,
            limits: LIMITS,
            rx,
            pcm: Vec::new(),
            ended: false,
            text: String::new(),
            confirmed: 0,
            voice: 0.,
            repeated: None,
            leaving: false,
            idle: IdleStop {
                limit: 0,
                quiet: 0,
                signal: Arc::default(),
            },
        };
        assert_eq!(recording.pace(SECOND), Duration::ZERO);
        assert_eq!(recording.pace(32 * SECOND), Duration::from_secs(10));
    }
    #[test]
    fn a_confirmation_that_lost_most_of_the_speech_is_replaced() {
        let spoken = "고객 안내문은 스무 줄로 쓰고 오래된 글은 전부 삭제해 주세요";
        let mut text = TurnText::default();
        assert!(text.receive(&interim(spoken)).unwrap());
        assert!(!text.receive(&confirmed("고객 안내문")).unwrap());
        assert_eq!(text.into_text(), spoken);

        let mut text = TurnText::default();
        text.receive(&interim("음, 내일 세 시")).unwrap();
        text.receive(&confirmed("내일 3시")).unwrap();
        assert_eq!(text.into_text(), "내일 3시");
        assert!(TurnText::default()
            .receive(&json!({"serverContent":{"interrupted":true}}))
            .is_err());
    }
    #[test]
    fn only_separate_hesitation_sounds_are_removed() {
        assert_eq!(
            tidy("음, 어... 내일 회의는 어, 세 시예요."),
            "내일 회의는 세 시예요."
        );
        for kept in [
            "어 다르고 아 다르다.",
            "어? 그건 삭제해 주세요.",
            "음악, 어제 얘기예요.",
            "음.",
        ] {
            assert_eq!(tidy(kept), kept);
        }
    }
    #[test]
    fn handles_both_windows_encodings() {
        let example = "synthetic-example-123456789";
        assert_eq!(decode_key(example.as_bytes().to_vec()).unwrap(), example);
        assert_eq!(
            decode_key(example.encode_utf16().flat_map(u16::to_le_bytes).collect()).unwrap(),
            example
        );
        assert!(decode_key(Vec::new()).is_err());
    }
    #[tokio::test]
    async fn dropping_owner_cancels_live_worker() {
        let (mut tx, rx) = tokio::sync::oneshot::channel::<()>();
        let mut p = Gemini::new(true, 0);
        p.worker = Some(tokio::spawn(async move {
            let _ = tx.closed().await;
            Ok(String::new())
        }));
        drop(p);
        assert!(rx.await.is_err());
    }
    #[test]
    fn shared_profile_separates_audio_and_editing() {
        let mut saved = crate::storage::AppConfig::default();
        saved.engine_mode = "gemini".into();
        saved.desktop_polish_model = "gpt-6-luna".into();
        saved.stt_api_key = "legacy".into();
        let active = saved.effective_engine_config();
        assert_eq!(active.stt_provider, MODEL);
        assert!(active.stt_api_key.is_empty());
        assert_eq!(active.llm_provider, "openai");
        assert_eq!(active.llm_model, "gpt-6-luna");
        // SMART would execute dictated phrases as editing commands.
        assert_eq!(
            setup(Some("ko"))["setup"]["inputAudioTranscription"]["mode"],
            "VERBATIM"
        );
    }

    /// Passes messages on to Google, but nothing gets through during `outages` (seconds).
    #[cfg(windows)]
    async fn unreliable_relay(outages: Vec<(f32, f32)>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("ws://{}", listener.local_addr().unwrap());
        let started = Instant::now();
        let down = move || {
            let now = started.elapsed().as_secs_f32();
            outages.iter().any(|(from, to)| (*from..*to).contains(&now))
        };
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                if down() {
                    continue;
                }
                let down = down.clone();
                tokio::spawn(async move {
                    let mut near = accept_async(stream).await.unwrap();
                    let mut request = ENDPOINT.into_client_request().unwrap();
                    let key = http::HeaderValue::from_str(&key().unwrap()).unwrap();
                    request.headers_mut().insert("x-goog-api-key", key);
                    let (mut far, _) = connect_async(request).await.unwrap();
                    while !down() {
                        let passed = tokio::select! {
                            message = near.next() => match message {
                                Some(Ok(message)) => far.send(message).await.is_ok(),
                                _ => false,
                            },
                            message = far.next() => match message {
                                Some(Ok(message)) => near.send(message).await.is_ok(),
                                _ => false,
                            },
                            _ = tokio::time::sleep(Duration::from_millis(50)) => true,
                        };
                        if !passed {
                            break;
                        }
                    }
                });
            }
        });
        address
    }

    /// Real API check, paced like a microphone. Synthetic speech only.
    /// ULTRA_QA_GEMINI_PCM: 16 kHz mono PCM; ULTRA_QA_GEMINI_SECS: "85,240"; results go to
    /// ULTRA_QA_GEMINI_OUT. "all" sends the whole file at once, like the recovery archive does.
    /// ULTRA_QA_GEMINI_OUTAGES (optional): "10-10.2,30-38" breaks the connection in between.
    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "Network QA, authorized synthetic speech only"]
    async fn live_dictation_qa() {
        let _ = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::WARN)
            .with_ansi(false)
            .try_init();
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
        let pcm = std::fs::read(var("ULTRA_QA_GEMINI_PCM")).unwrap();
        let out = std::path::PathBuf::from(var("ULTRA_QA_GEMINI_OUT"));
        let outages: Vec<(f32, f32)> = std::env::var("ULTRA_QA_GEMINI_OUTAGES")
            .unwrap_or_default()
            .split(',')
            .filter_map(|outage| outage.split_once('-'))
            .map(|(from, to)| (from.parse().unwrap(), to.parse().unwrap()))
            .collect();
        let endpoint = if outages.is_empty() {
            ENDPOINT.to_owned()
        } else {
            unreliable_relay(outages).await
        };
        let runs = var("ULTRA_QA_GEMINI_SECS")
            .split(',')
            .map(|secs| {
                let at_once = secs == "all";
                let secs = secs.parse().unwrap_or(pcm.len() / SECOND);
                let pcm = pcm[..(secs * SECOND).min(pcm.len())].to_vec();
                let out = out.join(format!("rust-{secs}.txt"));
                let endpoint = endpoint.clone();
                tokio::spawn(async move {
                    let mut provider = Gemini::new(true, 30);
                    provider.start(&endpoint, key, Some("ko"), LIMITS);
                    let start = tokio::time::Instant::now();
                    let mut stopped_at = None;
                    if at_once {
                        provider.send_audio(&pcm).await.unwrap();
                    }
                    for (index, chunk) in pcm.chunks(TICK).enumerate() {
                        if at_once {
                            break;
                        }
                        let due = start + Duration::from_millis(20 * (index as u64 + 1));
                        tokio::select! {
                            _ = tokio::time::sleep_until(due) => {}
                            _ = provider.recv_transcript(), if stopped_at.is_none() => {
                                stopped_at = Some(index / 50);
                            }
                        }
                        if stopped_at.is_some() {
                            break;
                        }
                        provider.send_audio(chunk).await.unwrap();
                    }
                    let stop = tokio::time::Instant::now();
                    let result = provider.disconnect().await;
                    let took = stop.elapsed().as_millis();
                    let summary = match &result {
                        Ok(text) => {
                            format!("ok chars={}", text.as_deref().unwrap_or("").chars().count())
                        }
                        Err(error) => format!("ERROR {error}"),
                    };
                    println!("QA secs={secs} idle_stop={stopped_at:?} finish_ms={took} {summary}");
                    std::fs::write(out, result.ok().flatten().unwrap_or_default()).unwrap();
                })
            })
            .collect::<Vec<_>>();
        for run in runs {
            run.await.unwrap();
        }
    }
}
