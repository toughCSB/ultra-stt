//! Subscription-only Codex text adapter. Only a completed final agent message is dictation.
use super::{prompt, ChunkCallback, LlmConfig, LlmProvider, PolishRequest, PolishResponse};
use crate::{
    error::AppError,
    local_process::{Limits, LocalProcess},
};
use async_trait::async_trait;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[cfg(not(target_os = "macos"))]
const CODEX_EXE_RELATIVE: &str =
    "node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin/codex.exe";
#[cfg(not(target_os = "macos"))]
const CODEX_PACKAGE_RELATIVE: &str = "npm/node_modules/@openai/codex";
const MAX_PROMPT: usize = 64 * 1024;
const MAX_FINAL: usize = 64 * 1024;
const DISABLED: &[&str] = &[
    "shell_tool",
    "code_mode",
    "unified_exec",
    "browser_use",
    "browser_use_external",
    "computer_use",
    "view_image",
    "memories",
    "multi_agent",
    "hooks",
    "apps",
    "plugins",
];

fn limits(deadline: u64) -> Limits {
    Limits {
        stdin: MAX_PROMPT,
        stdout: 4 * 1024 * 1024,
        stderr: 16 * 1024,
        deadline: Duration::from_secs(deadline),
    }
}

#[cfg(not(target_os = "macos"))]
fn codex_package_root() -> Result<PathBuf, AppError> {
    if let Some(path) = std::env::var_os("CODEX_MANAGED_PACKAGE_ROOT") {
        return Ok(PathBuf::from(path));
    }
    let app_data = std::env::var_os("APPDATA").ok_or_else(|| {
        AppError::Config("Could not locate the current user's Codex installation".into())
    })?;
    Ok(PathBuf::from(app_data).join(CODEX_PACKAGE_RELATIVE))
}

#[cfg(any(not(target_os = "macos"), test))]
fn profile_selection(value: &str) -> Result<bool, AppError> {
    match value.trim() {
        "shared" => Ok(false),
        "isolated" => Ok(true),
        _ => Err(AppError::Config(
            "Unknown Ultra STT Codex profile; use shared or isolated".into(),
        )),
    }
}

#[cfg(target_os = "macos")]
fn selected_home() -> Result<Option<PathBuf>, AppError> {
    Ok(None)
}

#[cfg(not(target_os = "macos"))]
fn selected_root(root: Option<PathBuf>) -> Result<Option<PathBuf>, AppError> {
    match root {
        Some(path) if path.is_absolute() => Ok(Some(path)),
        Some(_) => Err(AppError::Config("ULTRA_STT_ROOT must be absolute".into())),
        None => Ok(None),
    }
}

#[cfg(not(target_os = "macos"))]
fn selected_home() -> Result<Option<PathBuf>, AppError> {
    let Some(root) = selected_root(std::env::var_os("ULTRA_STT_ROOT").map(PathBuf::from))? else {
        return Ok(None);
    };
    #[cfg(test)]
    let override_value = std::env::var("ULTRA_STT_CODEX_PROFILE").ok();
    #[cfg(not(test))]
    let override_value: Option<String> = None;
    let value = if let Some(value) = override_value {
        value
    } else {
        match std::fs::read_to_string(root.join("runtime/codex-profile")) {
            Ok(value) => value,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => "shared".into(),
            Err(error) => {
                return Err(AppError::Config(format!(
                    "Cannot read app Codex profile: {error}"
                )))
            }
        }
    };
    if !profile_selection(&value)? {
        return Ok(None);
    }
    let home = root.join("runtime/codex-app-home");
    if !home.is_dir() || !home.join("model-instructions.md").is_file() {
        return Err(AppError::Config(
            "Prepare and sign in to the Ultra STT Codex app profile before enabling it".into(),
        ));
    }
    Ok(Some(home))
}

#[cfg(any(target_os = "macos", test))]
fn macos_codex_candidates(
    user_home: Option<&Path>,
    managed_root: Option<&Path>,
    arm64: bool,
) -> Vec<(PathBuf, PathBuf)> {
    let triple = if arm64 {
        "aarch64-apple-darwin"
    } else {
        "x86_64-apple-darwin"
    };
    let package = if arm64 {
        "codex-darwin-arm64"
    } else {
        "codex-darwin-x64"
    };
    let roots = managed_root
        .filter(|path| path.is_absolute())
        .map(Path::to_path_buf)
        .into_iter()
        .chain(user_home.map(|path| path.join(".local/lib/node_modules/@openai/codex")))
        .chain([
            PathBuf::from("/opt/homebrew/lib/node_modules/@openai/codex"),
            PathBuf::from("/usr/local/lib/node_modules/@openai/codex"),
        ]);
    roots
        .flat_map(|root| {
            [
                root.join(format!(
                    "node_modules/@openai/{package}/vendor/{triple}/bin/codex"
                )),
                root.join(format!("vendor/{triple}/bin/codex")),
            ]
            .into_iter()
            .map(move |exe| (root.clone(), exe))
        })
        .collect()
}

#[cfg(any(target_os = "macos", test))]
fn is_native_macos_executable(path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0; 4];
    file.read_exact(&mut magic).is_ok()
        && matches!(
            magic,
            [0xcf, 0xfa, 0xed, 0xfe]
                | [0xfe, 0xed, 0xfa, 0xcf]
                | [0xca, 0xfe, 0xba, 0xbe]
                | [0xbe, 0xba, 0xfe, 0xca]
        )
}

