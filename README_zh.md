<h1 align="center"><img src="src/assets/brand/title-lockup.png" width="380" alt="Ultra STT · Voice Keyboard"></h1>

<p align="center">
  <strong>在你正在使用的应用里，直接说出想输入的文字。</strong><br>
  Windows · macOS · Android
</p>

<p align="center">
  <a href="README.md">한국어</a> · <a href="README_en.md">English</a> · <strong>简体中文</strong> ·
  <a href="android/README.md">Android 指南（韩语）</a> ·
  <a href="CHANGELOG.md">更新记录</a> ·
  <a href="https://github.com/toughCSB/ultra-stt/releases">下载</a>
</p>

<p align="center">
  <img src="docs/images/1.1.80/smart-zh.png" width="584" alt="绿色极速录音窗口，包含音量波形、计时器和四个润色按钮">
</p>

回复一条消息时，说完就可以结束录音。记录会议时，点一下录音窗口里的**结构化**，让 AI 把要点和待办事项分开。润色只对这一次生效，下次录音自动回到极速模式。

> **当前源码**为桌面版 `1.1.80` 和 Android 版 `1.1.80-android.18`。[可下载的预览版](https://github.com/toughCSB/ultra-stt/releases/tag/v1.1.73-personal.1)仍为桌面版 `1.1.73` 和 Android 版 `.14`。要使用下图中的 Gemini 极速模式，请[从源码构建](#从源码构建)。

## 第一次使用

1. **选择引擎。** 首次安装桌面版时，默认直连 OpenAI。打开**设置 → Choose Engine（选择引擎）**，选好引擎后保存。如果这台电脑已经配置了 Google 密钥，选择 **Gemini Live** 后，主快捷键默认使用极速模式。升级会保留已有设置。
2. **检查连接和麦克风。** 允许使用麦克风。在 Mac 上还需授予辅助功能权限。密钥保存成功只表示它已保存在本机。点击语音识别连接测试，确认服务可用。还可以在同一页测试麦克风音量。
3. **先试一句。** 在空白笔记里放好光标，使用**设置 → 通用**中显示的快捷键。切换模式下再按一次结束，按住说话模式下松开即结束。按 `Esc` 取消。标准配置下 Windows 使用 `Ctrl+/`，Mac 使用 `Fn`。截图里的 `Shift+↑` 是自定义快捷键。
4. **让应用在后台待命。** 关闭到托盘后，快捷键仍然可用。Windows 用户可在通用设置中启用**开机启动**，登录后应用会在托盘中运行。在 Mac 上，点击菜单栏图标可以重新打开窗口。

| [首页 · 仅润色本次录音](docs/images/1.1.80/home-zh.png) | [选择引擎 · 测试连接和麦克风](docs/images/1.1.80/engine-zh.png) |
| :---: | :---: |
| ![首页的四种润色风格、静音自动结束和最近十四天的记录](docs/images/1.1.80/home-zh.png) | ![Gemini、OpenAI 和本地引擎选项，以及连接、麦克风和用量面板](docs/images/1.1.80/engine-zh.png) |

## 什么时候选择润色风格

**Gemini Live** 会在你说话时把音频流式发送给 Google。极速模式按原话识别，在录音结束后一次性输入最终文本。连接中断时会自动重连，只重新发送尚未确认的部分。识别过程中反复修订的文字不会逐段写入编辑器，也不会把同一份录音再发给 GPT Transcribe。

<p align="center">
  <img src="docs/images/1.1.80/style-zh.png" width="584" alt="蓝色高质量录音窗口中已勾选清爽，仅用于本次录音">
</p>

| 风格 | 处理方式 | 适用场景 |
| --- | --- | --- |
| **轻改** | 尽量保留原来的语气和语序 | 简短回复、随手记 |
| **清爽** | 去掉重复和多余的口头语，让表达更流畅 | 工作消息 |
| **结构化** | 按主题整理内容，列出待办事项 | 会议纪要、任务清单 |
| **专业** | 把措辞和语气调整得更正式 | 客户邮件、报告 |

- **录音前选择**时，Gemini 会先尽量逐字转写，再交给所选 AI 润色。桌面版的高质量快捷键也会优先保留原话。
- **录音中选择**时，应用会直接润色当前的识别结果，不会重新转写。如果特别在意原话，建议在录音前选择风格。
- **下次录音**时，Gemini 主快捷键会恢复极速模式。其他引擎的两个快捷键仍分别用于普通听写和实时输入。

## Android

**保留原来的键盘。** 授予麦克风权限并启用 Ultra STT 无障碍服务后，支持的输入框旁会出现悬浮麦克风。按下后立即拖动可以移动按钮。长按不动，等手机振动后再滑动，就可以选择润色风格。

| ① 点击输入框 | ② 长按麦克风 | ③ 滑到目标图标后松手 |
| :---: | :---: | :---: |
| <img src="docs/images/android-idle-mic.png" width="210" alt="输入框旁的悬浮麦克风"> | <img src="docs/images/android-radial-modes.png" width="210" alt="长按后展开的半圆形菜单"> | <img src="docs/images/android-mode-drag.png" width="210" alt="滑动时目标风格的高亮效果"> |

*以上手势示例于 2026 年 10 月在 Galaxy Z Fold7 上拍摄。当前版本调整了按钮大小、位置和 Gemini 模式下的选项。*

1. 在 **엔진 선택 → 온라인 직접 연결 → Google Gemini API 키** 中保存自己的 Google 密钥，点击 **Google 연결 테스트** 测试连接。只用 Google 密钥就能开启极速模式，无需连接电脑。
2. 轻点麦克风开始说话，在屏幕中央的录音窗口结束录音。使用四种润色风格还需保存 OpenAI 密钥。录音时也能选择风格。
3. 在 Gemini 应用里先点击输入框，在 Herdr 里先点键盘图标。在 Hermes 里，Ultra STT 会让键盘保持打开，以免输入框关闭。

[Android 权限、密钥管理、常见问题及 APK 构建（韩语） →](android/README.md)

## 查找历史记录和恢复输入

首页的 **14 根柱子**按日期统计已加载的最近两周记录。点击某根柱子，就会打开当天的历史记录。也可以直接搜索记得的词句。

![按日期分组的示例文本和历史记录搜索框](docs/images/1.1.80/history-zh.png)

**如果光标处没有出现文字**，请先打开 **Input recovery（输入恢复）**。处理时切换窗口，或应用无法确认原来的输入框时，自动输入可能会停止。如果只输入了一部分，粘贴前请先检查已有内容，以免重复。

- **已完成的文字**可以手动复制到目标输入框。桌面版在应用退出前最多暂存 20 条未成功输入的结果，Android 仅暂存最近一条。
- **转写失败**时，如果桌面版仍保留了原始录音，可以使用当前语音引擎重新转写。恢复只返回转写文本，不会自动润色或输入。在线重试可能产生额外费用。

<details>
<summary><strong>查看输入恢复界面和原始录音保留选项</strong></summary>

![原始录音保留期限、重新转写、复制或清除未成功输入的文本](docs/images/1.1.80/recovery-zh.png)

成功录音默认保留**最近 20 条，最长 24 小时**。也可以改为最近 5 条、最长 1 小时，或不保留成功录音。所有录音共用 20 条和 512 MB 的上限，失败录音优先保留。取消录音会删除本地音频。应用关闭期间过期的文件会在下次启动时继续清理。

</details>

## 引擎和数据处理

| 语音引擎 | 音频去向 | 需要准备 |
| --- | --- | --- |
| **Gemini Transcribe Live 1** | 录音时流式发送给 Google | Google 密钥。极速模式下只有选了风格才会额外润色。 |
| **GPT Transcribe** | 录音结束后发送给 OpenAI | OpenAI API 密钥。可选择是否润色。 |
| **已有引擎** | 你配置的本地或远程服务器 | 配置好的本地方案使用 CPU 上的 Cohere Transcribe 2 2B 处理韩语普通听写，实时输入单独使用 Whisper。运行环境和模型需另行准备。 |

- **桌面版润色**可选择 GPT-6 Luna、GPT-6.1 Sol、Terra，也可以通过已登录的 Claude Code 使用 Haiku 和 Sonnet 5.5。GPT 系列在在线模式下调用 OpenAI API，使用已有引擎时通过 Codex CLI 调用。Grok 4.7 选项尚未启用。
- **只在本机处理**时，请确认语音服务器在这台电脑上运行，并关闭在线 AI 润色。取消 Gemini 录音会停止后续传输，已发送的音频无法撤回。
- **用量与费用**显示在选择引擎页面下方。应用根据本机记录的用量和已知单价估算费用，不含 CLI 订阅费。Android 只统计 OpenAI 用量。实际费用请以服务商账单为准。

<details>
<summary><strong>桌面版没有 Gemini 选项？查看密钥设置</strong></summary>

桌面版会读取电脑上预先配置的 Google 密钥。请不要把 Google 密钥填到 OpenAI 输入框里。左侧栏的固定文字不会随引擎变化，请以引擎卡片上的 **Saved · active** 为准。

- Windows 从凭据管理器中读取目标名为 `CSBJarvis.Google.Gemini` 的现有普通凭据。
- macOS 从应用数据目录下的 `private-credentials/google-gemini.key` 读取 Google 密钥。本版本将 Google 和 OpenAI 密钥保存在钥匙串之外的**明文文件**中。应用会检查所有者和访问权限，目录为 `0700`，文件为 `0600`，并限制链接和共享权限。
- Android 可以在应用内修改或删除密钥。应用通过 Android Keystore 管理加密用的密钥，个人凭据不会打包进安装文件。

</details>

## 从源码构建

桌面版使用 **Tauri 2、Rust、React 和 TypeScript**。请准备 Node.js 20.19 以上的 20.x 版本或 22.12 及以上版本，以及 Rust stable 1.87 或更高版本。Windows 需要 Visual Studio C++ Build Tools 和 WebView2，macOS 需要 Xcode Command Line Tools。

```sh
git clone https://github.com/toughCSB/ultra-stt.git
cd ultra-stt
npm ci
npm run tauri dev
```

退出开发应用后，运行 `npm run tauri build` 打包。默认输出目录为 `src-tauri/target/release/bundle/`。Python 语音服务器和模型文件需要单独准备。

| 开发任务 | 命令或资料 |
| --- | --- |
| 检查格式、类型、代码规范、测试、前端构建和依赖安全 | `npm run verify` |
| 启用本仓库的推送前检查 | `npm run hooks:install` |
| 构建 Android APK | [Windows 构建脚本](scripts/build-android.ps1) · [工具目录说明（韩语）](android/README.md#빌드) |
| 阅读实现 | [引擎选择](src-tauri/src/engine_profile.rs) · [Gemini](src-tauri/src/stt/gemini_live.rs) · [本地识别](local_stt/) · [听写流程](src-tauri/src/pipeline.rs) |

桌面截图使用 1.1.80 的实际界面，配以示例文字和模拟录音状态。部分菜单仍显示英文。截图不含个人录音、历史记录或真实的连接测试结果。

本项目基于 [OpenTypeless](https://github.com/tover0314-w/opentypeless) 开发。[MIT 许可证](LICENSE) · [更新记录](CHANGELOG.md) · [反馈问题](https://github.com/toughCSB/ultra-stt/issues)
