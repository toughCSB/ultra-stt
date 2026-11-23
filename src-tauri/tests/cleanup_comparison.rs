//! Six synthetic model jobs through the product CodexProvider.
//! Ignored and approval-gated: ordinary cargo test never runs these jobs.

use std::env;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use opentypeless_lib::app_detector::types::ContextProfile;
use opentypeless_lib::llm::codex::CodexProvider;
use opentypeless_lib::llm::{LlmConfig, LlmProvider, PolishRequest};
use opentypeless_lib::voice_intent::{VoiceIntent, VoiceIntentKind, VoiceOutputPlacement};
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    id: String,
    text: String,
}

fn request(text: &str, style: &str) -> PolishRequest {
    PolishRequest {
        raw_text: text.to_owned(),
        context: ContextProfile::general_native().summary(),
        dictionary: vec![],
        correction_rules: vec![],
        polish_style: style.to_owned(),
        mapped_scene_prompt: String::new(),
        active_scene_prompt: String::new(),
        polish_custom_prompt: String::new(),
        translate_enabled: false,
        target_lang: "en".into(),
        selected_text: None,
        operation_id: None,
        voice_intent: VoiceIntent::from_parts(
            VoiceIntentKind::DictateInsert,
            VoiceOutputPlacement::InsertAtCursor,
            1.0,
            None,
            None,
            None,
            None,
        )
        .expect("valid dictation intent"),
    }
}

#[tokio::test]
#[ignore = "six approved ChatGPT subscription model jobs; explicit QA gate required"]
async fn compare_original_and_minimal_on_same_synthetic_texts() {
    assert!(
        matches!(env::var("ULTRA_CLEANUP_APPROVAL"), Ok(value) if value == "6_SYNTHETIC_CALLS_APPROVED"),
        "stop: explicit user approval and ULTRA_CLEANUP_APPROVAL gate required"
    );
    let root = PathBuf::from(env::var_os("ULTRA_STT_ROOT").expect("app root required"));
    assert!(root.is_absolute());
    assert_eq!(
        std::fs::read_to_string(root.join("runtime/codex-profile"))
            .expect("read app profile selection")
            .trim(),
        "isolated",
        "shared Codex profile is not allowed"
    );
    assert!(root
        .join("runtime/codex-app-home/model-instructions.md")
        .is_file());
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let output = env::temp_dir().join(format!(
        "ultra-cleanup-{}-{stamp}.jsonl",
        std::process::id()
    ));
    let cases: Vec<Case> = serde_json::from_str(include_str!(
        "../../scripts/qa/korean-cleanup/model_cases.json"
    ))
    .expect("reviewed synthetic fixtures");
    assert_eq!(cases.len(), 3);
    assert_eq!(
        cases
            .iter()
            .map(|case| case.id.as_str())
            .collect::<Vec<_>>(),
        ["amount_negation", "quote_mixed_emphasis", "long_tail"]
    );
    assert!(cases
        .iter()
        .all(|case| !case.text.is_empty() && case.text.chars().count() < 3000));
    assert!(
        cases[2].text.chars().count() > 1024,
        "long-tail fixture must exercise a long input"
    );

    // Reserve a fresh result file before any model call. Partial JSONL survives a later error.
    let mut result = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&output)
        .expect("result path must be unused and writable");
    println!("MODEL_COMPARISON result={}", output.display());
    let provider = CodexProvider;
    let config = LlmConfig {
        provider: "codex".into(),
        model: "gpt-6-luna".into(),
        ..LlmConfig::default()
    };
    let mut attempts = 0;
    let mut successes = 0;
    for case in &cases {
        for style in ["original", "minimal"] {
            let req = request(&case.text, style);
            let started = Instant::now();
            // Each distinct product job is submitted once, with no QA-level retry.
            let response = provider.polish(&config, &req, None).await;
            attempts += 1;
            let row = match response {
                Ok(response) => {
                    successes += 1;
                    serde_json::json!({
                        "case": case.id.as_str(),
                        "style": style,
                        "model": config.model.as_str(),
                        "status": "success",
                        "elapsed_ms": started.elapsed().as_millis(),
                        "equals_raw": response.polished_text == case.text,
                        "output": response.polished_text,
                        "quality_verdict": "manual_review_required"
                    })
                }
                Err(_) => serde_json::json!({
                    "case": case.id.as_str(),
                    "style": style,
                    "model": config.model.as_str(),
                    "status": "failed",
                    "elapsed_ms": started.elapsed().as_millis(),
                    "quality_verdict": "not_measured"
                }),
            };
            writeln!(result, "{row}").expect("write result");
            result.flush().expect("flush result");
            println!(
                "MODEL_COMPARISON case={} style={} attempt={attempts}/6 success={successes} result_written=true",
                case.id, style
            );
        }
    }
    assert_eq!(attempts, 6);
    println!("MODEL_COMPARISON completed attempts={attempts} successes={successes}");
}