fn spawn(args: &[&str], limits: Limits, home: Option<&Path>) -> Result<LocalProcess, AppError> {
    #[cfg(target_os = "macos")]
    let (package_root, exe, cwd) = {
        let user_home = std::env::var_os("HOME").map(PathBuf::from);
        let managed_root = std::env::var_os("CODEX_MANAGED_PACKAGE_ROOT").map(PathBuf::from);
        let (package_root, exe) = macos_codex_candidates(
            user_home.as_deref(),
            managed_root.as_deref(),
            cfg!(target_arch = "aarch64"),
        )
        .into_iter()
        .find(|(_, exe)| is_native_macos_executable(exe))
        .ok_or_else(|| {
            AppError::Config("Existing native macOS Codex executable is unavailable".into())
        })?;
        let data = std::env::var_os("ULTRA_STT_DATA_DIR")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME").map(|home| {
                    PathBuf::from(home).join("Library/Application Support/com.ultrastt.personal")
                })
            })
            .ok_or_else(|| AppError::Config("Cannot locate macOS application data".into()))?;
        (package_root, exe, data.join("runtime/codex"))
    };
    #[cfg(not(target_os = "macos"))]
    let (package_root, exe, cwd) = {
        let package_root = codex_package_root()?;
        let exe = std::env::var_os("ULTRA_STT_CODEX_EXE")
            .map(PathBuf::from)
            .unwrap_or_else(|| package_root.join(CODEX_EXE_RELATIVE));
        if !exe.is_file() {
            return Err(AppError::Config(
                "Native Codex executable is unavailable".into(),
            ));
        }
        let cwd = match selected_root(std::env::var_os("ULTRA_STT_ROOT").map(PathBuf::from))? {
            Some(root) => root.join("runtime/codex"),
            None => std::env::temp_dir().join("opentypeless-codex"),
        };
        (package_root, exe, cwd)
    };
    std::fs::create_dir_all(&cwd)
        .map_err(|e| AppError::Config(format!("Cannot prepare Codex working directory: {e}")))?;
    LocalProcess::spawn(&exe, limits, |command| {
        command.current_dir(&cwd);
        command
            .args(args)
            .env("CODEX_MANAGED_PACKAGE_ROOT", &package_root);
        if let Some(home) = home {
            command.env("CODEX_HOME", home);
        }
        for name in [
            "OPENAI_API_KEY",
            "CODEX_API_KEY",
            "AZURE_OPENAI_API_KEY",
            "OPENAI_BASE_URL",
            "OPENAI_API_BASE",
            "AZURE_OPENAI_ENDPOINT",
            "CODEX_BASE_URL",
            "CODEX_API_BASE_URL",
        ] {
            command.env_remove(name);
        }
    })
    .map_err(|e| AppError::Config(format!("Cannot start native Codex: {e}")))
}

pub async fn check_chatgpt_login() -> Result<(), AppError> {
    let home = selected_home()?;
    check_profile_login(home.as_deref()).await
}

async fn check_profile_login(home: Option<&Path>) -> Result<(), AppError> {
    let bound = limits(10);
    let output = spawn(&["login", "status"], bound, home)?
        .run(b"", bound)
        .await
        .map_err(|e| AppError::Config(format!("Codex login status unavailable: {e}")))?;
    // Native Codex currently prints `login status` to stderr, unlike JSONL exec.
    let status = String::from_utf8([output.stdout, output.stderr].concat())
        .map_err(|_| AppError::Config("Invalid Codex login status".into()))?;
    if !output.status.success() || status.trim() != "Logged in using ChatGPT" {
        return Err(AppError::Auth(
            "Codex requires an active ChatGPT subscription login (API-key login is not supported)"
                .into(),
        ));
    }
    Ok(())
}

