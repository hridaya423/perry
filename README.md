<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/assets/banner-dark.svg">
    <img alt="Perry: hello. I am Perry. I live in your notch." src=".github/assets/banner-light.svg" width="100%">
  </picture>
</p>

<h3 align="center">Ask how to do anything on your Mac.<br>Perry points at the button, or clicks it for you.</h3>

<p align="center">Free and open source. Use your Claude, ChatGPT, Google or Copilot plan, an API key or a local model.</p>

<p align="center">
  <a href="https://github.com/hridaya423/perry/releases/latest"><img alt="Download Perry for macOS" src="https://img.shields.io/badge/Download_for_macOS-0.1.0_beta-202420?style=for-the-badge&logo=apple&logoColor=F3F0E8&labelColor=3C7765" height="40"></a>
</p>

<p align="center">
  <a href="https://github.com/hridaya423/perry/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/hridaya423/perry?style=flat-square&color=3C7765&label=release"></a>
  <a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-3C7765?style=flat-square"></a>
  <img alt="macOS 14 or later on Apple Silicon" src="https://img.shields.io/badge/macOS-14%2B%20%C2%B7%20Apple%20Silicon-202420?style=flat-square">
  <img alt="Swift" src="https://img.shields.io/badge/Swift-SwiftUI-202420?style=flat-square">
</p>

<p align="center">
  <a href="https://perry.hridya.tech">Website</a> · <a href="#install">Install</a> · <a href="#what-perry-does">Features</a> · <a href="#bring-your-own-brain">Brains</a> · <a href="App/Resources/CHANGELOG.md">Changelog</a> · <a href="https://github.com/hridaya423/perry/issues">Issues</a>
</p>

<br>

<p align="center">
  <img alt="Perry in System Settings: the user asks how to turn on dark mode, Perry points at Appearance, then at Dark, then clicks Do it for me and the Mac switches to dark mode" src=".github/assets/demo.webp" width="100%">
  <br>
  <sub>Real screen recording, sped up in places. Perry points at Appearance, then at Dark, then does the last step.</sub>
</p>

