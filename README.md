<a href="https://perry.hridya.tech"><img src=".github/assets/flight.jpg" width="100%" alt="Perry. Control your Mac as you speak."></a>

<p align="center">
  <strong><a href="#build-from-source">Build</a></strong> ·
  <a href="https://github.com/hridaya423/perry/releases/latest">Download beta</a> ·
  <a href="https://perry.hridya.tech/#examples">Demos</a> ·
  <a href="https://perry.hridya.tech/setup">Setup</a>
</p>

**Perry is a free, open-source AI agent for Mac.** Point at a button and ask what it does. Perry can point back, draw on your screen, or click and type across apps for you.

> “Open Clock, go to the stopwatch and start it.”

Hold <kbd>Control</kbd> + <kbd>Option</kbd> and say it. By the time you say *stopwatch*, Clock can already be open. Perry can switch to the Stopwatch tab as you finish speaking. It waits for you to let go before pressing **Start**.

Starting early needs English as your Mac’s main language. Perry runs on Apple silicon with macOS 14 or later. [Download the signed and notarized 0.2.0 beta](https://github.com/hridaya423/perry/releases/download/v0.2.0/Perry-0.2.0.dmg).

## Try it with a photo

Open a copy of a photo in Preview. Talk to Perry or double-tap <kbd>Control</kbd> to type.

**“How do I make this photo smaller?”** Perry points at **Tools**. When you open the menu, it marks **Adjust Size**. Choose **Do it for me** at any step.

**“Make it 1200 pixels wide and save a copy on my Desktop.”** Watch Perry enter the width and choose the destination. You can pause, take over or stop at any point.

**“Attach that copy to a new draft in Mail.”** Perry can drag the file from Finder into Mail. If you do this every week, [show Perry once](https://perry.hridya.tech/#routines) and save the steps as a routine. Each time you run it, Perry checks what is on screen before moving on.

## While you work

- **Background tasks.** Ask Perry to prepare notes for your next meeting while you finish the current one. Up to three tasks can run at once. The rest wait in line.
- **Scheduled helpers.** Have Perry summarize your newsletters every morning. Your Mac needs to be awake and unlocked.
- **Repeats.** Once a request has worked, Perry can do it again without going back to your AI. Turn this off or clear it in **Settings → Brain**.
- **Memory.** Let Perry remember preferences and learn how you use each app. You decide what it keeps. Review or erase it on your Mac.

## Connect your AI

If you downloaded the beta, open the disk image and drag Perry into Applications. Open Perry, follow the permission prompts and choose **Settings → Brain**. There is no Perry account or subscription. Your provider’s prices and limits apply.

| If you use | Choose in Perry |
| --- | --- |
| ChatGPT | **ChatGPT** and sign in. Perry installs Codex if your Mac doesn’t have it |
| Claude | **Claude Code** after installing the CLI and signing in |
| Google AI Pro or Ultra | **More coding agents**, then **Google Antigravity** |
| GitHub Copilot, Cursor or another plan | **More coding agents**, then your provider’s agent |
| An API key | OpenAI, Anthropic, Gemini, OpenRouter or [another supported endpoint](https://perry.hridya.tech/setup) |
| A local model | Ollama, LM Studio, llama.cpp, Jan or vLLM with a model that can see images and call tools |

For hands-free use, turn on **“Hey Perry”** in **Settings → Shortcuts**.

## What Perry can see and do

Perry uses Accessibility to click and type, Screen Recording to see your apps and the microphone to hear you. It can look beyond the current window when a task spans several apps. Close sensitive windows first. Window title checks can miss private content.

With a cloud model, your request and relevant screen content, including screenshots, can go directly to that provider. Perry runs on your Mac and collects no telemetry. API keys stay in the macOS Keychain. Memory is opt-in. The list of requests that worked is on by default and stays on your Mac.

**Asking is your approval.** Say “send this email” and Perry sends it. Ask for a draft and Perry needs separate approval to send it. Perry blocks known password managers, password fields and macOS permission prompts.

[Read the current safeguards](PRD.md#7-trust--safety) · [What Perry sees and keeps](https://perry.hridya.tech/privacy)

## Build from source

Install Xcode and run these commands on an Apple silicon Mac.

```sh
git clone https://github.com/hridaya423/perry.git
cd perry
./scripts/fetch-xcodegen.sh --fetch
build/tools/xcodegen/bin/xcodegen generate --spec project.yml
xcodebuild build -project Perry.xcodeproj -scheme Perry -configuration Debug \
  -derivedDataPath build/debug-p1 -destination 'platform=macOS,arch=arm64'
open build/debug-p1/Build/Products/Debug/Perry.app
```

XcodeGen reads [project.yml](project.yml). Run it again after adding files. If macOS forgets your permissions between builds, set your signing team in `Config/DebugSigning.local.xcconfig`.

<details>
<summary><strong>How Perry gets a head start</strong></summary>

[SpokenSteps](App/Talk/SpokenSteps.swift) splits a live transcript into actions. “Open Clock” could still become “Open Clock or Calendar?” Perry waits until it hears enough of the next step to commit to the first. Only navigation can happen early. [See the phrases that make Perry wait](AppTests/SpokenStepsTests.swift).

[AgentCoordinator](App/Tools/AgentCoordinator.swift) keeps track of completed steps. It can match a named control directly through macOS Accessibility. For less obvious targets, Perry can use window captures, local text recognition and your model. It checks the result before continuing.

The [December 2026 engine measurements](docs/plans/2026-12-21-engine-results.md) separate the time to press and verify a button from the time spent waiting for a model.

</details>

<details>
<summary><strong>Let Claude draw on your screen over MCP</strong></summary>

The optional [drawing server](scripts/perry-draw.mjs) lets Claude inspect a window, draw temporary marks and clear them. It cannot click, type or read your clipboard.

For Claude Code, install Node.js 20 or later and run this from the repository root.

```sh
claude mcp add --transport stdio perry-draw -- node "$PWD/scripts/perry-draw.mjs"
```

For [Claude Desktop](https://modelcontextprotocol.io/docs/develop/connect-local-servers), run `node scripts/perry-draw.mjs --config`. Add the printed `perry-draw` entry to `mcpServers` in **Settings → Developer → Edit Config** and restart Claude. Keep the script at that path. To revoke access, remove the entry and restart Claude.

Open Perry and Calculator. Ask Claude to “Use Perry to circle the 7 key in Calculator (com.apple.calculator).” Each observation needs an app ID. Include a window title to select one of several windows.

When you allow an observation, Claude receives the app ID, window title and up to 60 controls with labels, roles and IDs. Labels can contain private text. Set `image: true` only if you also want to share a screenshot. Observe again after scrolling or switching windows. The connection closes after a minute of inactivity.

Perry bundles the `perry-mcp` helper. If you installed Perry elsewhere, set `PERRY_MCP_HELPER` to the helper’s absolute path in the server environment. Leave API keys and socket tokens out of Claude’s config.

</details>

## About Perry

Hridya Agrawal builds Perry as an open-source alternative to [OpenAI Skydive](https://perry.hridya.tech/skydive-alternative), [HeyClicky](https://perry.hridya.tech/heyclicky-alternative) and [Freefall](https://perry.hridya.tech/freefall-alternative). [Compare all four Mac apps](https://perry.hridya.tech/compare).

Perry uses the [Apache 2.0 license](LICENSE) starting with 0.2.0. The [0.1.0 beta](https://github.com/hridaya423/perry/blob/v0.1.0/LICENSE) was released under AGPL v3.

[Architecture](PRD.md#6-architecture) · [Design](DESIGN.md) · [Releases](https://github.com/hridaya423/perry/releases) · [Report a bug](https://github.com/hridaya423/perry/issues)
