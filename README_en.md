<h1 align="center"><img src="src/assets/brand/title-lockup.png" width="380" alt="Ultra STT · Voice Keyboard"></h1>

<p align="center">
  <strong>Dictate into the app you’re already using.</strong><br>
  Windows · macOS · Android
</p>

<p align="center">
  <a href="README.md">한국어</a> · <strong>English</strong> · <a href="README_zh.md">简体中文</a> ·
  <a href="android/README.md">Android guide (한국어)</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="https://github.com/toughCSB/ultra-stt/releases">Downloads</a>
</p>

<p align="center">
  <img src="docs/images/1.1.80/smart-en.png" width="584" alt="Green Quick recorder showing a waveform, a timer and four optional writing styles">
</p>

For a short reply, just speak and stop. For meeting notes, tap **Structured** while you’re talking. Ultra STT organizes that recording and switches back to Quick for the next one.

> **Current source** is desktop `1.1.80` and Android `1.1.80-android.18`. The [downloadable preview](https://github.com/toughCSB/ultra-stt/releases/tag/v1.1.73-personal.1) ships desktop `1.1.73` and Android `.14`. [Build from source](#build-from-source) for the Gemini Quick workflow shown here.

## Your first dictation

1. **Choose an engine.** Fresh desktop profiles start with OpenAI direct. Go to **Settings → Choose Engine** and save your choice. On a computer with a Google key configured, select **Gemini Live** to make Quick the primary action. Upgrades keep existing settings.
2. **Check the connection.** Allow microphone access and, on Mac, Accessibility. Saving a key confirms local storage. Run the speech connection test to check access to the service. You can test microphone levels on the same screen.
3. **Try a blank note.** Place the cursor and use the shortcut shown in **Settings → General**. In toggle mode, press it again to finish. In hold mode, release it. Press `Esc` to cancel. Standard profiles use `Ctrl+/` on Windows and `Fn` on Mac. The screenshots show a custom `Shift+↑` binding.
4. **Keep the shortcut available.** Closing to the tray hides the window while shortcuts stay active. Enable launch at startup to start in the Windows tray at sign-in. On macOS, reopen the window from the menu bar.

| [Home · choose a style for one recording](docs/images/1.1.80/home-en.png) | [Choose Engine · test the connection and mic](docs/images/1.1.80/engine-en.png) |
| :---: | :---: |
| ![Home with four styles, silence timeout and the 14-day activity chart](docs/images/1.1.80/home-en.png) | ![Gemini, OpenAI and local options with connection, microphone and usage controls](docs/images/1.1.80/engine-en.png) |

## When to choose a style

**Gemini Live** streams audio to Google while you speak. Quick transcribes your words as spoken and inserts the final text once when you stop. If the connection drops, the app reconnects and resends only the unconfirmed audio. Interim revisions stay out of your document. The recording goes through one transcription pass, with no second upload to GPT Transcribe.

<p align="center">
  <img src="docs/images/1.1.80/style-en.png" width="584" alt="Blue High quality recorder with Clean selected for the current recording">
</p>

| Style | What it does | Useful for |
| --- | --- | --- |
| **Minimal** | Keeps your phrasing and word order close to the original | Short replies, personal notes |
| **Clean** | Removes filler and repetition for readability | Team messages |
| **Structured** | Groups related points and separates action items | Meeting notes, checklists |
| **Professional** | Revises phrasing for a more formal tone | Customer emails, reports |

- **Before recording**, choose a style on Home for a verbatim-first transcript, then a rewrite. The desktop High quality shortcut also starts on the verbatim path.
- **During recording**, choose a style to polish the transcript already in progress. The app reuses that text. If the original wording matters, choose the style before speaking.
- **Next time**, the primary Gemini shortcut starts in Quick again. For other engines, the two shortcuts retain their regular dictation and live typing roles.

## Android

**Keep your keyboard.** Grant microphone access and enable the Ultra STT accessibility service. A floating mic appears beside supported editors. Drag immediately to move it, or hold still until it vibrates to choose a style.

| ① Focus the editor | ② Hold the mic | ③ Slide to a style and release |
| :---: | :---: | :---: |
| <img src="docs/images/android-idle-mic.png" width="210" alt="Floating microphone near an active input field"> | <img src="docs/images/android-radial-modes.png" width="210" alt="Radial menu above the microphone"> | <img src="docs/images/android-mode-drag.png" width="210" alt="Highlighted style under the drag gesture"> |

*Gesture examples captured on a Galaxy Z Fold7 in October 2026. The current build changes the mic size, placement and Gemini menu choices.*

1. Under **엔진 선택 → 온라인 직접 연결 → Google Gemini API 키**, save your own key and tap **Google 연결 테스트**. Quick works with the Google key alone, independently of a PC.
2. Tap the mic to start and stop from the recording panel. Add an OpenAI key for the four optional styles. You can also choose a style while recording.
3. In the Gemini app, tap the composer. In Herdr, open the keyboard first. Ultra STT keeps the keyboard visible in Hermes so the editor stays open.

[Android permissions, key management, troubleshooting and APK builds (Korean) →](android/README.md)

## Find a recording or recover a missed insertion

The **14 bars on Home** count entries in the loaded history by day. Select a bar to open that date, or search History for words you remember.

![Searchable dictation history grouped by date, shown with example notes](docs/images/1.1.80/history-en.png)

**If the text didn’t reach the cursor**, open **Input recovery**. Changing windows or losing the original editor can stop automatic insertion. Check for a partially inserted sentence before pasting a recovered copy.

- **Finished text** can be copied to the intended editor. Desktop keeps up to 20 missed insertions in memory until the app exits. Android keeps the most recent one.
- **Failed transcription** can be retried on desktop if the recording is still available. Recovery uses the current speech engine and returns the transcript without polishing or typing it. An online retry can incur another charge.

<details>
<summary><strong>See Input recovery and audio retention controls</strong></summary>

![Successful audio retention options, transcribe again, and copy or dismiss a missed insertion](docs/images/1.1.80/recovery-en.png)

Successful recordings default to the **latest 20 for up to 24 hours**. Choose five for one hour or disable successful audio retention. The shared limit is 20 recordings and 512 MB, with failed recordings given priority. Cancelled audio is deleted. Cleanup of files that expire while the app is closed resumes on launch.

</details>

## Engines and data flow

| Speech engine | Where the audio goes | What you need |
| --- | --- | --- |
| **Gemini Transcribe Live 1** | Streams to Google during recording | Google key. Quick skips the extra rewrite unless you choose a style. |
| **GPT Transcribe** | Uploads to OpenAI after recording | OpenAI API key. Text polishing is optional. |
| **Existing engine** | Your configured local or remote server | The prepared local profile uses Cohere Transcribe 2 2B on CPU for Korean dictation and a separate Whisper path for live typing. Supply the runtime and models separately. |

- **Desktop polishing** supports GPT-6 Luna, GPT-6.1 Sol and Terra, plus Haiku and Sonnet 5.5 through an authenticated Claude Code CLI. GPT models use the OpenAI API on online profiles and Codex CLI on the existing profile. The Grok 4.7 option is disabled.
- **For on-device processing**, check that your speech server runs on this computer and turn off online polishing. Cancelling a Gemini recording stops further transmission. It cannot recall audio already sent.
- **Usage and cost** appear under Choose Engine. The estimate uses activity observed on this device and known rates. It excludes CLI subscriptions. Android counts OpenAI usage only. Check provider statements for actual charges.

<details>
<summary><strong>Missing Gemini on desktop? Check how this build reads keys</strong></summary>

Desktop looks for a Google credential provisioned on the computer. The OpenAI field accepts an OpenAI key only. Check the saved engine card for the active route. The fixed sidebar label does not track the current provider.

- Windows reads the existing generic credential target `CSBJarvis.Google.Gemini` in Credential Manager.
- macOS reads `private-credentials/google-gemini.key` under the app data folder. This build stores Google and OpenAI keys in **plaintext files** outside Keychain. It checks ownership and permissions on the directory (`0700`) and files (`0600`) and restricts links and sharing.
- Android lets you change or delete keys in the app. It encrypts them using keys managed by Android Keystore. Installers contain no personal credentials.

</details>

## Build from source

The desktop app uses **Tauri 2, Rust, React and TypeScript**. Use Node.js 20.19+ on the 20.x line or 22.12+, and stable Rust 1.87+. Windows needs Visual Studio C++ Build Tools and WebView2. macOS needs Xcode Command Line Tools.

```sh
git clone https://github.com/toughCSB/ultra-stt.git
cd ultra-stt
npm ci
npm run tauri dev
```

After closing the development app, run `npm run tauri build` to package it. The default bundle directory is `src-tauri/target/release/bundle/`. The Python speech server and model files are separate.

| Task | Command or source |
| --- | --- |
| Check formatting, types, lint, tests, frontend build and dependencies | `npm run verify` |
| Enable the repository’s pre-push check | `npm run hooks:install` |
| Build the Android APK | [Windows build script](scripts/build-android.ps1) · [Tool layout (Korean)](android/README.md#빌드) |
| Explore the implementation | [Engine routing](src-tauri/src/engine_profile.rs) · [Gemini](src-tauri/src/stt/gemini_live.rs) · [Local speech](local_stt/) · [Dictation pipeline](src-tauri/src/pipeline.rs) |

Desktop screenshots use the 1.1.80 UI with sample text and simulated recording events. They contain no personal recordings, history or live connection test results.

Built on [OpenTypeless](https://github.com/tover0314-w/opentypeless). [MIT license](LICENSE) · [Changelog](CHANGELOG.md) · [Report an issue](https://github.com/toughCSB/ultra-stt/issues)
