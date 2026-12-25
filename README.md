<h1 align="center"><img src="src/assets/brand/title-lockup.png" width="380" alt="Ultra STT · Voice Keyboard"></h1>

<p align="center">
  <strong>쓰고 있던 곳에, 말한 문장을 바로 입력하세요.</strong><br>
  Windows · macOS · Android
</p>

<p align="center">
  <strong>한국어</strong> · <a href="README_en.md">English</a> · <a href="README_zh.md">简体中文</a> ·
  <a href="android/README.md">Android 사용법</a> ·
  <a href="CHANGELOG.md">변경 이력</a> ·
  <a href="https://github.com/toughCSB/ultra-stt/releases">다운로드</a>
</p>

<p align="center">
  <img src="docs/images/1.1.80/smart-ko.png" width="584" alt="녹음 시간이 표시된 녹색 초고속 창과 이번에만 쓸 수 있는 네 가지 다듬기 버튼">
</p>

메신저에 한 줄 답장할 때는 말하고 마치면 됩니다. 회의 내용을 항목별로 남길 때는 녹음창에서 **구조화**를 누르세요. 이번 녹음만 AI가 정리하고 다음 녹음은 다시 초고속으로 시작합니다.

> **현재 소스**는 데스크톱 `1.1.80`과 Android `1.1.80-android.18`입니다. [다운로드용 프리뷰](https://github.com/toughCSB/ultra-stt/releases/tag/v1.1.73-personal.1)는 데스크톱 `1.1.73`과 Android `.14`로, 아래의 Gemini 초고속 기능은 [소스에서 빌드](#소스에서-빌드)해야 사용할 수 있습니다.

## 처음 한 문장 입력하기

1. **엔진을 선택합니다.** PC에서 새로 설치하면 OpenAI 직접 연결로 시작합니다. **설정 → 엔진 선택**에서 사용할 엔진을 저장하세요. Google 키가 준비된 PC에서는 **Gemini Live**를 선택하면 초고속이 기본입니다. 업데이트하면 기존 설정을 유지합니다.
2. **입력을 준비합니다.** 마이크를 허용하고 Mac에서는 손쉬운 사용도 허용하세요. 키를 저장한 다음 **음성 인식 연결 테스트**를 누릅니다. ‘키 저장 완료’는 이 기기에 저장했다는 뜻입니다. 같은 화면에서 마이크에 소리가 들어오는지도 확인할 수 있습니다.
3. **빈 메모에서 시험합니다.** 커서를 놓고 **설정 → 일반**에 표시된 단축키로 녹음합니다. 토글 방식은 한 번 더 눌러 마치고, 누르고 말하는 방식은 손을 뗍니다. `Esc`는 취소입니다. 일반 설치의 기본값은 Windows `Ctrl+/`, Mac `Fn`입니다. 화면의 `Shift+↑`는 예시 설정입니다.
4. **창을 닫고 계속 사용합니다.** 트레이로 닫기를 사용하면 창을 숨긴 채 단축키를 쓸 수 있습니다. Windows 로그인 때 트레이에서 시작하려면 **설정 → 일반 → 시작 시 자동 실행**을 켜고 저장하세요. Mac은 메뉴 막대에서 창을 다시 엽니다.

| [홈 · 이번 한 번만 AI 다듬기](docs/images/1.1.80/home-ko.png) | [엔진 선택 · 연결과 마이크 확인](docs/images/1.1.80/engine-ko.png) |
| :---: | :---: |
| ![홈의 네 가지 스타일, 무음 자동 종료 시간과 최근 14일 기록](docs/images/1.1.80/home-ko.png) | ![Gemini, OpenAI, 로컬 엔진 선택 카드 및 연결 테스트와 사용량](docs/images/1.1.80/engine-ko.png) |

## 초고속과 다듬기를 함께 쓰는 법

**Gemini Live**는 말하는 동안 음성을 Google로 보냅니다. 초고속에서는 말한 그대로 인식한 최종 문장을 녹음 종료 후 한 번 입력합니다. 연결이 끊기면 자동으로 다시 연결해 확정되지 않은 부분만 이어서 보냅니다. 중간에 바뀌는 단어가 커서에 쌓이지 않으며 GPT Transcribe로 같은 녹음을 다시 보내지 않습니다.

<p align="center">
  <img src="docs/images/1.1.80/style-ko.png" width="584" alt="깔끔하게에 체크 표시가 생기고 고품질 STT · AI로 전환된 파란색 녹음창">
</p>

| 원하는 결과 | 고를 버튼 | 사용 예 |
| --- | --- | --- |
| 말한 어순과 말투를 최대한 유지 | **최소** | 짧은 답장, 직접 인용할 메모 |
| 반복과 군더더기를 정리해 읽기 쉽게 | **깔끔하게** | 동료에게 보낼 메시지 |
| 주제와 할 일을 나눠 정리 | **구조화** | 회의 메모, 작업 목록 |
| 문장과 어투를 격식 있게 | **전문적으로** | 고객 메일, 보고문 |

- **말하기 전**에 홈에서 고르면 Gemini가 원문을 우선해 인식한 뒤 선택한 AI가 글을 다듬습니다. PC의 고품질 단축키도 원문 우선 경로로 시작합니다.
- **말하는 도중**에 고르면 진행 중인 인식 결과를 그대로 받아 이번에만 다듬습니다. 음성을 재전사하지 않으므로 원문의 표현이 특히 중요하다면 미리 고르세요.
- **다음 녹음**은 다시 초고속입니다. 이 동작은 Gemini의 기본 단축키에 적용됩니다. 다른 엔진에서는 일반 받아쓰기와 바로입력 단축키의 기존 역할을 유지합니다.

## Android에서 쓰기

**기존 키보드를 유지합니다.** 마이크와 ‘Ultra STT 작은 음성 버튼’ 접근성 서비스를 허용하면 지원되는 입력창에 버튼이 뜹니다. **누르고 바로 움직이면 위치 이동**, **길게 누르고 진동이 오면 스타일 선택**입니다.

| ① 입력창을 터치 | ② 마이크를 길게 누르기 | ③ 원하는 아이콘에서 놓기 |
| :---: | :---: | :---: |
| <img src="docs/images/android-idle-mic.png" width="210" alt="입력창 근처에 뜬 작은 마이크"> | <img src="docs/images/android-radial-modes.png" width="210" alt="마이크를 누른 채 기다리면 펼쳐지는 반원 메뉴"> | <img src="docs/images/android-mode-drag.png" width="210" alt="선택한 모드가 강조된 드래그 화면"> |

*Galaxy Z Fold7에서 2026년 10월에 촬영한 조작 예시입니다. 현재 버전은 버튼 크기와 위치, Gemini 모드의 선택 항목이 달라졌습니다.*

1. **엔진 선택 → 온라인 직접 연결 → Google Gemini API 키**에서 본인 키를 저장하고 **Google 연결 테스트**를 누르세요. Google 키만으로 초고속을 쓸 수 있으며 별도 PC가 필요 없습니다.
2. 마이크를 탭해 말한 뒤 중앙 녹음창에서 종료합니다. 네 가지 다듬기까지 쓰려면 OpenAI 키도 등록하세요. 녹음 도중에도 스타일을 고를 수 있습니다.
3. Gemini 앱은 작성 칸을, Herdr는 키보드 아이콘을 먼저 누르세요. Hermes에서는 입력칸이 닫히지 않도록 키보드를 열어 둡니다.

[Android 설치와 권한, 키 변경, 문제 해결 및 APK 빌드 →](android/README.md)

## 기록과 입력 복구

홈의 **14개 막대**는 불러온 기록 중 최근 14일의 날짜별 건수입니다. 막대를 누르면 해당 날짜의 기록이 열립니다. 기록 화면에서는 검색어로 지난 문장을 찾을 수 있습니다.

![날짜별로 묶은 예시 받아쓰기와 검색창](docs/images/1.1.80/history-ko.png)

**말을 마쳤는데 커서에 글이 없다면** 먼저 **입력 복구**를 여세요. 처리 중 다른 창으로 이동하거나 원래 입력 대상을 확인할 수 없으면 자동 입력을 멈출 수 있습니다. 일부만 들어갔다면 붙여넣기 전에 중복된 부분을 확인하세요.

- **문장이 완성된 경우**에는 ‘전체 문장 복사’로 원하는 위치에 붙여넣습니다. PC는 앱 종료 전까지 최근 20건, Android는 마지막 한 건을 메모리에 보관합니다.
- **전사에 실패한 경우**에는 PC의 ‘원본 음성 복구’에서 남아 있는 녹음을 다시 전사할 수 있습니다. 현재 엔진으로 원문만 복구합니다. 자동 다듬기나 커서 입력은 하지 않으며 온라인 엔진은 재전송 비용이 들 수 있습니다.

<details>
<summary><strong>입력 복구 화면과 원음 보관 설정 보기</strong></summary>

![원음 보관 기간, 다시 전사, 입력 대상이 바뀐 문장의 복사와 지우기](docs/images/1.1.80/recovery-ko.png)

성공한 녹음의 기본 보관은 **최근 20건 · 최대 24시간**입니다. 5건 · 1시간 또는 보관 안 함을 선택할 수 있습니다. 전체 보관 한도는 20건 · 512MB이며 실패 녹음을 우선 보존합니다. 취소한 원음은 삭제합니다. 앱을 끈 동안 만료된 파일은 다음 실행 때 정리를 재개합니다.

</details>

## 엔진과 데이터 처리

| 음성 인식 | 음성이 처리되는 곳 | 별도로 준비할 것 |
| --- | --- | --- |
| **Gemini Transcribe Live 1** | 녹음 중 Google로 스트리밍 | Google 키. 스타일을 선택한 경우에만 추가 다듬기 |
| **GPT Transcribe** | 녹음을 마치고 OpenAI로 전송 | OpenAI API 키. 다듬기는 선택 사항 |
| **기존 엔진** | 설정한 로컬 또는 원격 서버 | 로컬 한국어 일반 전사는 Cohere Transcribe 2 2B CPU 모델, 바로입력은 별도 Whisper 경로. 런타임과 모델은 별도 준비 |

- **데스크톱 다듬기**는 GPT-6 Luna, GPT-6.1 Sol·Terra 또는 로그인한 Claude Code의 Haiku·Sonnet 5.5를 선택합니다. GPT 계열은 온라인 엔진에서 OpenAI API, 기존 엔진에서 Codex CLI를 사용합니다. Grok 4.7은 선택이 비활성화돼 있습니다.
- **외부 전송**을 피하려면 음성 인식 서버가 이 기기에서 실행되는지 확인하고 온라인 AI 다듬기를 끄세요. Gemini 녹음을 취소하면 이후 전송이 멈춥니다. 이미 전송된 음성은 회수할 수 없습니다.
- **비용**은 설정의 엔진 선택 아래에서 확인합니다. 이 기기에서 관측한 사용량과 확인된 단가로 계산한 추정치입니다. CLI 구독료는 제외하며 Android 집계는 OpenAI만 포함합니다. 실제 청구액은 각 제공사의 계정에서 확인하세요.

<details>
<summary><strong>PC에 Gemini 카드가 없거나 키를 바꿔야 한다면</strong></summary>

PC의 Gemini 카드는 해당 기기에 Google 키가 준비된 경우에 표시됩니다. Android와 달리 PC의 OpenAI 입력란에는 Google 키를 넣을 수 없습니다. 왼쪽의 고정 문구보다 **엔진 선택 → 저장됨 · 사용 중** 표시로 활성 엔진을 확인하세요.

- Windows는 자격 증명 관리자의 기존 일반 자격 증명 대상 `CSBJarvis.Google.Gemini`를 읽습니다.
- Mac은 앱 데이터 폴더 아래 `private-credentials/google-gemini.key`를 읽습니다. 이 빌드의 Google·OpenAI 키는 키체인을 거치지 않는 **평문 파일**입니다. 본인 소유의 전용 폴더(`0700`)와 파일(`0600`)을 사용하며 링크와 공유 권한을 제한합니다.
- Android는 앱에서 키를 수정·삭제할 수 있습니다. Android Keystore로 관리하는 키로 암호화해 저장합니다. 설치 파일에는 개인 키가 포함되지 않습니다.

</details>

## 소스에서 빌드

데스크톱은 **Tauri 2 · Rust · React · TypeScript**로 구성됩니다. Node.js 20.19 이상(20.x) 또는 22.12 이상, Rust stable 1.87 이상을 준비하세요. Windows는 Visual Studio C++ Build Tools와 WebView2, macOS는 Xcode Command Line Tools가 필요합니다.

```sh
git clone https://github.com/toughCSB/ultra-stt.git
cd ultra-stt
npm ci
npm run tauri dev
```

개발 앱을 종료한 뒤 `npm run tauri build`로 패키지를 만듭니다. 기본 출력은 `src-tauri/target/release/bundle/`입니다. Python 인식 서버와 모델 파일은 별도입니다.

| 개발 작업 | 명령 또는 자료 |
| --- | --- |
| 서식·타입·린트·테스트·프런트엔드 빌드·보안 검사 | `npm run verify` |
| 이 저장소에서 푸시 전 자동 검사 활성화 | `npm run hooks:install` |
| Android APK 빌드 | [Android 개발 안내](android/README.md#빌드) |
| 음성 인식과 다듬기 코드 | [엔진 선택](src-tauri/src/engine_profile.rs) · [Gemini](src-tauri/src/stt/gemini_live.rs) · [로컬 인식](local_stt/) · [입력 처리](src-tauri/src/pipeline.rs) |

데스크톱 화면은 1.1.80의 실제 UI에 예시 문장과 모의 녹음 상태를 넣어 촬영했습니다. 사용자의 녹음·기록이나 실제 연결 테스트 결과를 사용하지 않았습니다.

[OpenTypeless](https://github.com/tover0314-w/opentypeless)를 기반으로 개발했습니다. [MIT 라이선스](LICENSE) · [변경 이력](CHANGELOG.md) · [문제 신고](https://github.com/toughCSB/ultra-stt/issues)
