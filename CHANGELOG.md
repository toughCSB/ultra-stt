# Ultra STT · Changelog / 변경 이력

[한국어](README.md) · [English](README_en.md) · [简体中文](README_zh.md) · [Android](android/README.md) · [Published builds / 배포 파일](https://github.com/toughCSB/ultra-stt/releases)

Versions below describe source changes. Only the downloads page lists published packages.

아래 버전은 소스의 변경 기준입니다. 설치 파일이 배포된 버전은 다운로드 페이지에서 확인하세요.

## Unreleased / 배포 전 · Desktop · Android 1.1.80-android.19

- **Long Quick dictations.** Google ended a take by itself after about 3 min 40 s, which failed the whole recording. Audio is now confirmed at pauses about every 30 seconds, and a dropped or expiring connection resends only what is not confirmed yet.
- **Nothing is edited away.** Quick now transcribes verbatim. SMART treated dictated phrases such as "delete that" as commands and removed sentences.
- **Automatic stop.** A quiet microphone no longer ends a recording while speech is being recognized.
- **Recovery.** Long saved recordings are resent at a speed Google accepts.
- **Android.** The same Quick mode as on the desktop: verbatim, reconnecting, up to 10 minutes instead of 120 seconds, automatic stop after 30 seconds of silence. The screen stays on while recording.

약 3분 40초가 넘는 초고속 녹음이 통째로 실패하던 문제와, "삭제해 주세요" 같은 말을 편집 명령으로 받아들여 문장이 사라지던 문제를 고쳤습니다. 마이크 소리가 작아도 말하는 중에는 자동 종료하지 않으며, 긴 녹음도 복구함에서 다시 전사할 수 있습니다. Android도 같은 방식으로 바꾸고 녹음 제한을 120초에서 10분으로 늘렸으며, 녹음 중에는 화면을 켜 둡니다.

## 2026-12-22 · Desktop 1.1.80 · Android 1.1.80-android.18

### Quick dictation / 초고속 받아쓰기

- **Gemini Transcribe Live 1.** The primary Gemini shortcut streams audio during recording and inserts one final SMART transcript. The other desktop shortcut starts high-quality dictation. Existing bindings stay in place.
- **Four optional styles.** Minimal, Clean, Structured and Professional apply to one recording. Choosing before capture requests verbatim transcription. Choosing during capture reuses the SMART text. Neither path needs a second speech engine.

Gemini를 선택하면 기본 단축키는 초고속, 보조 단축키는 고품질로 동작합니다. 기존 단축키 값은 유지합니다. 홈과 녹음창에서 **최소 · 깔끔하게 · 구조화 · 전문적으로**를 고르면 이번 한 번만 다듬습니다. 녹음 전에는 원문 우선으로 인식하고 녹음 도중에는 진행 중인 결과를 재사용합니다. 다음 녹음은 초고속으로 돌아갑니다.

### Android

- **Personal keys.** Save, check, change or remove the Google key in the app. Quick needs only Google. Optional text polishing uses OpenAI.
- **Editor handling.** Improved input detection in Gemini, Herdr and Hermes. An immediate drag moves the floating mic. Holding still opens the radial menu.

앱에서 직접 Google 키를 등록하고 음성을 보내지 않고도 연결을 확인할 수 있습니다. Gemini 작성 칸과 Herdr 터미널의 입력 대상 확인을 개선했고, Hermes에서는 키보드가 접히며 입력칸이 닫히는 문제를 줄였습니다. [Android 사용법](android/README.md)

### Desktop and local speech / 데스크톱과 로컬 인식

- The prepared local profile separates Korean batch transcription on Cohere Transcribe 2 from the Whisper live worker. The local live endpoint remains available. On Windows, a brief failure to query the original editor no longer has to block insertion for the rest of the recording.
- Frontend dependency updates address eight audit findings.

로컬 한국어 일반 받아쓰기는 Cohere Transcribe 2의 CPU 경로로, 바로입력은 기존 Whisper 작업으로 나눴습니다. Windows에서 처음 입력창을 확인할 때 일시적으로 조회에 실패하면 원래 대상을 다시 확인하도록 보완했습니다. 프런트엔드 보안 패치도 반영했습니다.

## 2026-11-23 · Desktop 1.1.77–1.1.78

- **1.1.78** · Fresh profiles default to OpenAI direct. Upgrades keep the existing engine. Leaving the shortcut editor restores the binding. The app retries registration after temporary conflicts clear.
- **1.1.77** · Added a three-second microphone signal check and improved clipboard restoration for supported image, formatted text and file types. A newer user copy takes precedence.

새 설치는 OpenAI 직접 연결로 시작하며 업데이트 시에는 기존 선택을 보존합니다. 단축키 설정을 마치거나 일시적인 단축키 충돌이 풀리면 등록을 복구합니다. 마이크 진단은 소리의 유무를 확인하며 테스트 음성을 서버로 보내지 않습니다. 붙여넣는 동안 새로 복사한 내용은 덮어쓰지 않습니다.

## 2026-11-17–18 · Desktop 1.1.74–1.1.76 · Android usage

- **1.1.76** · macOS OpenAI direct reads an app-local plaintext credential with owner-only permissions. Existing Keychain items are neither removed nor automatically migrated.
- **1.1.75** · Restored foreground activation from the menu bar and reopening from the Dock. Added device-level usage estimates and optional retention of successful desktop recordings.
- **1.1.74** · Fixed a Mac crash when the active window was unavailable. Closing the window keeps the menu bar and shortcuts available. Improved Codex discovery for user-installed npm binaries.

Mac에서 활성 창 정보가 없을 때 발생하던 충돌과 가려진 창을 아이콘으로 열지 못하던 문제를 수정했습니다. 닫기는 창만 숨기고 종료 메뉴는 유지합니다. OpenAI 키는 전용 폴더(`0700`)의 평문 파일(`0600`)로 분리했습니다. 기존 키체인 값은 삭제하거나 자동으로 옮기지 않습니다.

PC와 Android의 사용량 화면은 해당 기기의 추정치를 보여 줍니다. 단가를 모르는 요청을 무료로 계산하지 않으며 초기화는 이 집계만 지웁니다. PC의 **입력 복구 → 원본 음성 복구**에서 성공 원음 보관을 최근 20건·최대 24시간, 5건·1시간, 보관 안 함 중 선택합니다. 실패 녹음은 먼저 보존하고 취소한 원음은 삭제합니다.

## October 2026 / 2026년 10월

| Version | What changed | 주요 변경 |
| --- | --- | --- |
| [1.1.73 · Android .14](https://github.com/toughCSB/ultra-stt/releases/tag/v1.1.73-personal.1) | OpenAI direct, desktop model selection, key status and connection tests | [엔진과 다듬기 모델 선택](docs/2026-10-29-model-selection-and-key-status.md), [모바일 버튼 이동 개선](docs/2026-10-29-engine-cards-and-mobile-drag.md) |
| [1.1.70](docs/2026-10-20-polish-reasoning-effort.md) | Adjusted effort by polishing task | 다듬기 유형에 따라 추론 강도 조정 |
| [1.1.67–1.1.69](docs/2026-10-18-capsule-argon-approved.md) | Active-window display, larger controls and distinct recorder colors | 활성 창이 있는 모니터에 표시, 녹음창 디자인과 모드 조작 개선 |
| [1.1.66](docs/2026-10-18-recording-hotkeys-capsule.md) | Long recordings, single-key shortcuts and recorder positioning | 긴 녹음 보호와 단독키 설정 보완 |
| [1.1.65](docs/2026-10-13-live-crosscheck.md) | Live typing alongside standard dictation | 일반 받아쓰기와 별도로 바로입력 추가 |
| [1.1.64 · Android .11](docs/2026-10-11-desktop-update.md) | Recording recovery, tray startup and safer terminal selection | [긴 녹음 복구](docs/2026-10-11-long-recording-diagnosis.md), [로그인 자동 시작](docs/2026-10-06-single-key-startup.md), [터미널 선택 조회](docs/2026-10-06-terminal-selection-safety.md) |
| [1.1.62 · Android .9–.10](docs/releases/v1.1.62-personal.2.md) | Smaller mobile panel, widget entry, draggable mic and desktop overlay fixes | [버튼 위치·크기 조정](docs/2026-10-04-bubble-usability-review.md), [최상단 표시](docs/2026-10-03-capsule-topmost.md), [입력 대상 보호](docs/2026-10-03-input-recovery-target-protection.md) |

---

## OpenTypeless archive / 이전 프로젝트 기록

The following entries predate this Ultra STT history. Their platform and service descriptions apply to those builds.

아래는 기반 프로젝트의 과거 기록입니다. 당시 지원 플랫폼과 서비스는 현재 Ultra STT의 지원 범위와 다릅니다.

## [1.1.48] - 2026-07-08

### Added
- Typeless-style default shortcuts: macOS `Fn`, Windows `Right Alt`, with separate Ask and translate shortcuts.
- Linux keeps conservative defaults: `Ctrl+/` for dictation and `Ctrl+.` for Ask Anything.
- Lightweight Ask Anything flow with capsule recording/thinking states and a compact answer note.
- Selected-text context for Ask and polish, with safe truncation and explicit intent routing.
- Built-in scenes, local custom scenes, scene activation metadata, and import/export.
- Local correction rules alongside the custom dictionary.
- macOS Apple Speech provider and stronger custom Whisper/self-hosted STT diagnostics.
- OS credential vault storage for BYOK STT/LLM secrets where available.
- Output strategy diagnostics, clipboard restore safeguards, and Windows SendInput support.

### Changed
- Simplified Settings while keeping key controls discoverable, including idle capsule visibility in General Advanced.
- Restyled Upgrade to match the quieter jelly-card product UI instead of a heavy marketing layout.
- Refined AI polish styles: Minimal, Clean, Structured, and Professional.
- Ask now starts directly from Try Ask / legacy Ask entrypoints instead of opening an empty window.
- Release notes and README now document the platform-specific shortcut defaults more explicitly.

### Fixed
- Strict Rust Clippy checks now pass.
- Onboarding Skip now continues into the app even if best-effort config persistence fails.
- Improved hotkey registration rollback, collision checks, and status reporting.
- Reduced accidental git noise from local release, screenshot, and debug artifacts.
- Completed i18n key coverage across bundled locale files and removed stale onboarding copy that implied clicking the capsule starts recording.

## [0.1.0] - 2026-02-26

### Added
- Initial open-source release under MIT license
- Global hotkey voice recording with hold-to-record and toggle modes
- Floating capsule widget — always-on-top, draggable, with recording/transcribing/polishing states
- 6 STT providers: Deepgram Nova-3, AssemblyAI, OpenAI Whisper, Groq Whisper, GLM-ASR, SiliconFlow
- 11 LLM providers: OpenAI, DeepSeek, Zhipu, Claude, Gemini, Moonshot, Qwen, Groq, Ollama, OpenRouter, SiliconFlow
- Real-time streaming keyboard output — text appears character-by-character as the LLM generates it
- Clipboard output mode as alternative to keyboard simulation
- Selected text context — highlight text before recording to give the LLM additional context
- Translation mode — speak in one language, output in another (20+ target languages)
- Custom dictionary for domain-specific terms and proper nouns
- Per-app detection — adapts formatting based on the active application
- Local history with full-text search and date grouping
- Dark / light / system theme with smooth transitions
- Onboarding wizard for first-time setup
- System tray with quick actions (show/hide, start recording, quit)
- Auto-start on login
- Optional Cloud (Pro) subscription for managed STT/LLM quota
- BYOK (Bring Your Own Key) mode — fully functional without any cloud dependency
- Cross-platform support: Windows, macOS, Linux
- CI/CD with automated builds for all three platforms