Perry for Mac by Hridya Agrawal is a free, open-source alternative to [OpenAI Skydive](https://perry.hridya.tech/skydive-alternative) and [HeyClicky](https://perry.hridya.tech/heyclicky-alternative) for Apple silicon Macs running macOS 14 Sonoma or later.

Perry opens from the notch at the top of your screen. Hold <kbd>⌃</kbd><kbd>⌥</kbd> to talk, or double-tap <kbd>⌃</kbd> to type. Ask “How do I turn on dark mode?” and Perry points to each control. Say “Turn on dark mode” and Perry clicks for you. You can stop it at any step.

[Download the signed and notarized beta](https://github.com/hridaya423/perry/releases/latest) and [connect your AI](https://perry.hridya.tech/setup). Choose Claude Code, ChatGPT through Codex, a supported Google or Copilot agent, an API key or Ollama. Your provider’s fees and limits still apply.

[Compare Perry with Freefall](https://perry.hridya.tech/freefall-alternative) · [Compare all four apps](https://perry.hridya.tech/compare) · [Check screen access](https://perry.hridya.tech/privacy)

> [!NOTE]
> Perry is in public beta. Report problems through [Issues](https://github.com/hridaya423/perry/issues).

## What Perry does

<table>
  <tr>
    <td width="50%" valign="top">
      <img alt="A guide step in the notch: Step 2, Choose the project folder in the sidebar, with Done and Do it for me buttons" src=".github/assets/guide.png">
      <h4>Show me how</h4>
      <p>Perry points at one control, waits for you to click it, then points at the next one. Click <b>Do it for me</b> at any step, and Perry takes over.</p>
    </td>
    <td width="50%" valign="top">
      <img alt="A running task in the notch: Preparing meeting notes, Writing the outline, with a progress bar and Pause, Take over and Stop buttons" src=".github/assets/task.png">
      <h4>Do it for me</h4>
      <p>Perry works in the background and logs each action. Pause, take over or stop at any time. Perry asks once before any action that you cannot undo.</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img alt="A conversation in the notch: the question Summarize the meeting and Perry's answer with next steps" src=".github/assets/ask.png">
      <h4>Ask about your screen</h4>
      <p>Ask a question about the window in front of you. Perry reads it only while you ask, and answers in the notch.</p>
    </td>
    <td width="50%" valign="top">
      <img alt="The Routines page: a saved routine named Prepare project notes with two steps and a Run now button" src=".github/assets/routines.png">
      <h4>Routines</h4>
      <p>Show Perry a task once, and it saves the steps as a routine. Perry checks the current app before each step when it runs one again.</p>
    </td>
  </tr>
</table>

Perry reads your Mac's calendar and connects to any service that has an MCP server. Helpers run a job on a schedule, for example a morning summary of your newsletters.

## Bring your own brain

Perry has no account and no subscription. Pick the model that does the thinking in **Settings → Brain**.

| Brain | What you need |
| --- | --- |
| ChatGPT | A ChatGPT plan. Perry uses the newest official Codex on your Mac, and installs it if there isn’t one. |
| Claude Code | A Claude plan and the Claude Code CLI. |
| API key | A key for OpenAI, Anthropic, Gemini, OpenRouter, xAI, Groq, Cerebras, Mistral, DeepSeek, Together, Fireworks, or any OpenAI-compatible endpoint. |
| On this Mac | Nothing. Perry answers in text until you set up a brain. Local servers such as Ollama also work. |
| ACP agent | Any agent from the Agent Client Protocol registry, such as Google Antigravity with a Google AI plan, GitHub Copilot, Cursor or Goose. |

Perry stores API keys in the macOS Keychain.

## Let Claude point things out

The optional [drawing server](scripts/perry-draw.mjs) gives Claude three tools over MCP. It can inspect one window, draw temporary marks and clear Perry’s drawings. It has no tool for clicking, typing or reading the clipboard.

With Node.js 20 or later, run this from the repository root for Claude Code.

```sh
claude mcp add --transport stdio perry-draw -- node "$PWD/scripts/perry-draw.mjs"
```

For [Claude Desktop](https://modelcontextprotocol.io/docs/develop/connect-local-servers), run `node scripts/perry-draw.mjs --config`. Merge the printed `perry-draw` entry into `mcpServers` in **Settings → Developer → Edit Config**, then restart Claude. Keep the script at that path. To remove access, remove the entry and restart Claude.

To try it on a Mac, open Perry and Calculator. Ask Claude to “Use Perry to circle the 7 key in Calculator (com.apple.calculator).” Each observation needs an app ID. You can also specify a window title when the app has several windows.

**What Claude sees.** When you allow an observation, Perry captures the window locally. Claude gets the window title, app identifier and up to 60 controls with their labels, roles and IDs. Labels can include private text. A call with `image: true` also sends the screenshot. Leave image access off for ordinary controls. Observe again after scrolling or switching windows. The connection closes after a minute of inactivity.

The server uses the `perry-mcp` helper bundled with Perry. If you installed Perry outside the default location, set `PERRY_MCP_HELPER` to the helper’s absolute path in the server environment. No API key or socket token goes in Claude’s config.

## Privacy

- Screen capture runs only during a session that you start.
- Perry blocks known password managers and checks window titles for English words related to banking, sign-in and payment. Unusual titles and other languages can slip through. Close sensitive windows before starting.
- Perry asks before it sends, pays or deletes something you didn’t ask for.
- Memory starts only after you agree during onboarding. Erase it by category or in full.
- Perry has no server and no telemetry. Requests go only to the brain and the integrations that you choose.

## Install

Perry needs a Mac with Apple Silicon and macOS 14 or later.

1. Download **Perry-0.1.0.dmg** from the [latest release](https://github.com/hridaya423/perry/releases/latest).
2. Open it and drag Perry to Applications.
3. Open Perry. It explains Accessibility, Screen Recording and Microphone access before macOS asks for each one.

The app is signed with a Developer ID and notarized by Apple. Later versions arrive through the built-in updater.

### Build from source

Building also needs Xcode.

```sh
git clone https://github.com/hridaya423/perry.git && cd perry
./scripts/fetch-xcodegen.sh --fetch
build/tools/xcodegen/bin/xcodegen generate --spec project.yml
xcodebuild build -project Perry.xcodeproj -scheme Perry -configuration Debug \
  -derivedDataPath build/debug-p1 -destination 'platform=macOS,arch=arm64'
open build/debug-p1/Build/Products/Debug/Perry.app
```

The fetch script checks its download against the SHA-256 in `scripts/*.lock`.

> [!TIP]
> If macOS forgets the permissions after each rebuild, sign Debug builds with your team identity in `Config/DebugSigning.local.xcconfig`. Git ignores this file.

## How it works

Perry reads and works Mac apps itself, through macOS accessibility and window capture. It works in the window a task is about, takes in the whole screen when a task needs more than one, and checks before each step. When it can’t tell whether a step worked, it looks again before the next one.

[PRD.md](PRD.md) has the architecture and the trust tiers. [DESIGN.md](DESIGN.md) has the visual language.

<details>
<summary><b>Development</b></summary>
<br>

[`project.yml`](project.yml) generates `Perry.xcodeproj`. Do not edit the project by hand. Add files under `App/` or `Packages/`, then run XcodeGen again.

```sh
swift test --package-path Packages/PerryCore
./scripts/test-release-automation.sh
```

| Path | Contents |
| --- | --- |
| `App/` | The app: notch workspace, onboarding, settings, controllers |
| `Packages/PerryCore` | Shared types, the trust guard, the activity log, Keychain, hotkeys |
| `Packages/PerryBrain` | Model providers, conversation context, the `perry-mcp` server |
| `Packages/PerryRuntimes` | Runtime adapters and the Do supervisor |
| `Packages/PerryGuide` | The guide engine, tasks, routines and per-app notes |
| `Packages/PerryOverlay` | The Perry character, ink strokes and the screen overlay |
| `scripts/` | Runtime fetchers, release tooling and lab drills |

</details>

## License

The current source uses [Apache 2.0](LICENSE). The [v0.1.0 source tag](https://github.com/hridaya423/perry/blob/v0.1.0/LICENSE) contains AGPL v3.
