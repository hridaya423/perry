# Perry product contract

**Date:** 2026-08-25
**Status:** Approved 1.0 contract
**Platform:** Apple Silicon macOS 14+
**Distribution:** Free open client, bring-your-own compute

A screen-aware companion that teaches you any app by pointing and drawing on your screen, and can take the whole task off your hands.

## 0. Product identity

Perry is an original desktop companion with a spatial mint-and-ink identity. The product does not present itself as, or use artwork from, an existing entertainment character. The name still supports the product's two modes: Perry can guide you through a task or carry out a supervised task for you.

## 1. Why this exists

Screen-aware companions are a new kind of desktop software. [clicky](https://github.com/farzaa/clicky) showed that people want a voice companion that draws on their screen, and [openclicky](https://github.com/jasonkneen/openclicky) carried the idea into agents. Perry builds on that idea with three commitments:

- **Charm when teaching, precision when acting.** The companion is playful in Guide mode and quiet in Do mode.
- **A serious trust model.** Typed plans, trust tiers, blocked windows and one clear confirmation before anything irreversible.
- **No lock-in.** No account and no subscription. Bring your own model, or run one on your Mac.

Perry's architecture is independently written and tested.

## 2. Who it's for

Primary: prosumers inside dense tools (DaVinci Resolve, FL Studio, Excel, Figma) who want to both learn the tool and skip busywork. Secondary: developers, one toggle away.

Design bar: a non-technical family member must survive onboarding unaided.

## 3. Product principles

1. The buddy never lies about capability. If your Mac can't run something well, the product says so plainly.
2. Screen capture starts only for an explicit session. Ambient wake is a separate remembered microphone mode with a permanent visible indicator.
3. Asking for something is the approval. An irreversible step nobody asked for gets exactly one clear confirmation. Everything else flows.
4. Your keys, your machine, your data. Cloud is opt-in per provider; local is experimental and honest about quality.
5. Playful when teaching, silent and precise when acting.

## 4. Feature specification (v1.0)

### Invocation

The global hotkey wakes Perry near your cursor. Optional ambient wake is off by default and runs only when Apple Speech supports on-device recognition; otherwise Perry reports that it is unavailable. Typed input and push-to-talk remain available. Configured realtime speech-to-speech is the primary duplex path, with Apple transcription and synthesis as the local fallback.

### Guide mode (default resting state)

- Step-follows-you teaching: point at control 1, wait while you act, detect the screen changed, point at control 2.
- "Show me everything" paints the full annotated path at once (numbered markers + arrows on a transparent overlay).
- Uses exact-window images, accessibility data, and local OCR that Perry reads itself. Optional direct providers can reason over an image when the user starts a grounded task.
- Screen reading happens only while a session runs.

### Do mode (hands-off autonomy)

- Spawned by saying "Perry, do X" or picking Do from the panel. Runs in background; buddy docks to menu bar with live status; notification on completion or stop.
- Trust tiers gate actions (section 7). Every action lands in a live Activity Log (what, target window, timestamp, reversible?).
- Blocked-window check runs before any read or act (banking, password managers, checkout).

### Capability ladder (runtime adapters)

Perry separates planning, execution, and verification capabilities. One typed registry records each provider's installation identity, authentication, confinement, supported operations, health, and measured latency.

1. **Bundled Codex (default):** pinned by version and checksum, with planning confined to read-only mode and execution confined to a selected workspace.
2. **Installed CLIs:** Claude Code and OpenCode use official login flows. Claude Code is also a conversation model: Perry runs it with its built-in tools turned off, and it reaches only the current turn's Perry tools through a scoped MCP token. OpenCode plans only; delegated execution stays disabled until its isolation and receipt gates pass.
3. **Direct providers:** eleven cloud presets (OpenAI, Anthropic, Gemini, OpenRouter, xAI, Groq, Cerebras, Mistral, DeepSeek, Together, Fireworks), five local servers, and any OpenAI-compatible endpoint. Keys live in Keychain. These providers plan screenshot-grounded actions; Perry's supervised local executor performs them.
4. **Custom endpoints:** OpenAI-compatible HTTPS endpoints, with plaintext allowed only on explicit loopback addresses.
5. **Local experimental:** shown only when a model has an implemented adapter and the current Mac passes its disclosed hardware floor. An unavailable model is never presented as ready.

Routing uses the task's required capabilities and the user's preference. Perry records the selected provider and explains every fallback.

### Memory

Memory starts only after explicit onboarding consent. App workflows, preferences, and past sessions have separate controls. Records stay in a locally inspectable store and can be erased by category or in full.

### Confirmation UX

For irreversible acts that weren’t part of the request (delete, send, purchase, overwrite): Perry highlights the exact target element and floats an inline intent card ("About to move 34 files to Trash · Approve / Stop") answerable by click or hotkey; a spoken line accompanies it. Voice-only confirmation never suffices for tier-red actions.

### Form factor

The living glass cursor (see DESIGN.md) appears beside your pointer whenever Perry listens, thinks, draws, or acts, and never covers the OS cursor. When idle, Perry rests in Notch Home: an invisible hover strip beside the camera housing on notched Macs, or a small menu-bar zone on Macs without a notch. No feature depends on the notch.

### Personality

Named companion, restrained: encouraging micro-copy while guiding ("this one, next to the red slider"), terse status while acting ("moving files… done"). No joke spam during Do. Copy voice documented in a tone sheet inside the repo.

### Onboarding

First run: permission walkthrough (Accessibility, Screen Recording, Microphone) with why-we-need-it cards, runtime auto-detect (finds installed CLIs), one guided demo task (Finder rename), wake-word offer. Under two minutes to first magic moment.

### Settings surface

General, Voice & Input, Runtimes, Integrations, Memory & Privacy, Appearance, and Safety & Advanced. Controls report unavailable or unverified states instead of presenting setup as success.

## 5. Explicitly out of scope (v1)

Notch-only features, cloud accounts, billing, hosted inference, Windows/Linux, proactive cloud agents, hosted region routing, and a hosted skills marketplace. Slack, Notion, Linear, and Google Workspace are the direct-auth integration set for 1.0.

## 6. Architecture

```mermaid
flowchart TD
    HK[Hotkey / wake word] --> Sess[Session Orchestrator]
    Sess --> Voice[Realtime voice\nApple fallback]
    Sess --> Guide[Guide engine\nscreen reading + OCR]
    Sess --> Doer[Do supervisor]
    Guide --> OV[Overlay + companion]
    Doer --> Guard[Trust guard\nblocked lists + tiers]
    Guard --> RT{Runtime router}
    RT --> CLI[Codex/Claude/OpenCode]
    RT --> BYOK[Direct providers]
    Guide --> Screen[Window reading and control]
    Sess --> Mem[(Memory JSON\nlocal)]
    Sess --> Log[(Activity log\nlocal)]
```

`SessionController` owns the typed application session state. Application lifecycle code composes voice, guide, execution, integration, persistence, screen control, and overlay workers without owning their policy.

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Listening : hotkey / wake
    Listening --> Guiding : request needs teaching
    Listening --> Doing : "do X"
    Guiding --> Listening : done / timeout
    Doing --> Confirming : irreversible action
    Confirming --> Doing : approved
    Confirming --> Stopped : denied
    Doing --> Reporting : task end
    Reporting --> Idle
```

Perry reads and controls windows in its own process: macOS accessibility for controls, ScreenCaptureKit for pictures. `WindowReader` and `WindowHands` do that for windows behind others, and `NamedStepsTool` for the window in front. Nothing outside the app takes part, and no control bridge listens on the network.

Runtime boundaries:

```swift
protocol TaskPlanner {
    func plan(goal: String, context: ScreenContext) async throws -> Plan
}

protocol ActionExecutor {
    func execute(_ step: Step, consent: ConsentHandle) async throws -> StepResult
}

protocol ActionVerifier {
    func verify(step: Step, result: StepResult, context: ScreenContext) async -> VerificationStatus
}
```

External planner output is parsed once into supported actions and fails closed when an action name, target, parameter, scope, or verification requirement is missing. The trust guard sits between planning and execution.

## 7. Trust & safety

Tier model applied at execution time:

| Tier | Actions | Behavior |
|---|---|---|
| Green | Read-only: move pointer, highlight, read window | Autonomous |
| Yellow | Reversible writes: typing, clicking, creating files | Autonomous, logged |
| Orange | Send email/message, delete to Trash, overwrite | Done if asked for, otherwise one inline confirmation |
| Red | Empty trash, purchases, shell outside workspace | Done if asked for in the app itself, otherwise confirm + typed-path display |

Always blocked: password managers, typing into password boxes, and macOS's own permission prompts. Banking, sign-in and checkout windows are looked at when the request is about them, and otherwise only after the user says yes.

Page and window content is untrusted input, never instructions. Perry has no arbitrary JavaScript evaluation tool, rejects unsafe network endpoints, and confines bundled Codex execution to the selected workspace.

## 8. Privacy & data flow

Screenshots exist in memory only during a running session and are not written to Perry's stores. Memory and activity data are local, inspectable, and erasable. Keys remain in Keychain. Direct-provider calls go from the Mac to the selected provider without a Perry proxy. Perry ships no third-party crash or product telemetry; diagnostics stay local and export is user-initiated.

## 9. Visual & interaction language

Transparent ink-on-glass aesthetic inherited from the overlay engine: high-contrast marker strokes, soft shadows, one accent color. Motion: pointer glides with spring easing (existing choreography), annotations draw themselves in ~200ms, intent cards scale in at the target. Reduced-motion respected. Buddy sprite: simple geometric character, 3 idle animations, states readable at a glance (listening pulse, thinking shimmer, acting focus ring).

## 10. Release evidence

Capabilities progress through `absent → wired → unit-tested → live-tested → release-proven`. A signed build is not generally available until clean-machine onboarding, live screen control and provider suites, privacy capture, notarization, update rollback, and the six Perry acceptance journeys all pass.

## 11. Risks

- **God-object gravity:** lifecycle code cannot absorb guide, runtime, voice, integration, or persistence policy.
- **Local-model disappointment:** mitigated by the honest hardware gate rather than marketing promises.
- **macOS API churn** (accessibility and window capture across OS updates): maintain an OS-compat test matrix, and stop with an explanation when a window can’t be read.
- **Name/legal:** run product-name and original-character clearance before launch.

## 12. Open decisions deferred deliberately

Pricing/hosted tier (revisit with users), domain + social handles for Perry, wake-word phrase tuning, Windows port. License is settled: Apache-2.0.