fn parse_final(stdout: &[u8]) -> Result<String, AppError> {
    let mut final_text: Option<String> = None;
    let mut completed = false;
    for line in stdout
        .split(|b| *b == b'\n')
        .filter(|line| !line.is_empty())
    {
        let value: serde_json::Value = serde_json::from_slice(line)
            .map_err(|_| AppError::Config("Malformed Codex JSONL".into()))?;
        match value["type"].as_str() {
            Some("item.completed") if value["item"]["type"] == "agent_message" => {
                if completed {
                    return Err(AppError::Config(
                        "Codex final message arrived after turn completion".into(),
                    ));
                }
                let text = value["item"]["text"]
                    .as_str()
                    .ok_or_else(|| AppError::Config("Missing Codex final message".into()))?;
                if text.len() > MAX_FINAL {
                    return Err(AppError::Config(
                        "Codex final message exceeded limit".into(),
                    ));
                }
                final_text = Some(text.to_owned());
            }
            Some("turn.completed") => {
                completed = true;
            }
            Some("turn.failed") | Some("error") | Some("item.failed") => {
                return Err(AppError::Config("Codex cleanup failed".into()))
            }
            Some("item.started") | Some("item.updated") | Some("item.completed")
                if !matches!(
                    value["item"]["type"].as_str(),
                    Some("agent_message" | "reasoning")
                ) =>
            {
                return Err(AppError::Config(
                    "Codex attempted a tool instead of text cleanup".into(),
                ));
            }
            _ => {}
        }
    }
    let text = final_text.filter(|text| !text.trim().is_empty());
    if !completed {
        return Err(AppError::Config("Codex turn did not complete".into()));
    }
    text.ok_or_else(|| AppError::Config("Codex returned no final text".into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReasoningEffort {
    Low,
    Medium,
    High,
}

impl ReasoningEffort {
    pub(crate) fn api_value(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    fn config_override(self) -> &'static str {
        match self {
            Self::Low => "model_reasoning_effort=\"low\"",
            Self::Medium => "model_reasoning_effort=\"medium\"",
            Self::High => "model_reasoning_effort=\"high\"",
        }
    }
}

pub(crate) fn polish_effort(req: &PolishRequest) -> ReasoningEffort {
    if matches!(
        req.voice_intent.kind,
        crate::voice_intent::VoiceIntentKind::AskSelection
            | crate::voice_intent::VoiceIntentKind::OpenQuestion
            | crate::voice_intent::VoiceIntentKind::Search
    ) {
        return ReasoningEffort::High;
    }
    if req.voice_intent.kind == crate::voice_intent::VoiceIntentKind::DictateInsert
        && req
            .selected_text
            .as_ref()
            .is_none_or(|text| text.trim().is_empty())
        && !req.translate_enabled
        && req.mapped_scene_prompt.trim().is_empty()
        && req.active_scene_prompt.trim().is_empty()
        && req.polish_custom_prompt.trim().is_empty()
        && matches!(req.polish_style.trim(), "original" | "clean" | "minimal")
    {
        ReasoningEffort::Low
    } else {
        ReasoningEffort::Medium
    }
}

fn exec_args(model: &str, effort: ReasoningEffort) -> Vec<&str> {
    let mut args = vec![
        "exec",
        "--ignore-user-config",
        "--ephemeral",
        "--sandbox",
        "read-only",
        "--skip-git-repo-check",
        "--color",
        "never",
        "--json",
        "-m",
        model,
        "-c",
        effort.config_override(),
        "-c",
        "service_tier=\"priority\"",
        "-c",
        "web_search=\"disabled\"",
        "-c",
        "project_doc_max_bytes=0",
    ];
    for feature in DISABLED {
        args.extend(["--disable", feature]);
    }
    args.extend(["-c", "skills.include_instructions=false"]);
    args.push("-");
    args
}

fn profile_exec_args(model: &str, effort: ReasoningEffort, home: Option<&Path>) -> Vec<String> {
    let mut args: Vec<String> = exec_args(model, effort)
        .into_iter()
        .map(String::from)
        .collect();
    if let Some(home) = home {
        args.pop();
        let path = home
            .join("model-instructions.md")
            .to_string_lossy()
            .replace('\\', "/");
        let quoted = serde_json::to_string(&path).expect("A string path is serializable");
        args.extend([
            "-c".into(),
            format!("model_instructions_file={quoted}"),
            "-".into(),
        ]);
    }
    args
}

pub async fn run_text(model: &str, content: &str) -> Result<String, AppError> {
    run_text_with_effort(model, content, ReasoningEffort::High).await
}

fn supported_model(model: &str) -> bool {
    matches!(model, "gpt-6-luna" | "gpt-6.1-sol" | "gpt-6.1-terra")
}

pub(crate) async fn run_text_with_effort(
    model: &str,
    content: &str,
    effort: ReasoningEffort,
) -> Result<String, AppError> {
    if content.len() > MAX_PROMPT {
        return Err(AppError::Config("Codex prompt exceeded limit".into()));
    }
    if !supported_model(model) {
        return Err(AppError::Config("Unsupported Codex CLI model".into()));
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    let home = selected_home()?;
    let auth_start = Instant::now();
    check_profile_login(home.as_deref()).await?;
    tracing::info!(
        auth_ms = auth_start.elapsed().as_millis() as u64,
        "Codex login preflight completed"
    );
    let owned_args = profile_exec_args(model, effort, home.as_deref());
    let args: Vec<&str> = owned_args.iter().map(String::as_str).collect();
    let mut bound = limits(60);
    bound.deadline = deadline.saturating_duration_since(Instant::now());
    if bound.deadline.is_zero() {
        return Err(AppError::Config("Codex cleanup deadline exceeded".into()));
    }
    let exec_start = Instant::now();
    let output = spawn(&args, bound, home.as_deref())?
        .run(content.as_bytes(), bound)
        .await
        .map_err(|e| AppError::Config(format!("Native Codex cleanup failed: {e}")))?;
    tracing::info!(
        exec_ms = exec_start.elapsed().as_millis() as u64,
        ?effort,
        service_tier = "priority",
        isolated_profile = home.is_some(),
        "Codex cleanup process completed"
    );
    if !output.status.success() {
        return Err(AppError::Config(format!(
            "Native Codex exited with {}",
            output.status
        )));
    }
    parse_final(&output.stdout)
}

pub struct CodexProvider;

pub(crate) fn preserve_dictation(req: &PolishRequest, polished: String) -> String {
    if req.voice_intent.kind != crate::voice_intent::VoiceIntentKind::DictateInsert {
        return polished;
    }
    let invented_marker = [
        "[불명확",
        "[음성 인식 불가",
        "[inaudible",
        "[unintelligible",
    ]
    .iter()
    .any(|marker| polished.contains(marker) && !req.raw_text.contains(marker));
    let normalize = |text: &str| {
        text.chars()
            .filter(|character| character.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let original = normalize(&req.raw_text);
    let cleaned = normalize(&polished);
    let opening_only = original.chars().count() >= 200
        && cleaned.chars().count() >= 20
        && cleaned.chars().count().saturating_mul(3) < original.chars().count()
        && original.starts_with(&cleaned);
    if polished.trim().is_empty() || invented_marker || opening_only {
        tracing::warn!("AI dictation cleanup lost content or invented an audio uncertainty marker; preserving the raw transcript");
        req.raw_text.clone()
    } else {
        polished
    }
}

pub(crate) fn polish_content(req: &PolishRequest) -> String {
    let has_selected_text = req
        .selected_text
        .as_ref()
        .is_some_and(|s| !s.trim().is_empty());
    let system = prompt::build_context_system_prompt(prompt::ContextPromptOptions {
        context: &req.context,
        dictionary: &req.dictionary,
        correction_rules: &req.correction_rules,
        polish_style: &req.polish_style,
        personal_style_prompt: "",
        mapped_scene_prompt: &req.mapped_scene_prompt,
        active_scene_prompt: &req.active_scene_prompt,
        polish_custom_prompt: &req.polish_custom_prompt,
        translate_enabled: req.translate_enabled,
        target_lang: &req.target_lang,
        has_selected_text,
        voice_intent: Some(&req.voice_intent),
    });
    let selected = req
        .selected_text
        .as_deref()
        .map(|text| format!("<selected_text>\n{text}\n</selected_text>\n"))
        .unwrap_or_default();
    let terminology = if !req.dictionary.is_empty()
        || req.correction_rules.iter().any(|rule| rule.enabled)
    {
        "\nTERMINOLOGY PRIORITY: For a clearly matching term, the supplied dictionary's exact spelling and enabled correction rules override phonetic spelling and language-preservation rules, including Korean transliterations of English terms. Do not leave a clearly matching canonical dictionary term in phonetic form. Do not guess uncertain or unrelated names."
    } else {
        ""
    };
    format!("{system}\nRetain only the final version of an unambiguous spontaneous self-correction; preserve deliberate contrasts, negations and uncertainty.{terminology}\n{selected}<transcription>\n{}\n</transcription>", req.raw_text)
}

#[async_trait]
impl LlmProvider for CodexProvider {
    async fn polish(
        &self,
        config: &LlmConfig,
        req: &PolishRequest,
        _on_chunk: Option<&ChunkCallback>,
    ) -> Result<PolishResponse, AppError> {
        let content = polish_content(req);
        Ok(PolishResponse {
            polished_text: preserve_dictation(
                req,
                run_text_with_effort(&config.model, &content, polish_effort(req)).await?,
            ),
        })
    }
    fn name(&self) -> &str {
        "Codex (ChatGPT subscription)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_codex_lookup_includes_current_user_npm_and_both_native_layouts() {
        let user_home = std::env::temp_dir().join("ultra-stt-codex-home");
        let candidates = macos_codex_candidates(Some(&user_home), None, true);
        let root = user_home.join(".local/lib/node_modules/@openai/codex");
        assert!(candidates.contains(&(
            root.clone(),
            root.join(
                "node_modules/@openai/codex-darwin-arm64/vendor/aarch64-apple-darwin/bin/codex"
            )
        )));
        assert!(candidates.contains(&(
            root.clone(),
            root.join("vendor/aarch64-apple-darwin/bin/codex")
        )));
        assert!(macos_codex_candidates(None, None, false)
            .iter()
            .all(|(_, exe)| exe.to_string_lossy().contains("x86_64-apple-darwin")));
        assert!(
            !macos_codex_candidates(None, Some(Path::new("relative/package")), true)
                .iter()
                .any(|(root, _)| root == Path::new("relative/package"))
        );
    }

    #[test]
    fn macos_codex_lookup_rejects_script_shims_and_accepts_native_executables() {
        let path = std::env::temp_dir().join(format!("ultra-stt-codex-{}", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"#!/bin/sh\nexit 0\n").unwrap();
        assert!(!is_native_macos_executable(&path));
        std::fs::write(&path, [0xcf, 0xfa, 0xed, 0xfe]).unwrap();
        assert!(is_native_macos_executable(&path));
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    #[ignore = "Uses the existing ChatGPT subscription for a fixed connection probe"]
    async fn macos_current_user_codex_connection() {
        let response = run_text_with_effort("gpt-6-luna", "Return only OK.", ReasoningEffort::Low)
            .await
            .unwrap();
        assert_eq!(response.trim(), "OK");
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn selected_root_allows_local_cli_without_app_root_and_rejects_relative_root() {
        assert_eq!(selected_root(None).unwrap(), None);
        assert!(matches!(
            selected_root(Some(PathBuf::from("relative/runtime"))),
            Err(AppError::Config(message)) if message.contains("ULTRA_STT_ROOT")
        ));
        let absolute = std::env::temp_dir();
        assert_eq!(
            selected_root(Some(absolute.clone())).unwrap(),
            Some(absolute)
        );
    }

    #[test]
    fn supported_subscription_models_are_exact() {
        for model in ["gpt-6-luna", "gpt-6.1-sol", "gpt-6.1-terra"] {
            assert!(supported_model(model));
        }
        for model in ["gpt-6", "gpt-6.1", "gpt-6.1-sol ", "gpt-6.1-unknown"] {
            assert!(!supported_model(model));
        }
    }

    #[test]
    fn dictation_cleanup_does_not_return_only_a_short_opening_prefix() {
        let mut request = dictation_request();
        let opening = "오늘 프로젝트 일정과 예산 그리고 담당자별 진행 상황을 설명하겠습니다.";
        request.raw_text = format!(
            "{opening} {} 마지막 항목도 반드시 포함합니다.",
            "세부 일정과 계약 금액은 다음 주 회의에서 각각 확인합니다. ".repeat(12)
        );
        assert_eq!(
            preserve_dictation(&request, opening.into()),
            request.raw_text
        );
    }

    #[test]
    fn dictation_cleanup_keeps_complete_concise_rewrites() {
        let mut request = dictation_request();
        let opening = "오늘 프로젝트 일정과 예산 그리고 담당자별 진행 상황을 설명하겠습니다.";
        request.raw_text = format!(
            "{opening} {} 최종 결론은 계약을 유지하는 것입니다.",
            "세부 일정은 회의에서 확인합니다. ".repeat(20)
        );
        let concise = format!("{opening} 최종 결론은 계약 유지입니다.");
        assert_eq!(preserve_dictation(&request, concise.clone()), concise);
    }

    #[test]
    fn dictation_does_not_invent_unclear_audio_markers_or_lose_the_original() {
        let mut request = dictation_request();
        assert_eq!(
            preserve_dictation(&request, "[불명확: 음성 인식 불가]입니다".into()),
            request.raw_text
        );
        assert_eq!(preserve_dictation(&request, "  ".into()), request.raw_text);
        assert_eq!(
            preserve_dictation(&request, "정상 정리 문장".into()),
            "정상 정리 문장"
        );
        request.raw_text = "원문에 [불명확: 음성 인식 불가] 표기가 있습니다".into();
        assert_eq!(
            preserve_dictation(&request, request.raw_text.clone()),
            request.raw_text
        );
    }
    #[test]
    fn app_profile_selection_is_explicit_and_rejects_unknown_values() {
        assert!(!profile_selection("shared\n").unwrap());
        assert!(profile_selection("isolated\n").unwrap());
        assert!(profile_selection("unknown").is_err());
        assert!(profile_selection("").is_err());
    }

    #[test]
    fn app_profile_replaces_only_base_instructions_and_preserves_safety_flags() {
        let home = Path::new("D:/app profile/codex-app-home");
        let args = profile_exec_args("gpt-6-luna", ReasoningEffort::Medium, Some(home));
        assert!(args.windows(2).any(|pair| pair
            == [
                "-c",
                "model_instructions_file=\"D:/app profile/codex-app-home/model-instructions.md\""
            ]));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["--sandbox", "read-only"]));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["-c", "service_tier=\"priority\""]));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["-c", "model_reasoning_effort=\"medium\""]));
        assert_eq!(args.last().map(String::as_str), Some("-"));
        assert_eq!(
            profile_exec_args("gpt-6-luna", ReasoningEffort::High, None),
            exec_args("gpt-6-luna", ReasoningEffort::High)
        );
    }
    #[test]
    fn cleanup_excludes_unused_skill_catalog_without_weakening_quality_or_sandbox() {
        let args = exec_args("gpt-6-luna", ReasoningEffort::High);
        assert!(args
            .windows(2)
            .any(|pair| pair == ["-c", "skills.include_instructions=false"]));
        assert!(args.windows(2).any(|pair| pair == ["-m", "gpt-6-luna"]));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["-c", "model_reasoning_effort=\"high\""]));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["-c", "service_tier=\"priority\""]));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["--sandbox", "read-only"]));
        assert!(args.contains(&"--ignore-user-config"));
        assert!(args.contains(&"--ephemeral"));
        assert!(!args.contains(&"skip_host_skill_discovery"));
    }

    fn dictation_request() -> PolishRequest {
        PolishRequest {
            raw_text: "맥에서 음성 입력을 테스트하고 있습니다.".into(),
            context: crate::app_detector::types::ContextProfile::general_native().summary(),
            dictionary: vec![],
            correction_rules: vec![],
            polish_style: "clean".into(),
            mapped_scene_prompt: String::new(),
            active_scene_prompt: String::new(),
            polish_custom_prompt: String::new(),
            translate_enabled: false,
            target_lang: "en".into(),
            selected_text: None,
            operation_id: None,
            voice_intent: crate::voice_intent::VoiceIntent::from_parts(
                crate::voice_intent::VoiceIntentKind::DictateInsert,
                crate::voice_intent::VoiceOutputPlacement::InsertAtCursor,
                1.0,
                None,
                None,
                None,
                None,
            )
            .unwrap(),
        }
    }

    #[test]
    fn terminology_priority_requires_configured_dictionary_or_enabled_corrections() {
        let mut request = dictation_request();
        assert!(!polish_content(&request).contains("TERMINOLOGY PRIORITY"));
        request.dictionary.push("Ultra STT".into());
        assert!(polish_content(&request).contains("TERMINOLOGY PRIORITY"));
        request.dictionary.clear();
        request.correction_rules.push(super::super::CorrectionRule {
            id: 1,
            pattern: "따이프리스".into(),
            replacement: "Typeless".into(),
            enabled: false,
        });
        assert!(!polish_content(&request).contains("TERMINOLOGY PRIORITY"));
        request.correction_rules[0].enabled = true;
        assert!(polish_content(&request).contains("TERMINOLOGY PRIORITY"));
    }

    #[test]
    fn ordinary_dictation_uses_low_fast_and_preserves_prompt_constraints() {
        let mut request = dictation_request();
        request.selected_text = Some("  ".into());
        for style in ["original", "clean", "minimal"] {
            request.polish_style = style.into();
            assert_eq!(
                polish_effort(&request).config_override(),
                "model_reasoning_effort=\"low\""
            );
        }
        let args = exec_args("gpt-6-luna", polish_effort(&request));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["-c", "model_reasoning_effort=\"low\""]));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["-c", "service_tier=\"priority\""]));
        assert!(args
            .windows(2)
            .any(|pair| pair == ["--sandbox", "read-only"]));
    }

    #[test]
    fn formatting_translation_and_custom_instructions_use_medium_fast() {
        let base = dictation_request();
        let mut variants = vec![];
        let mut selected = base.clone();
        selected.selected_text = Some("원문".into());
        variants.push(selected);
        let mut translated = base.clone();
        translated.translate_enabled = true;
        variants.push(translated);
        let mut mapped = base.clone();
        mapped.mapped_scene_prompt = "Scene".into();
        variants.push(mapped);
        let mut scene = base.clone();
        scene.active_scene_prompt = "Scene".into();
        variants.push(scene);
        let mut custom = base.clone();
        custom.polish_custom_prompt = "Custom".into();
        variants.push(custom);
        for style in ["structured", "professional", "unknown"] {
            let mut styled = base.clone();
            styled.polish_style = style.into();
            variants.push(styled);
        }
        for kind in [
            crate::voice_intent::VoiceIntentKind::DraftInsert,
            crate::voice_intent::VoiceIntentKind::RewriteSelection,
            crate::voice_intent::VoiceIntentKind::TranslateInsert,
            crate::voice_intent::VoiceIntentKind::TranslateSelection,
        ] {
            let mut special = base.clone();
            special.voice_intent.kind = kind;
            variants.push(special);
        }
        for request in variants {
            assert_eq!(polish_effort(&request), ReasoningEffort::Medium);
            let args = exec_args("gpt-6-luna", polish_effort(&request));
            assert!(args
                .windows(2)
                .any(|pair| pair == ["-c", "service_tier=\"priority\""]));
        }
    }

    #[test]
    fn length_dictionary_and_corrections_do_not_raise_dictation_effort() {
        let mut request = dictation_request();
        request.dictionary.push("Ultra STT".into());
        request.correction_rules.push(super::super::CorrectionRule {
            id: 1,
            pattern: "따이프리스".into(),
            replacement: "Typeless".into(),
            enabled: true,
        });
        for style in ["original", "minimal", "clean"] {
            request.polish_style = style.into();
            for length in [1024, 1025, 8192] {
                request.raw_text = "가".repeat(length);
                assert_eq!(
                    polish_effort(&request).config_override(),
                    "model_reasoning_effort=\"low\""
                );
                let content = polish_content(&request);
                assert!(content.contains("TERMINOLOGY PRIORITY"));
                assert!(content.contains("Typeless"));
                assert!(content.contains(&request.raw_text));
            }
        }
    }

    #[test]
    fn explicit_questions_and_search_keep_high_fast() {
        for kind in [
            crate::voice_intent::VoiceIntentKind::AskSelection,
            crate::voice_intent::VoiceIntentKind::OpenQuestion,
            crate::voice_intent::VoiceIntentKind::Search,
        ] {
            let mut request = dictation_request();
            request.voice_intent.kind = kind;
            assert_eq!(polish_effort(&request), ReasoningEffort::High);
            let args = exec_args("gpt-6-luna", polish_effort(&request));
            assert!(args
                .windows(2)
                .any(|pair| pair == ["-c", "service_tier=\"priority\""]));
        }
    }

    #[test]
    fn original_dictation_preserves_form_across_app_contexts() {
        use crate::app_detector::types::ContextFamily;
        let mut request = dictation_request();
        request.polish_style = "original".into();
        for family in [
            ContextFamily::Email,
            ContextFamily::WorkChat,
            ContextFamily::PersonalChat,
            ContextFamily::Document,
            ContextFamily::ProjectManagement,
            ContextFamily::DeveloperCollaboration,
            ContextFamily::PromptOrCode,
            ContextFamily::Support,
            ContextFamily::Social,
            ContextFamily::General,
        ] {
            request.context.family = family;
            let content = polish_content(&request);
            assert!(content.contains("POLISH STYLE: Original"));
            assert!(content.contains("unmistakable speech-recognition errors"));
            assert!(content.contains("Never guess uncertain names"));
            assert!(content.contains("Preserve existing line breaks"));
            assert!(!content.contains("format as a numbered list"));
            assert!(!content.contains("separate them with a blank line"));
            assert!(!content.contains(
                &super::super::context_policy::ContextPolicy::for_family(family)
                    .render_family_rules(family)
            ));
            assert!(content.contains("<transcription>"));
        }
        request.translate_enabled = true;
        request.target_lang = "ko".into();
        assert!(polish_content(&request).contains("translate the entire result into Korean"));
    }

    #[test]
    fn original_style_respects_scenes_selected_text_and_explicit_operations() {
        let mut request = dictation_request();
        request.polish_style = "original".into();
        let mut variants = vec![];
        let mut selected = request.clone();
        selected.selected_text = Some("Existing text".into());
        variants.push(selected);
        let mut mapped = request.clone();
        mapped.mapped_scene_prompt = "Use an email body.".into();
        variants.push(mapped);
        let mut scene = request.clone();
        scene.active_scene_prompt = "Use meeting notes.".into();
        variants.push(scene);
        request.voice_intent.kind = crate::voice_intent::VoiceIntentKind::DraftInsert;
        variants.push(request);
        for variant in variants {
            let content = polish_content(&variant);
            assert!(!content.contains("POLISH STYLE: Original"));
            assert!(!content.contains("Do not rephrase, summarize, expand, reorder"));
            assert_eq!(polish_effort(&variant), ReasoningEffort::Medium);
        }
    }

    async fn paired_effort_output(
        config: &LlmConfig,
        request: &PolishRequest,
        name: &str,
        baseline: ReasoningEffort,
    ) -> String {
        let candidate = polish_effort(request);
        let content = polish_content(request);
        let order = if name.len() % 2 == 0 {
            [baseline, candidate]
        } else {
            [candidate, baseline]
        };
        let mut candidate_output = None;
        for effort in order {
            let started = Instant::now();
            let raw_output = run_text_with_effort(&config.model, &content, effort)
                .await
                .unwrap();
            let output = preserve_dictation(request, raw_output.clone());
            assert_eq!(
                output, raw_output,
                "Live output required raw fallback: {name}"
            );
            println!(
                "POLISH_EFFORT_SAMPLE {}",
                serde_json::json!({
                    "case": name,
                    "style": request.polish_style,
                    "effort": format!("{effort:?}"),
                    "candidate": effort == candidate,
                    "elapsed_ms": started.elapsed().as_millis() as u64,
                    "raw_fallback": false,
                    "text": output,
                })
            );
            if effort == candidate {
                candidate_output = Some(output);
            }
        }
        candidate_output.unwrap()
    }

    #[tokio::test]
    #[ignore = "Requires an existing ChatGPT subscription login and uses Fast quota"]
    async fn live_original_polish_preserves_words_and_corrects_only_clear_errors() {
        let config = LlmConfig {
            model: "gpt-6-luna".into(),
            ..LlmConfig::default()
        };
        let fixtures = [
            ("spoken-list", "음 오늘 할 일은 첫째 계약서 검토 둘째 영수증 세 장 정리야 그리고 예약은 취소하지 마"),
            ("typo", "어 오늘은 왠일인지 기분이 좋네 근데 내일 예약은 취소하지 마"),
            ("emphasis", "정말 정말 중요해 프로젝트 이름은 누리봄이야 B2B API v2.1은 변경하지 마"),
        ];
        for (name, text) in fixtures {
            let mut request = dictation_request();
            request.polish_style = "original".into();
            request.context.family = crate::app_detector::types::ContextFamily::Email;
            request.raw_text = text.into();
            assert_eq!(polish_effort(&request), ReasoningEffort::Low);
            let started = Instant::now();
            let output = paired_effort_output(
                &config,
                &request,
                &format!("original-{name}"),
                ReasoningEffort::Medium,
            )
            .await;
            let compact: String = output
                .chars()
                .filter(|character| !character.is_whitespace() && !character.is_ascii_punctuation())
                .collect();
            let faithful = match name {
                "spoken-list" => {
                    compact == "오늘할일은첫째계약서검토둘째영수증세장정리야그리고예약은취소하지마"
                }
                "typo" => compact == "오늘은웬일인지기분이좋네근데내일예약은취소하지마",
                "emphasis" => {
                    compact == "정말정말중요해프로젝트이름은누리봄이야B2BAPIv21은변경하지마"
                }
                _ => false,
            };
            assert!(
                faithful && !output.contains('\n'),
                "Original dictation was rewritten ({name}): {output}"
            );
            println!(
                "LIVE_ORIGINAL case={name} effort=Low elapsed_ms={} output={output}",
                started.elapsed().as_millis()
            );
        }
    }

    #[tokio::test]
    #[ignore = "Requires shared and isolated ChatGPT logins and uses Fast quota"]
    async fn live_app_profile_paired_latency() {
        let root = PathBuf::from(std::env::var_os("ULTRA_STT_ROOT").unwrap());
        let home = root.join("runtime/codex-app-home");
        assert!(home.join("model-instructions.md").is_file());
        let request = dictation_request();
        let content = polish_content(&request);
        for repetition in 0..5 {
            let order = if repetition % 2 == 0 {
                [false, true]
            } else {
                [true, false]
            };
            for isolated in order {
                let selected = isolated.then_some(home.as_path());
                let started = Instant::now();
                check_profile_login(selected).await.unwrap();
                let owned = profile_exec_args("gpt-6-luna", polish_effort(&request), selected);
                let args: Vec<&str> = owned.iter().map(String::as_str).collect();
                let bound = limits(60);
                let output = spawn(&args, bound, selected)
                    .unwrap()
                    .run(content.as_bytes(), bound)
                    .await
                    .unwrap();
                assert!(output.status.success());
                let final_text = parse_final(&output.stdout).unwrap();
                let compact: String = final_text
                    .chars()
                    .filter(|character| !character.is_whitespace())
                    .collect();
                assert_eq!(
                    compact.trim_end_matches(['.', '。']),
                    "맥에서음성입력을테스트하고있습니다"
                );
                let usage = output
                    .stdout
                    .split(|byte| *byte == b'\n')
                    .filter_map(|line| serde_json::from_slice::<serde_json::Value>(line).ok())
                    .find(|event| event["type"] == "turn.completed")
                    .unwrap()["usage"]
                    .clone();
                println!(
                    "APP_PROFILE_PAIRED {}",
                    serde_json::json!({
                        "repetition": repetition + 1, "profile": if isolated { "isolated" } else { "shared" },
                        "elapsed_ms": started.elapsed().as_millis() as u64, "faithful": true, "usage": usage,
                    })
                );
            }
        }
    }

    #[tokio::test]
    #[ignore = "Requires an existing ChatGPT subscription login and uses Fast quota"]
    async fn live_hybrid_polish_preserves_synthetic_facts() {
        let config = LlmConfig {
            model: "gpt-6-luna".into(),
            ..LlmConfig::default()
        };
        let mut dictionary = dictation_request();
        dictionary.raw_text = "울트라 에스티티 앱으로 테스트합니다. 예약은 취소하지 마세요.".into();
        dictionary.dictionary = vec!["Ultra STT".into()];
        assert_eq!(polish_effort(&dictionary), ReasoningEffort::Low);
        let dictionary_output =
            paired_effort_output(&config, &dictionary, "dictionary", ReasoningEffort::High).await;
        assert!(
            dictionary_output.contains("Ultra STT") && dictionary_output.contains("취소하지"),
            "Dictionary or negation changed: {dictionary_output}"
        );
        println!("LIVE_HYBRID case=dictionary effort=Low faithful=true");
        let fixtures = [
            ("simple", "맥에서 음성 입력을 테스트하고 있습니다."),
            ("amount", "견적 금액은 십칠만 삼천오백 원 아니 십삼만 칠천오백 원입니다. 부가세는 별도입니다."),
            ("name", "김민서 팀장님 아니 최서준 팀장님께 검토 요청을 보내 주세요. 수신자는 최서준 팀장님 한 분입니다."),
            ("negation", "예약을 취소하지 마세요. 날짜만 10월 3일에서 10월 4일로 바꿔 주세요. 인원은 두 명 그대로예요."),
            ("technical", "어 B2B API v2.1 배포 전에 GitHub pull request 124번을 확인해 주세요. main 브랜치는 변경하지 마세요."),
        ];
        for (name, text) in fixtures {
            let mut request = dictation_request();
            request.raw_text = text.into();
            assert_eq!(polish_effort(&request), ReasoningEffort::Low);
            let started = Instant::now();
            let output =
                paired_effort_output(&config, &request, name, ReasoningEffort::Medium).await;
            let compact: String = output
                .chars()
                .filter(|character| !character.is_whitespace() && *character != ',')
                .collect();
            let faithful = match name {
                "simple" => {
                    compact.trim_end_matches(['.', '。']) == "맥에서음성입력을테스트하고있습니다"
                }
                "amount" => {
                    [
                        "137,500",
                        "137500",
                        "13만7천5백",
                        "13만7500",
                        "십삼만칠천오백",
                    ]
                    .iter()
                    .any(|amount| compact.contains(amount))
                        && compact.contains("부가세")
                        && compact.contains("별도")
                        && !compact.contains("173")
                        && !compact.contains("십칠만")
                }
                "name" => {
                    compact.contains("최서준")
                        && !compact.contains("김민서")
                        && ["한분", "1명", "한명"]
                            .iter()
                            .any(|count| compact.contains(count))
                }
                "negation" => {
                    compact.contains("취소하지")
                        && compact.contains("10월4일")
                        && ["두명", "2명"].iter().any(|count| compact.contains(count))
                }
                "technical" => ["B2B", "API", "v2.1", "GitHub", "124", "main", "변경하지"]
                    .iter()
                    .all(|fact| compact.contains(fact)),
                _ => false,
            };
            assert!(faithful, "Synthetic {name} facts changed: {output}");
            println!(
                "LIVE_HYBRID case={name} effort=Low elapsed_ms={} faithful=true",
                started.elapsed().as_millis()
            );
        }
        let mut translated = dictation_request();
        translated.translate_enabled = true;
        let translated_output =
            paired_effort_output(&config, &translated, "translation", ReasoningEffort::High)
                .await
                .to_lowercase();
        assert!(
            translated_output.contains("mac")
                && translated_output.contains("test")
                && (translated_output.contains("voice") || translated_output.contains("speech")),
            "Translation changed facts: {translated_output}"
        );
        println!("LIVE_HYBRID case=translation effort=Medium faithful=true");
        let mut selected = dictation_request();
        selected.raw_text =
            "금액만 137,500원으로 바꿔 주세요. 부가세 별도라는 내용은 유지해 주세요.".into();
        selected.selected_text = Some("견적 금액은 173,500원입니다. 부가세는 별도입니다.".into());
        selected.voice_intent = crate::voice_intent::VoiceIntent::from_parts(
            crate::voice_intent::VoiceIntentKind::RewriteSelection,
            crate::voice_intent::VoiceOutputPlacement::ReplaceSelection,
            1.0,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let selected_output =
            paired_effort_output(&config, &selected, "selected-edit", ReasoningEffort::High).await;
        let compact = selected_output.replace([' ', ','], "");
        assert!(
            compact.contains("137500")
                && !compact.contains("173500")
                && compact.contains("부가세")
                && compact.contains("별도"),
            "Selected edit changed facts: {selected_output}"
        );
        println!("LIVE_HYBRID case=selected-edit effort=Medium faithful=true");
        let mut corrected = dictation_request();
        corrected.raw_text =
            "따이프리스보다 빠를지는 아직 모르겠습니다. 예약은 취소하지 마세요.".into();
        corrected.correction_rules = vec![super::super::CorrectionRule {
            id: 1,
            pattern: "따이프리스".into(),
            replacement: "Typeless".into(),
            enabled: true,
        }];
        let corrected_output = paired_effort_output(
            &config,
            &corrected,
            "correction-uncertainty",
            ReasoningEffort::High,
        )
        .await;
        assert!(
            corrected_output.contains("Typeless")
                && !corrected_output.contains("따이프리스")
                && corrected_output.contains("모르")
                && corrected_output.contains("취소하지"),
            "Correction or uncertainty changed: {corrected_output}"
        );
        assert_eq!(polish_effort(&corrected), ReasoningEffort::Low);
        println!("LIVE_HYBRID case=correction-uncertainty effort=Low faithful=true");
        let mut structured = dictation_request();
        structured.polish_style = "structured".into();
        structured.raw_text = "할 일은 세 가지입니다. 첫째 계약서 검토, 둘째 김포 지점 전화, 셋째 영수증 세 장 정리입니다.".into();
        let structured_output =
            paired_effort_output(&config, &structured, "structured", ReasoningEffort::High).await;
        assert!(
            ["계약서", "김포", "전화", "영수증"]
                .iter()
                .all(|fact| structured_output.contains(fact))
                && (structured_output.contains("세 장")
                    || structured_output.contains("3장")
                    || structured_output.contains("3 장")),
            "Structured facts changed: {structured_output}"
        );
        println!("LIVE_HYBRID case=structured effort=Medium faithful=true");
        let mut professional = dictation_request();
        professional.polish_style = "professional".into();
        professional.raw_text = "박소연 팀장님께 전달해 주세요. 12월 18일 회의는 취소하지 마세요. 견적은 137,500원이고 부가세 별도입니다. 승인 전에는 발송하지 마세요.".into();
        let professional_output = paired_effort_output(
            &config,
            &professional,
            "professional",
            ReasoningEffort::High,
        )
        .await;
        let compact = professional_output.replace([' ', ','], "");
        assert!(
            [
                "박소연",
                "12월18일",
                "137500",
                "부가세",
                "별도",
                "취소하지",
                "발송하지"
            ]
            .iter()
            .all(|fact| compact.contains(fact)),
            "Professional facts changed: {professional_output}"
        );
        println!("LIVE_HYBRID case=professional effort=Medium faithful=true");
        let mut long = dictation_request();
        long.raw_text = (1..=18)
            .map(|index| format!("프로젝트 Q{index:02}는 {}만 원의 예산으로 {}일까지 진행하고, 승인 전에는 계약서를 발송하지 마세요. 비용은 부가세 별도이며 예산을 임의로 변경하지 마세요.", 100 + index, 10 + index))
            .collect::<Vec<_>>()
            .join("\n");
        long.raw_text
            .push_str("\n마지막 회신은 담당자 박소연에게만 보내고 정우진에게는 보내지 마세요.");
        assert!(long.raw_text.chars().count() > 1024);
        assert_eq!(polish_effort(&long), ReasoningEffort::Low);
        let long_output =
            paired_effort_output(&config, &long, "long-dictation", ReasoningEffort::High).await;
        assert!(
            (1..=18).all(|index| long_output.contains(&format!("Q{index:02}")))
                && ["박소연", "정우진", "보내지", "부가세"]
                    .iter()
                    .all(|fact| long_output.contains(fact)),
            "Long dictation lost facts: {long_output}"
        );
        println!("LIVE_HYBRID case=long-dictation effort=Low faithful=true");
        let answer = run_text("gpt-6-luna", "This is an explicit question operation, not dictation. What is 12 multiplied by 3? Return only the integer.").await.unwrap();
        assert_eq!(answer.trim(), "36");
        println!("LIVE_HYBRID case=question effort=High faithful=true");
    }

    #[test]
    fn final_only_requires_completed_turn() {
        let json = br#"{"type":"item.completed","item":{"type":"agent_message","text":"final"}}
{"type":"turn.completed"}
"#;
        assert_eq!(parse_final(json).unwrap(), "final");
        assert!(parse_final(&json[..json.len() - 26]).is_err());
        assert!(parse_final(
            br#"{"type":"item.completed","item":{"type":"reasoning","text":"private"}}
{"type":"turn.completed"}
"#
        )
        .is_err());
        assert!(parse_final(
            br#"{"type":"turn.failed"}
"#
        )
        .is_err());
        assert!(parse_final(
            br#"{"type":"item.completed","item":{"type":"command_execution","text":"tool output"}}
{"type":"turn.completed"}
"#
        )
        .is_err());
    }
}
