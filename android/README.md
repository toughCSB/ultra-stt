# Ultra STT for Android

[한국어 홈](../README.md) · [English](../README_en.md) · [简体中文](../README_zh.md) · [변경 이력](../CHANGELOG.md) · [빌드](#빌드)

쓰던 키보드를 그대로 두고, 입력창 옆의 작은 마이크로 받아씁니다. 삼성 키보드나 Gboard를 교체할 필요가 없습니다.

**소스 버전 `1.1.80-android.18`** · Android 9 이상 · `com.ultrastt.androidvoice`

[기존 프리뷰 APK](https://github.com/toughCSB/ultra-stt/releases/tag/v1.1.73-personal.1)는 `1.1.73-android.14`입니다. Google 키를 앱에서 등록하려면 아래의 빌드 안내를 따라 현재 소스로 만든 APK를 사용하세요.

## 처음 설정하기

1. 앱을 열고 마이크 권한을 허용합니다. Android 설정의 **접근성 → 설치된 앱 → Ultra STT 작은 음성 버튼**을 켭니다. 접근성은 사용 중인 입력칸을 찾아 버튼을 표시하고, 그 위치에 글을 넣는 데 쓰입니다.
2. **엔진 선택 → 온라인 직접 연결**을 엽니다. 새로 설치하면 직접 연결로 시작하고, 업데이트하면 기존 연결과 저장한 키를 유지합니다.
3. **Google Gemini API 키**에 [본인의 키](https://aistudio.google.com/apikey)를 입력하고 **API 키 저장**을 누릅니다. 초고속이 켜집니다. 저장한 값은 다시 표시하지 않습니다. 바꾸거나 삭제할 때만 **API 키 수정**을 엽니다.
4. **Google 연결 테스트**를 누르세요. 음성을 보내지 않고 Gemini Live 세션을 열 수 있는지 확인합니다. ‘저장 완료’는 기기에 보관했다는 뜻이며 연결 테스트로 남은 사용량이나 음성 품질까지 확인할 수는 없습니다.
5. **바로 테스트** 입력칸을 누르고 마이크를 한 번 탭합니다. 한 문장을 말하고 중앙 녹음창의 **녹음 종료**를 누르세요. 문장이 들어오는지 확인한 뒤 다른 앱에서 사용하세요.

## 마이크 조작

| 탭해서 녹음 | 길게 눌러 메뉴 열기 | 원하는 모드에서 놓기 |
| :---: | :---: | :---: |
| <img src="../docs/images/android-idle-mic.png" width="210" alt="키보드 위에 뜬 작은 마이크"> | <img src="../docs/images/android-radial-modes.png" width="210" alt="마이크를 중심으로 펼쳐진 모드 아이콘"> | <img src="../docs/images/android-mode-drag.png" width="210" alt="손가락을 옮긴 위치의 모드 강조 표시"> |

*2026년 10월 Galaxy Z Fold7에서 촬영한 조작 예시입니다. 현재 버전에서는 버튼 크기와 위치가 달라졌으며 Gemini에서는 초고속과 이번 한 번만 쓸 네 가지 스타일을 제공합니다.*

| 하려는 일 | 조작 |
| --- | --- |
| 마이크가 보내기 버튼을 가릴 때 | 마이크를 누른 직후 기다리지 말고 원하는 곳으로 끕니다. |
| 원문에 가깝게 인식한 뒤 다듬기 | 녹음 전에 마이크를 길게 누릅니다. 진동 뒤 반원 메뉴에서 원하는 스타일로 밀어 놓으세요. |
| 녹음 도중 마음이 바뀌었을 때 | 녹음창에서 **최소 · 깔끔하게 · 구조화 · 전문적으로** 중 하나를 고릅니다. 진행 중인 전사문을 이어서 다듬습니다. |
| 다음 문장도 빠르게 입력하기 | 별도 전환은 필요 없습니다. 이번 한 번의 다듬기가 끝나면 초고속으로 돌아갑니다. |
| 입력이 누락됐을 때 | 녹음창이나 앱 설정에서 마지막 미입력 문장을 복사하세요. 닫거나 앱 프로세스가 종료되면 사라집니다. |

한 번에 최대 **10분**까지 녹음합니다. 초고속에서는 30초 동안 말이 없으면 녹음을 마치고 입력합니다. 연결이 끊기면 자동으로 다시 연결해 확정되지 않은 부분만 다시 보냅니다. 처리 중 다른 창으로 바꾸거나 입력 내용을 수정하면 원래 커서를 확인할 수 없어 삽입을 중단할 수 있습니다. 취소하면 이후 전송을 멈춥니다. 이미 전송한 음성은 회수할 수 없습니다.

## 내게 필요한 연결은 무엇인가요?

| 선택 | 필요한 것 | 처리 경로 |
| --- | --- | --- |
| 초고속 | Google 키 | 말하는 동안 Gemini Transcribe Live 1로 음성을 보내고 마지막 문장만 입력 |
| 초고속에 스타일 추가 | Google 키 + OpenAI 키 | Gemini가 음성을 한 번 인식하고 OpenAI에 전사문을 보내 GPT-6 Luna로 정리 |
| OpenAI 직접 연결 | OpenAI 키를 저장하고 초고속 끄기 | 종료 후 음성을 GPT Transcribe로 전송하고, 다듬기가 켜져 있으면 GPT-6 Luna 사용 |
| 개인 PC 연결 | 실행 중인 개인 서버와 연결 설정 | 녹음한 음성과 선택한 모드를 HTTPS로 서버에 보내 처리 |

온라인 직접 연결은 PC나 Tailscale 없이 Wi-Fi와 모바일 데이터에서 사용할 수 있습니다. 개인 PC 연결 정보와 직접 연결용 키는 별도로 관리됩니다. 설정의 **이 기기의 OpenAI API 사용량**은 이 휴대폰에서 관측한 OpenAI 요청만 집계합니다. Google 사용료와 PC에서 발생한 비용은 각 계정에서 확인하세요.

## 버튼이 보이지 않거나 글이 들어가지 않을 때

| 증상 | 먼저 확인할 것 |
| --- | --- |
| 모든 앱에서 버튼이 사라짐 | 마이크 권한과 접근성 서비스를 확인한 뒤 앱의 ‘바로 테스트’에서 다시 시도합니다. 비밀번호·인증 키 입력칸에는 마이크를 띄우지 않습니다. |
| Gemini 앱 | 하단 작성 칸을 누르세요. 키보드가 접혀도 창, 입력칸, 내용, 커서가 유지돼야 합니다. 입력 대상인 Gemini 앱은 음성 엔진 선택과 무관합니다. |
| Herdr 터미널 | 키보드 아이콘을 먼저 누르세요. 일반 편집칸이 없는 터미널은 Android 13 이상에서 해당 창의 키보드 연결이 유지돼야 합니다. 줄바꿈과 제어 문자는 공백으로 바꾸며 명령 실행은 사용자가 직접 합니다. |
| Hermes 앱 | 키보드를 접으면 입력칸도 닫힐 수 있어 녹음 중 키보드를 열어 둡니다. |
| 연결은 성공했는데 커서에 글이 없음 | 원래의 편집칸에 커서가 있는지 확인합니다. 특수 편집기에서 접근성 입력을 제공하지 않으면 자동 입력이 제한됩니다. 미입력 문장은 앱을 닫기 전에 복사하세요. |

Galaxy Z Fold7에서 Gemini·Herdr·Hermes에 실제로 문장이 입력되는 것을 확인했습니다. 이 세 앱의 당시 확인 경로는 OpenAI 직접 연결이었습니다. Gemini 초고속은 ‘바로 테스트’에서 기본 입력, ‘깔끔하게’, 다음 녹음의 자동 복귀를 확인했습니다. 다른 기종·편집기 또는 모든 조합의 호환성을 보장하지 않습니다.

## 권한과 보관

- [접근성 서비스](app/src/main/java/com/ultrastt/androidvoice/VoiceAccessibilityService.java)가 활성 입력창을 확인하고 접근성 오버레이를 표시합니다. Android 13 이상에서는 접근성 입력 연결의 `commitText`를 우선 사용합니다. 대체 경로는 커서와 기존 내용을 확인할 수 있을 때만 `ACTION_SET_TEXT`로 앞뒤 내용을 보존합니다.
- [녹음창](app/src/main/java/com/ultrastt/androidvoice/RecordingActivity.java)은 사용자 조작으로 열립니다. 마이크 입력은 16 kHz 모노 PCM16입니다. 앱은 현재 편집칸의 내용을 기기에서 잠시 비교합니다. 화면 이력이나 기존 입력 내용을 전사 서버로 보내지 않습니다.
- 음성과 전사 내역을 휴대폰에 기록으로 쌓지 않습니다. 입력하지 못한 마지막 문장만 메모리에 잠시 남습니다. API 키와 개인 서버 인증 정보는 Android Keystore가 관리하는 키로 암호화해 앱 전용 설정에 보관합니다. 키를 APK에 넣지 마세요.

<details>
<summary><strong>기존 개인 PC 서버에 연결하는 경우</strong></summary>

휴대폰과 서버를 같은 Tailscale 네트워크에 연결합니다. 휴대폰의 앱 제외 목록에서 Ultra STT가 제외되지 않았는지 확인합니다. 앱 전용 IP가 등록된 경우 시스템 DNS 변경은 필요 없습니다.

[개인용 페어링 도구](../scripts/pair-android.ps1)는 준비된 서버와 승인된 SM-F966N 디버그 설치를 위한 것입니다. 기존 서버의 주소와 인증 정보를 기기 앱 전용 저장소로 전달합니다. 서버의 Tailscale IP가 바뀌면 연결 정보를 갱신하세요. 앱은 등록한 호스트만 지정된 IP로 연결하며 HTTPS 인증서·호스트 이름·Bearer 인증 검사를 유지합니다.

**PC 서버 연결 확인**은 실제 음성 없이 서버의 인증과 예상 응답을 확인합니다. Android 무선 디버깅은 개발용입니다. 모바일 데이터로 받아쓸 때 무선 디버깅을 켤 필요는 없습니다.

</details>

## 빌드

JDK 21, Android SDK 36, Build Tools 36.0.0, Gradle 8.14.3을 준비합니다. 프로젝트는 Android Gradle Plugin 8.13.0과 OkHttp 5.4.0을 사용합니다. Android SDK의 최소 버전은 28, 대상 버전은 36입니다.

Windows에서는 [빌드 스크립트](../scripts/build-android.ps1)에 아래 구조의 도구 폴더를 지정합니다. 이 스크립트는 도구가 설치되어 있는지 확인하며, 첫 빌드에서 이 앱 전용 디버그 서명 키를 생성합니다.

```text
android-tools/
  jdk-21.../
  sdk/platforms/android-36/
  sdk/build-tools/36.0.0/
  gradle-cache/wrapper/dists/gradle-8.14.3-all/.../bin/gradle.bat
```

저장소 루트에서 실행하세요. 필요한 의존성이 모두 캐시에 있으면 `-Offline`을 추가할 수 있습니다.

```powershell
pwsh -NoProfile -File scripts/build-android.ps1 -ToolRoot 'D:\android-tools'
```

- **검사**는 `:app:voiceTests`, `:app:assembleDebug`, `:app:lintDebug`, APK 서명 검증 순입니다.
- **산출물**은 `output/android/Ultra-STT-1.1.80-android.18-debug.apk`입니다. 이 파일은 개인 테스트용 디버그 서명본입니다.
- **기존 앱 업데이트**에는 같은 서명 키가 필요합니다. `android/.local/debug.keystore`를 외부에 공유하거나 저장소에 올리지 마세요. 다른 서명으로 빌드한 APK는 기존 설치 위에 업데이트할 수 없습니다.

### 개발자용 검사 자료

[키 관리 화면](app/src/androidTest/java/com/ultrastt/androidvoice/ApiKeyPanelChecks.java) · [입력창 동작](app/src/androidTest/java/com/ultrastt/androidvoice/EditorChecks.java) · [서버 연결](app/src/androidTest/java/com/ultrastt/androidvoice/NetworkChecks.java) · [별도 QA 앱](qa/)

`-IncludeDeviceTests`로 테스트용 APK를 추가 빌드할 수 있습니다. 실기기 검사는 제품 앱 빌드와 별개입니다. 인증 설정 화면은 `FLAG_SECURE`로 보호합니다.

이전 구현 배경은 [위젯 입력창 감지](../docs/2026-10-03-android-widget-entry.md), [녹음창](../docs/2026-10-03-android-recording-panel.md), [키보드 자동 숨김](../docs/2026-10-03-android-keyboard-hide.md), [버튼 위치와 드래그](../docs/2026-10-29-engine-cards-and-mobile-drag.md)에서 확인할 수 있습니다.
