//! One explicitly delimited Gemini turn per recording. Revisions are never typed.
use super::{SttConfig, SttProvider, TranscriptEvent};
use crate::{
    api_usage::{ApiUsageAttempt, ObservedUsage},
    error::AppError,
};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::{sync::mpsc, task::JoinHandle, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, Message},
};

pub const MODEL: &str = "gemini-transcribe-live-1";
const ENDPOINT:&str="wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
const FRAME: usize = 3200;
// Audio callbacks can straddle the exact 600 s deadline. Drain the final callback too.
const CAP: usize = 610 * 32000;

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

fn setup(smart: bool, language: Option<&str>) -> Value {
    let languages = match language {
        Some("ko") => vec!["ko-KR"],
        Some("en") => vec!["en-US"],
        Some("ja") => vec!["ja-JP"],
        _ => vec![],
    };
    json!({"setup":{"model":format!("models/{MODEL}"),"generationConfig":{"responseModalities":["TEXT"]},
            "realtimeInputConfig":{"automaticActivityDetection":{"disabled":true}},
            "inputAudioTranscription":{"languageCodes":languages,"mode":if smart{"SMART"}else{"VERBATIM"}}}})
}
type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
async fn send(ws: &mut Socket, data: Value) -> Result<(), AppError> {
    timeout(
        Duration::from_secs(8),
        ws.send(Message::Text(data.to_string())),
    )
    .await
    .map_err(|_| failure("전송 시간 초과"))?
    .map_err(|_| failure("전송 실패"))
}
fn parse(msg: Message) -> Result<Option<Value>, AppError> {
    match msg {
        Message::Text(_) | Message::Binary(_) => {
            let v: Value =
                serde_json::from_slice(&msg.into_data()).map_err(|_| failure("응답 형식 오류"))?;
            if v.get("error").is_some() || v.get("goAway").is_some() {
                return Err(failure("세션이 중단되었습니다."));
            }
            Ok(Some(v))
        }
        Message::Close(_) => Err(failure("완료 전 연결이 끊겼습니다.")),
        _ => Ok(None),
    }
}
async fn open(init: Value) -> Result<Socket, AppError> {
    let mut req = ENDPOINT
        .into_client_request()
        .map_err(|_| failure("주소 오류"))?;
    let mut header = http::HeaderValue::from_str(&key()?).map_err(|_| failure("인증 형식 오류"))?;
    header.set_sensitive(true);
    req.headers_mut().insert("x-goog-api-key", header);
    timeout(Duration::from_secs(10), async {
        let (mut ws, _) = connect_async(req)
            .await
            .map_err(|_| failure("Google 연결 실패. 네트워크와 공유 키를 확인하세요."))?;
        send(&mut ws, init).await?;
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
    let mut ws = open(setup(false, Some("ko"))).await?;
    let _ = timeout(Duration::from_millis(500), ws.close(None)).await;
    Ok(())
}

#[derive(Default)]
struct FinalText {
    text: String,
    smart: bool,
}
impl FinalText {
    fn receive(&mut self, msg: &Value, ended: bool) -> Result<bool, AppError> {
        let sc = &msg["serverContent"];
        if sc["interrupted"] == true {
            return Err(failure("음성 처리 중단"));
        }
        if let Some(s) = sc["inputTranscription"]["text"].as_str() {
            if self.smart {
                self.text.clear();
            }
            self.text.push_str(s);
        }
        if sc["generationComplete"] == true || sc["turnComplete"] == true {
            if !ended {
                return Err(failure(
                    "녹음 종료 전에 서버가 처리를 마쳤습니다. 원본 녹음을 확인하세요.",
                ));
            }
            return Ok(true);
        }
        Ok(false)
    }
}
enum Packet {
    Audio(Vec<u8>),
    Finish,
}
async fn stream(
    mut rx: mpsc::Receiver<Packet>,
    smart: bool,
    init: Value,
) -> Result<String, AppError> {
    let mut ws = open(init).await?;
    let mut turn = FinalText {
        smart,
        ..Default::default()
    };
    let mut bytes = 0usize;
    let mut attempt = ApiUsageAttempt::new("stt", MODEL, "default", true);
    send(&mut ws, json!({"realtimeInput":{"activityStart":{}}})).await?;
    let mut ended = false;
    loop {
        tokio::select! {
            next=ws.next()=>{
                let msg=next.and_then(Result::ok).ok_or_else(||failure("연결이 종료되었습니다."))?;
                if let Some(data)=parse(msg)? {
                    if turn.receive(&data,ended)? {
                        attempt.finish("default",Some(ObservedUsage{duration_seconds:bytes as f64/32000.,duration_reported:true,..Default::default()}),false,true);
                        return Ok(turn.text)
                    }
                }
            },
            packet=rx.recv(), if !ended=>match packet {
                Some(Packet::Audio(chunk))=>{
                    send(&mut ws,json!({"realtimeInput":{"audio":{"mimeType":"audio/pcm;rate=16000","data":STANDARD.encode(&chunk)}}})).await?;
                    bytes+=chunk.len();
                }
                Some(Packet::Finish)=>{
                    send(&mut ws,json!({"realtimeInput":{"activityEnd":{}}})).await?;
                    ended=true;
                }
                None=>return Err(failure("취소됨"))
            }
        }
    }
}

pub struct Gemini {
    smart: bool,
    idle_limit: usize,
    idle: usize,
    count: usize,
    pcm: Vec<u8>,
    sender: Option<mpsc::Sender<Packet>>,
    worker: Option<JoinHandle<Result<String, AppError>>>,
}
impl Gemini {
    pub fn new(smart: bool, idle_secs: u32) -> Self {
        Self {
            smart,
            idle_limit: idle_secs as usize * 32000,
            idle: 0,
            count: 0,
            pcm: Vec::new(),
            sender: None,
            worker: None,
        }
    }
    fn enqueue(&mut self) {
        let frame = std::mem::take(&mut self.pcm);
        if self.idle_limit > 0 {
            for part in frame.chunks(640) {
                let sum: f32 = part
                    .chunks_exact(2)
                    .map(|b| (i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.).powi(2))
                    .sum();
                if sum > 0.012 * 0.012 * (part.len() / 2) as f32 {
                    self.idle = 0
                } else {
                    self.idle += part.len()
                }
            }
        }
        // Continue journalling to disk even after a broken connection. Never publish a prefix.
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
        let (tx, rx) = mpsc::channel(CAP / FRAME + 2);
        self.sender = Some(tx);
        // The microphone and the local recovery journal must not wait for TLS or DNS.
        self.worker = Some(tokio::spawn(stream(
            rx,
            self.smart,
            setup(self.smart, config.language.as_deref()),
        )));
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
        if self.smart && self.idle_limit > 0 && self.idle >= self.idle_limit {
            self.idle_limit = 0;
            return Ok(Some(TranscriptEvent::SpeechEnded));
        }
        std::future::pending().await
    }
    async fn disconnect(&mut self) -> Result<Option<String>, AppError> {
        if !self.pcm.is_empty() {
            self.enqueue()
        }
        if let Some(tx) = self.sender.take() {
            let _ = tx.try_send(Packet::Finish);
        }
        let worker = self.worker.as_mut().ok_or_else(|| failure("세션 없음"))?;
        let text = timeout(Duration::from_secs(40), worker)
            .await
            .map_err(|_| failure("확정 시간 초과"))?
            .map_err(|_| failure("세션이 중단되었습니다."))??;
        self.worker = None;
        Ok((!text.trim().is_empty()).then(|| text.trim().to_owned()))
    }
    fn name(&self) -> &str {
        MODEL
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn revisions_replace_and_interims_never_commit() {
        let mut s = FinalText {
            smart: true,
            ..Default::default()
        };
        for part in ["임시", "확정"] {
            assert!(!s
                .receive(
                    &json!({"serverContent":{"inputTranscription":{"text":part}}}),
                    false
                )
                .unwrap());
        }
        assert!(!s
            .receive(
                &json!({"serverContent":{"interimInputTranscription":{"text":"미완"}}}),
                false
            )
            .unwrap());
        assert!(s
            .receive(&json!({"serverContent":{"generationComplete":true}}), true)
            .unwrap());
        assert_eq!(s.text, "확정");
    }
    #[test]
    fn verbatim_appends_and_rejects_premature_finish() {
        let mut s = FinalText::default();
        for part in ["취소", "하지 마세요."] {
            s.receive(
                &json!({"serverContent":{"inputTranscription":{"text":part}}}),
                false,
            )
            .unwrap();
        }
        assert_eq!(s.text, "취소하지 마세요.");
        assert!(s
            .receive(&json!({"serverContent":{"turnComplete":true}}), false)
            .is_err());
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
        assert_eq!(
            setup(true, Some("ko"))["setup"]["inputAudioTranscription"]["mode"],
            "SMART"
        );
        assert_eq!(
            setup(false, Some("ko"))["setup"]["inputAudioTranscription"]["mode"],
            "VERBATIM"
        );
    }
    #[tokio::test]
    async fn smart_buffers_last_frame_without_typing_twice() {
        let mut p = Gemini::new(true, 1);
        let (tx, mut rx) = mpsc::channel(12);
        p.sender = Some(tx);
        p.worker = Some(tokio::spawn(async move {
            let mut bytes = 0;
            while let Some(message) = rx.recv().await {
                match message {
                    Packet::Audio(buf) => bytes += buf.len(),
                    Packet::Finish => return Ok(bytes.to_string()),
                }
            }
            panic!("unexpected EOF")
        }));
        p.send_audio(&vec![0; 32010]).await.unwrap();
        assert!(matches!(
            p.recv_transcript().await.unwrap(),
            Some(TranscriptEvent::SpeechEnded)
        ));
        assert_eq!(p.disconnect().await.unwrap().unwrap(), "32010");
        assert!(p.disconnect().await.is_err());
    }
}
