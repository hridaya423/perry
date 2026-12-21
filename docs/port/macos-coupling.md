# Perry macOS coupling

Where the code is tied to macOS, measured on 2026-11-10. Companion to `docs/port/parity.md`.

## Method and classes

Every `.swift` file outside `Tests/` was read for its imports and its use of Apple symbols. Each file gets one class:

- **Logic**: imports only Foundation and Perry packages. A few add a soft Apple dependency with a portable stand-in: Combine (OpenCombine), CryptoKit (swift-crypto), OSLog and `os` (swift-log), Darwin POSIX calls (Glibc on Linux, a rewrite on Windows).
- **Mixed**: real logic plus AppKit, SwiftUI or an OS framework in the same file.
- **UI/OS**: SwiftUI views, AppKit windows, or a thin wrapper over one OS API.

Totals over 347 files: Logic 165, Mixed 66, UI/OS 116. The full per-file table is the appendix.

A Logic file can still depend on a Mixed type. `App/ScreenWorkerService.swift` is Foundation-only but owns `AgentDesktopClient` and `CuaDriverClient` (`App/ScreenWorkerService.swift:69`, `:125-129`). Class describes the file, not its dependency closure.

Every package declares `platforms: [.macOS(.v14)]` only (`Packages/PerryCore/Package.swift`, `Packages/PerryBrain/Package.swift:6`, and the other three). None builds on Linux or Windows today without a manifest change.

## Package verdicts

| Package | Verdict | Blocking files |
|---|---|---|
| PerryCore | Nearly portable. 14 of 16 files are Logic. | `KeychainStore.swift` (Security `SecItem`), `PerryPermissionProbe.swift` (AppKit, AVFoundation, `AXIsProcessTrusted`, `CGPreflightScreenCaptureAccess`) |
| PerryRuntimes | Portable on Linux after Darwin to Glibc. Windows needs path and process rewrites. | `CLIRuntime.swift` (POSIX signals, mac CLI paths at `:135-137`), `WorkspaceFileRuntime.swift` (`Darwin.realpath`, `Darwin.lstat` at `:234-237`), `ExecutionPlan.swift` (CryptoKit) |
| PerryGuide | Portable logic, but its manifest depends on PerryOverlay, which is AppKit. `GuidePlan.swift:3` imports PerryOverlay; a grep finds no overlay type used there. Drop that edge first. | `MemoryStore.swift` (`NLEmbedding.sentenceEmbedding` at `:158`), `WorkspaceUndo.swift` (Darwin), `RoutineReplay.swift` (CryptoKit), `RuntimeLadder.swift` (`CFGetTypeID`), `Packages/PerryGuide/Package.swift:72` |
| PerryBrain | Mostly portable. Model wires, router, agent loop, MCP, threads and prompts are Logic. | `AppleFoundationModelProvider.swift` (FoundationModels), `PersonalDetails.swift` (NaturalLanguage), `ClickGrounder.swift` (CoreImage, ImageIO, UniformTypeIdentifiers), `CodexAppServerProvider.swift` (ImageIO), `MCPLoopbackAuthorizationUserAgent.swift` (Network `NWListener`), `AcpAgentProvider.swift:45` and `CLIRuntime` mac search paths, `perry-mcp/main.swift:21-30` (AF_UNIX socket) |
| PerryOverlay | Not portable. It is the AppKit overlay plus SwiftUI drawing. Geometry helpers are reusable. | `OverlayHost.swift` (click-through `NSWindow`), `CompanionFollower.swift` (`NSEvent` monitors), `GuidanceModels.swift`, `InkLayer.swift`, `CaptionLayer.swift`, `PerryCharacter.swift`, `PerryTypes.swift` (`PerryCursorState` is a SwiftUI `ObservableObject` at `:87`). `CaptionPlacer.swift` is CG geometry only. |
| Helpers/perry-voice | Not portable. FluidAudio Kokoro runs on CoreML and the Apple Neural Engine. | `Helpers/perry-voice/main.swift:1`, `:21-26` |
| App target | 221 files. 57 Logic, 62 Mixed, 102 UI/OS by the rule above. All UI is SwiftUI hosted in AppKit panels. | See appendix |

## Apple-only frameworks

| Framework | Files | Used for |
|---|---|---|
| AppKit | 107 files. Key ones: `App/AppController.swift`, `App/PerryPanel.swift:4-21`, `App/SessionPanelPresenter.swift`, `App/Notch/*`, `App/NotchStatusController.swift`, `App/Shortcuts/KeyEventSource.swift:119-145`, `App/SpatialInputMonitor.swift:43-48`, `App/DemonstrationRecorder.swift:58-69`, `App/ClickAdvanceObserver.swift`, `App/Tools/ScreenTools.swift:159-170`, `Packages/PerryOverlay/Sources/PerryOverlay/OverlayHost.swift:26-39`, `CompanionFollower.swift:62-81` | Panels and windows, `NSScreen` notch geometry, global and local `NSEvent` monitors, `NSWorkspace` app lookup and activation, `NSRunningApplication`, `NSPasteboard`, `NSSound`, `NSImage` crops and rendering, `NSMenu`, `NSOpenPanel`, `NSSavePanel`, `NSAppearance`, activation policy |
| SwiftUI | 75 files: every view under `App/Home`, `App/Settings`, `App/Onboarding`, `App/Notch`, `App/Brain/*Section*`, plus `App/AgentActivityStrip.swift`, `App/GuideControlsView.swift`, `App/IntentCardView.swift`, `App/NotchDialog.swift`, and `Packages/PerryOverlay` drawing | All UI. `@Published` view models (`HomeModel`, `PerryCursorState`) |
| ApplicationServices (AX, CGEvent, CGWindowList) | `App/AXQuery.swift`, `App/AXAppChangeMonitor.swift:92`, `App/MenuBarReader.swift`, `App/AgentDesktopClient.swift`, `App/Talk/LocalTalkObserver.swift:39-86`, `App/Talk/TalkObservationCapture.swift:29`, `App/Tools/DocumentTools.swift:72-76`, `App/Tools/ForegroundWorkerLease.swift:65-66`, `App/Voice/DictationInsertion.swift:181`, `App/Shortcuts/KeyEventSource.swift:66-99`, `App/EnvironmentProbe.swift:208`, `:235`, `App/Tools/AppTools.swift:48`, `App/Browser/ChromeDevTools.swift:83`, `App/Talk/PointerTraceRecorder.swift:99`, `App/Talk/TalkMarks.swift:123`, `App/Permissions/SettingsWindowTracker.swift:73-91`, `Packages/PerryCore/Sources/PerryCore/PerryPermissionProbe.swift:15` | Accessibility tree reads and observers, trust checks, window lists and z-order, the key event tap, synthetic key flags in `App/Tools/UITools.swift:446-449` |
| ScreenCaptureKit | `App/Talk/LocalTalkObserver.swift:4`, `:240-248` | Window screenshot for talk turns |
| CoreGraphics (beyond geometry) | `App/PerrySchedulerController.swift:66` (`CGSessionCopyCurrentDictionary`), `App/Talk/InkAccentSampler.swift`, `App/Tools/ScreenTools.swift:161-170` (`CGImage` crop) | Lock state, pixel sampling, image crop. `AXModels.swift`, `ClickAdvanceMatcher.swift`, `CaptionPlacer.swift`, `DeixisResolver.swift` use only `CGRect` and `CGPoint`, which swift-corelibs-foundation provides. |
| Carbon (HIToolbox) | `App/HotkeyController.swift:107` | `RegisterEventHotKey` for the open hotkey |
| AVFoundation | 22 files: `App/Voice/*`, `App/Realtime/*`, `App/DictationController.swift`, `App/VoiceController.swift:29`, `App/Talk/TalkSpeech.swift`, `App/WakeWordListener.swift`, `App/GuideVoiceCommands.swift`, `App/Onboarding/SetupBeat.swift`, `App/Settings/VoiceSettingsPage.swift`, `Packages/PerryCore/Sources/PerryCore/PerryPermissionProbe.swift` | `AVAudioEngine` capture and playback, voice processing (`App/Realtime/RealtimeVoiceSession.swift:537`), `AVSpeechSynthesizer`, microphone authorization |
| Speech | `App/DictationController.swift:402`, `App/Voice/RecognitionSession.swift`, `App/WakeWordListener.swift:132`, `App/GuideVoiceCommands.swift`, `App/Talk/TalkSpeech.swift`, `App/Voice/DictationInsertion.swift`, `App/Voice/SpeechOutput.swift`, `App/VoiceController.swift` | On-device `SFSpeechRecognizer` for talk, dictation, wake word, guide commands; word timestamps for pointing |
| CoreAudio, AudioToolbox, Accelerate | `App/AudioRouteMonitor.swift`, `App/Voice/MicrophoneDevices.swift`, `App/Voice/MicrophoneLevelMeter.swift`, `App/Voice/MicCapture.swift`, `App/DictationController.swift:193` | Device list and IDs, default-device and mute listeners, vDSP RMS |
| Security | `Packages/PerryCore/Sources/PerryCore/KeychainStore.swift:15-40`, `App/RuntimeExecutableVerifier.swift`, `App/CuaDriverConfiguration.swift:104-111`, `App/ScreenDriverModels.swift`, `App/Tools/PerryMCPSocket.swift` | Keychain secrets, code-signature checks of bundled binaries, random token |
| CryptoKit | `App/Brain/ModelDownloader.swift`, `App/CompositeActionVerifier.swift`, `App/RuntimeExecutableVerifier.swift`, `Packages/PerryBrain/Sources/PerryBrain/OAuth/OAuthClient.swift`, `Packages/PerryBrain/Sources/PerryBrain/Providers/AcpRegistry.swift`, `Packages/PerryGuide/Sources/PerryGuide/RoutineReplay.swift`, `Packages/PerryRuntimes/Sources/PerryRuntimes/ExecutionPlan.swift` | SHA-256 of downloads, plan digests, PKCE |
| ServiceManagement | `App/LoginItem.swift:4-11` | `SMAppService.mainApp` launch at login |
| Sparkle (third party, mac only) | `App/UpdateNoticeController.swift:35`, `:74-80`, `project.yml` | Auto update with EdDSA feed |
| UserNotifications | `App/SystemNotifier.swift:29-106` | Notifications with Approve and Deny actions |
| Intents | `App/SoundPlayer.swift:72` | `INFocusStatusCenter` to mute cues during Focus |
| EventKit | `App/SystemCalendar.swift:33-60` | Read calendar events |
| PDFKit | `App/Tools/DocumentTools.swift:76-80` | Extract text from the open PDF |
| AuthenticationServices | `App/OAuthSignIn.swift:68-114` | `ASWebAuthenticationSession` for OAuth with the `dev.perry.perry` scheme |
| Network | `App/PerrySchedulerController.swift:16`, `Packages/PerryBrain/Sources/PerryBrain/MCP/MCPLoopbackAuthorizationUserAgent.swift` | `NWPathMonitor`, loopback `NWListener` for OAuth redirects |
| NaturalLanguage | `App/SpeechLanguageDetector.swift`, `Packages/PerryBrain/Sources/PerryBrain/Privacy/PersonalDetails.swift`, `Packages/PerryGuide/Sources/PerryGuide/MemoryStore.swift:158` | Language ID, name tagging for redaction, sentence embeddings for memory recall |
| FoundationModels | `Packages/PerryBrain/Sources/PerryBrain/Providers/AppleFoundationModelProvider.swift:6-31` | Apple on-device model, macOS 26+ |
| CoreImage, ImageIO, UniformTypeIdentifiers | `Packages/PerryBrain/Sources/PerryBrain/Grounding/ClickGrounder.swift`, `Packages/PerryBrain/Sources/PerryBrain/Codex/CodexAppServerProvider.swift`, `App/AgentDesktopSnapshot.swift`, `App/Talk/InkAccentSampler.swift`, `App/AppController.swift` | Image decode, resize, encode for model input |
| Metal, IOKit | `App/Brain/MachineProfile.swift:14`, `:41-42` | GPU working set for model fit, battery state |
| QuartzCore | `App/Talk/PointerTraceRecorder.swift`, `App/Talk/RealtimeTalkVoice.swift` | `CACurrentMediaTime` timestamps |
| OSLog, os | `App/PerformanceSampleLog.swift`, `App/Talk/TalkSession.swift`, `App/Brain/LocalBrain.swift`, `App/Voice/KokoroVoice.swift`, `App/WakeWordListener.swift`, `Packages/PerryBrain/Sources/PerryBrain/MCP/MCPConnector.swift:343`, `Packages/PerryBrain/Sources/PerryBrain/Tools/ToolHost.swift`, `Packages/PerryBrain/Sources/PerryBrain/Talk/ToolSurface.swift` | Logging, `OSAllocatedUnfairLock` |
| Combine | 16 files, including `App/SessionController.swift`, `App/Talk/TalkSession.swift`, `App/Home/HomeController.swift`, `App/Home/HomeModel.swift`, `App/Notch/NotchPresence.swift`, `Packages/PerryOverlay/Sources/PerryOverlay/CompanionFollower.swift` | `@Published` state and sinks |
| Darwin | `App/AgentDesktopCommand.swift:193-215`, `App/CuaDriverClient.swift`, `App/Brain/LocalEngine.swift:204`, `Packages/PerryGuide/Sources/PerryGuide/WorkspaceUndo.swift`, `Packages/PerryRuntimes/Sources/PerryRuntimes/CLIRuntime.swift`, `Packages/PerryRuntimes/Sources/PerryRuntimes/WorkspaceFileRuntime.swift:234-237` | Process groups and kill, sockets, `realpath`, `lstat` |
| NSAppleScript (Foundation, mac only) | `App/AgentDesktopClient.swift:451-456` | Ask Finder to rename a file |
| TCC and System Settings URLs | `App/Permissions/PrivacyPane.swift:18-19`, `App/Permissions/GrantMonitor.swift:22-35`, `:118-128` | Open privacy panes, check a grant in a fresh process, relaunch via `/bin/sh` and `open` |
| `com.apple.symbolichotkeys` | `Packages/PerryCore/Sources/PerryCore/SymbolicHotkeys.swift:14` | Detect clashes with system shortcuts |
| Info.plist, bundle layout | `project.yml` (`LSUIElement`, usage strings, URL scheme), `Bundle.main.url(forAuxiliaryExecutable:)` in `App/Brain/BrainController.swift:622`, `:664`, `App/Voice/KokoroVoice.swift:62`, `:178` | Accessory app, permission prompts, helper lookup |

## Large App types the port must share

Difficulty: **Low** means the logic is already behind closures or ports and the file touches no platform API. **Medium** means a few direct platform calls to move behind a port. **High** means the type is built around a platform API.

| Type | Lines | Difficulty | Specific couplings | Existing seam |
|---|---|---|---|---|
| `SessionController` (`App/SessionController.swift:291`) | 713 | Low | Combine `ObservableObject` and `@Published state` (`:292`). No AppKit. | The whole type is a pure state machine. Move it to a package as is. |
| `CommandRouter` (`App/CommandRouter.swift:6`) | 157 | Low | Calls `AppController` directly. `decide` is already a static pure function (`:44-77`). | `decide` |
| `AgentCoordinator` (`App/Tools/AgentCoordinator.swift:67`) | 618 | Low to Medium | `ToolApprovalPresenter.present` (`:439`) reaches the notch UI. `ScreenCrop.jpeg` uses `NSImage` and `NSBitmapImageRep` (`App/Tools/ScreenTools.swift:161-170`), called at `:395`. Depends on `ScreenWorkerService` and `ForegroundWorkerLease`. | Init takes closures for provider, memory and prompt environment (`App/AppSubsystems.swift:427-456`) |
| `ForegroundTaskController` (`App/ForegroundTaskController.swift:12`) | 681 + 356 | Medium | `NotchPresentation.shared.present` with the SwiftUI `AgentActivityStripView` (`:420`). Concrete `VoiceController` for `voice.speak` (`:164-210`, `:457`). `PerryCursorState` from PerryOverlay (`:33`). `SoundPlayer` (`NSSound`). | `Hooks` struct (`:13-30`) |
| `BackgroundTaskController` (`App/BackgroundTaskController.swift:9`) | 948 | Low | Imports AppKit but uses only `ToolApprovalPresenter.headline` (`:677`), a string helper. Workspace paths under Application Support. | `Hooks` struct (`:15`) |
| `GuideSessionCoordinator` (`App/GuideSessionCoordinator.swift:9`) | 644 + 119 | Medium | `NotchPresentation.shared` with SwiftUI `GuideControlsView` (`:240-241`, `:327`, `:381`). `AXCoordinateConverter.appKitPoint` flips coordinates for AppKit (`:380`). `NSWorkspace` and `NSRunningApplication` to activate the target app (`:582-585`). `GuideVoiceCommands` uses Speech. `ClickAdvanceObserver` uses `NSEvent`. | `GuideSessionOutput` and `GuideSessionContext` protocols (`App/GuideSessionPorts.swift:23`, `:49`); the engine is the `GuideEngine` actor in PerryGuide |
| `TalkSession` (`App/Talk/TalkSession.swift:18`) | 741 + 165 | Medium | `CGPreflightScreenCaptureAccess` (`:295`). Owns `PointerTraceRecorder` (`:70`, `NSEvent.mouseLocation`, `CGWindowList`). Writes `PerryCursorState` voice and buddy states throughout (`:155-455`). `TalkMarks` draws through the overlay. OSLog. | `Services` struct for input, output, capture, run, guide, stop (`:35-60`); `TalkSpeechInput` and `TalkSpeechOutput` protocols (`App/Talk/TalkSpeech.swift:9-23`) |
| `VoiceController` (`App/VoiceController.swift:12`) | 540 + 379 + 220 | High | `NSObject` with `AVSpeechSynthesizerDelegate` (`:29`, `:174`). `SFSpeechRecognizer`. `NSWorkspace.frontmostApplication` for dictation target (`:191-194`). `NSPasteboard` for muted replies. Owns `PushToTalkController` (CGEvent tap), `AudioRouteMonitor` (CoreAudio), `WakeWordListener` (Speech), `NeuralSpeechPlayer` (`AVAudioEngine`). | `Hooks` struct (`:13`) |
| `HomeController` and `HomeModel` (`App/Home/HomeController.swift:9`, `App/Home/HomeModel.swift`) | 616 + 258 | Low to Medium | `NotchPresentation.shared.showsInteraction` (`:163`). `HomeModel` is a SwiftUI `ObservableObject`. | Closures for answer provider, stop, lists (`App/AppSubsystems.swift:481-547`) |
| `BrainController` (`App/Brain/BrainController.swift:9`) | 718 | Low to Medium | `NSImage` renders the vision probe image (`:255-270`). `NSWorkspace.open` for sign-in URLs (`:105`). Bundle lookup of `perry-mcp` (`:622`, `:664`). Builds `AppleFoundationModelProvider` (`:639`). | Router, providers and probes already live in PerryBrain |
| `ScreenWorkerService` (`App/ScreenWorkerService.swift:64`) | 410 | High by dependency | Foundation-only itself. Every worker is an `AgentDesktopClient` with a `CuaDriverClient` fallback (`:125-129`), both macOS binaries. | Actor with leases and scopes; the client is the seam to replace |
| `AgentDesktopClient` (`App/AgentDesktopClient.swift:27`) | 1011 | High | Wraps the macOS-only `agent-desktop` CLI. AX fallbacks, `NSAppleScript` Finder rename (`:451`), CGEvent key names. | `ScreenDriverModels.swift` types |
| `EnvironmentProbe` (`App/EnvironmentProbe.swift:8`) | 257 | Medium | `NSWorkspace` frontmost app, `NSRunningApplication`, `CGWindowListCopyWindowInfo` (`:208`, `:235`). | Loader closures from `LaunchOverrides` |
| `AppController` and `AppSubsystems` (`App/AppController.swift:12`, `App/AppSubsystems.swift:12`) | 375 + 651 | High, but replaceable | `NSApplicationDelegate`, activation policy, sleep and screen notifications, global click monitor (`App/AppController.swift:116-243`). They are the composition root; each port writes its own. | Lazy wiring of the types above |

## External processes

| Process | Owner files | How it starts | Protocol |
|---|---|---|---|
| `agent-desktop` (bundled, `App/Resources/AgentDesktop/bin`) | `App/AgentDesktopConfiguration.swift:20-52`, `App/AgentDesktopCommand.swift:25-32`, `:193-215`, `App/AgentDesktopClient.swift` | One process per command: `agent-desktop <command> <flags> --session <id> [-- payload]`. A warm-up runs `snapshot --app <name> -i --session perry-warmup`. Host process groups are killed by session. | CLI arguments in, one JSON document on stdout. Commands seen: `snapshot`, `click`, `double-click`, `right-click`, `type`, `press`, `scroll`, `drag`, `screenshot`, `list-windows`, `get`, `focus`, `permissions` |
| `cua-driver` (bundled, `App/Resources/CuaDriver/bin`, with `capabilities.yaml`) | `App/CuaDriverConfiguration.swift:30-122`, `App/CuaDriverClient.swift:108`, `:368-372`, `:430-464`, `App/CuaCapabilityManifest.swift` | Long-lived `cua-driver mcp --direct --embedded --host-bundle-id <id>`. Signature checked before launch. | MCP JSON-RPC over stdio, `tools/call` with tools such as `start_session`, `type_text`. Background input first, foreground retry when refused (`:439-440`) |
| Codex runtime (bundled, `App/Resources/CodexRuntime/bin`) | `Packages/PerryBrain/Sources/PerryBrain/Codex/CodexAppServerProcess.swift:34-52`, `:126-177`, `CodexAppServerProvider.swift`, `CodexAccount.swift`, `JSONRPCConnection.swift`, `App/RuntimeCatalog.swift` | `codex app-server` with about 20 `--disable` flags (shell, browser, computer use, plugins, hooks), its own `CODEX_HOME`, a filtered environment, and a restart budget. | JSON-RPC over stdio: `initialize`, `account/read`, `account/login/start`, `account/rateLimits/read`, `thread/start`, `turn/start`, `turn/interrupt`, notifications `turn/completed`, `thread/tokenUsage/updated` |
| `llama-server` (bundled with ggml dylibs, `App/Resources/LocalEngine`) | `App/Brain/LocalEngine.swift:14`, `:73-99`, `:125`, `:186-215`, `App/Brain/LocalBrain.swift` | `llama-server --model ... [--mmproj ...] --host 127.0.0.1 --port <free> --api-key-file <file> [--sleep-idle-seconds n]` plus sampling and draft-model flags. Port found with a Darwin socket. | OpenAI-compatible HTTP on loopback with a bearer key |
| Claude Code CLI (user installed) | `Packages/PerryBrain/Sources/PerryBrain/Providers/ClaudeCodeProvider.swift:42-148`, `Packages/PerryRuntimes/Sources/PerryRuntimes/CLIRuntime.swift:59`, `:120-164` | `claude -p --output-format stream-json --input-format stream-json --verbose --include-partial-messages --tools "" --strict-mcp-config --setting-sources "" --no-session-persistence --permission-mode dontAsk [--system-prompt] [--model] [--effort] [--mcp-config <json> --allowedTools <list>]` in a temp working directory. Status via `claude auth status`. Found at `/opt/homebrew/bin/claude` or `~/.local/bin/claude`. | Stream-JSON lines over stdio. Perry tools reach it through `perry-mcp` |
| `perry-mcp` (built into the bundle) | `Packages/PerryBrain/Sources/perry-mcp/main.swift:6-83`, `App/Tools/PerryMCPSocket.swift:34-101`, `App/Tools/MCPSocketLifecycle.swift`, `App/Brain/BrainController.swift:622`, `:664` | Launched by Claude Code or an ACP agent as an MCP stdio server, with `PERRY_MCP_SOCKET` and `PERRY_MCP_TOKEN`. | MCP over stdio on one side. On the other, a token line then newline-delimited JSON over an AF_UNIX socket at `<support>/perry-mcp.sock` |
| `perry-voice` (built into the bundle) | `Helpers/perry-voice/main.swift`, `App/Voice/KokoroVoice.swift:60-215` | `perry-voice --models <dir> [--install] [--legacy]`. Idle exit after a timeout. | One JSON request per line on stdin `{text, voice, speed}`. Reply is a JSON header line `{bytes, rate}` or `{error}` followed by raw 16-bit little-endian PCM |
| ACP agents (registry) | `Packages/PerryBrain/Sources/PerryBrain/Providers/AcpAgentProvider.swift:104-242`, `AcpRegistry.swift:6-108` | `npx -y <package>`, `uvx <package>`, or a downloaded binary unpacked with `/usr/bin/tar`. PATH gains `~/.local/bin`, `/opt/homebrew/bin`, `/usr/local/bin`, `~/.npm-global/bin`, `~/.bun/bin`. | ACP JSON-RPC over stdio: `initialize`, `session/new`, `session/prompt`, `session/update`, `session/request_permission` |
| Custom MCP servers | `Packages/PerryBrain/Sources/PerryBrain/MCP/MCPConnector.swift:334-360`, `App/CustomConnectors.swift:269` | Absolute path, or `/usr/bin/env <command>`. URL connectors use `HTTPMCPTransport` (`:188`) instead. | MCP JSON-RPC over stdio or HTTP |
| Perry itself, for permission checks | `App/Permissions/GrantMonitor.swift:22-35`, `App/PerryApp.swift:35-38` | Re-runs its own executable with a check flag and a pane name. | JSON `{"granted": bool}` on stdout |
| Relaunch | `App/Permissions/GrantMonitor.swift:118-128` | `/bin/sh -c "sleep 1; /usr/bin/open <bundle>"` | None |

## Appendix: every file

Generated from imports and symbol counts, then corrected by hand for thin OS wrappers and geometry-only files.

### App/(root)

Logic 40, Mixed 28, UI/OS 41.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `App/AXAppChangeMonitor.swift` | 133 | ApplicationServices | UI/OS | AXObserver app-change notifications |
| `App/AXQuery.swift` | 43 | ApplicationServices | UI/OS | AX attribute reads |
| `App/AgentActivityStrip.swift` | 379 | AppKit Combine SwiftUI | UI/OS | SwiftUI views |
| `App/AgentActivityStripState.swift` | 185 | Combine | Logic | soft dep: Combine |
| `App/AgentDesktopClient.swift` | 1011 | AppKit ApplicationServices | Mixed | agent-desktop + AX fallbacks, CGEvent keys |
| `App/AgentDesktopCommand.swift` | 246 | Darwin | Logic | spawns agent-desktop; POSIX process groups |
| `App/AgentDesktopConfiguration.swift` | 74 | AppKit | Mixed |  |
| `App/AgentDesktopSnapshot.swift` | 294 | AppKit ImageIO | Mixed |  |
| `App/AppController.swift` | 375 | AppKit Combine SwiftUI UniformTypeIdentifiers | Mixed |  |
| `App/AppSubsystems.swift` | 651 | AppKit Combine SwiftUI | Mixed |  |
| `App/AudioRouteMonitor.swift` | 207 | CoreAudio | UI/OS | CoreAudio default device and mute listeners |
| `App/BackgroundTaskContextStore.swift` | 224 | - | Logic |  |
| `App/BackgroundTaskControlScope.swift` | 67 | - | Logic |  |
| `App/BackgroundTaskController.swift` | 948 | AppKit | Mixed |  |
| `App/BackgroundTaskLaunchGate.swift` | 52 | - | Logic |  |
| `App/BackgroundTaskRecoveryNotice.swift` | 29 | - | Logic |  |
| `App/ClickAdvanceObserver.swift` | 37 | AppKit | UI/OS | NSEvent global click monitor |
| `App/CommandRouter.swift` | 157 | - | Logic |  |
| `App/CompactConversationView.swift` | 305 | AppKit Combine SwiftUI | UI/OS | SwiftUI root of the notch |
| `App/CompleteErasureCoordinator.swift` | 307 | - | Logic |  |
| `App/CompleteErasurePrompt.swift` | 13 | - | Logic |  |
| `App/CompositeActionVerifier.swift` | 121 | CryptoKit | Logic | soft dep: CryptoKit |
| `App/ComputerAction.swift` | 161 | - | Logic |  |
| `App/CuaCapabilityManifest.swift` | 99 | AppKit | Mixed |  |
| `App/CuaDriverClient.swift` | 877 | AppKit Darwin | Mixed | spawns cua-driver MCP; NSRunningApplication |
| `App/CuaDriverConfiguration.swift` | 127 | Security | Mixed | SecStaticCode identity |
| `App/CuaWindowState.swift` | 221 | - | Logic |  |
| `App/CustomConnectors.swift` | 325 | AppKit | Mixed |  |
| `App/CustomConnectorsSection.swift` | 188 | SwiftUI | UI/OS | SwiftUI views |
| `App/DebugActivityFixture.swift` | 82 | - | Logic |  |
| `App/DebugLaunchSeams.swift` | 311 | AppKit Combine | UI/OS | Debug launch flags |
| `App/DebugStateFixtures.swift` | 258 | AppKit | UI/OS | Debug fixtures |
| `App/DemonstrationRecorder.swift` | 218 | AppKit | Mixed |  |
| `App/DiagnosticsExporter.swift` | 77 | AppKit | UI/OS | NSSavePanel |
| `App/DiagnosticsReporter.swift` | 146 | - | Logic |  |
| `App/DictationController.swift` | 425 | AVFoundation CoreAudio Speech | Mixed |  |
| `App/EnvironmentProbe.swift` | 257 | AppKit | Mixed | NSWorkspace frontmost app, CGWindowList |
| `App/ExecutionFinalizer.swift` | 142 | - | Logic |  |
| `App/FailureDrill.swift` | 19 | - | Logic |  |
| `App/FailureNotice.swift` | 63 | AppKit | UI/OS | notch dialog |
| `App/ForegroundTaskController+Routine.swift` | 356 | - | Logic |  |
| `App/ForegroundTaskController.swift` | 681 | AppKit | Mixed |  |
| `App/GuideControlsView.swift` | 163 | AppKit Combine SwiftUI | UI/OS | SwiftUI controls |
| `App/GuideDrillRecorder.swift` | 56 | - | Logic |  |
| `App/GuideFinalizer.swift` | 56 | - | Logic |  |
| `App/GuideSessionBridge.swift` | 133 | AppKit | Mixed |  |
| `App/GuideSessionCoordinator+FullPath.swift` | 119 | - | Logic |  |
| `App/GuideSessionCoordinator.swift` | 644 | AppKit | Mixed |  |
| `App/GuideSessionPorts.swift` | 53 | AppKit | Mixed |  |
| `App/GuideVoiceCommands.swift` | 111 | AVFoundation Speech | Mixed |  |
| `App/GuideWorkerSession.swift` | 140 | - | Logic |  |
| `App/HotkeyController.swift` | 151 | AppKit Carbon.HIToolbox | UI/OS | Carbon RegisterEventHotKey |
| `App/IconViews.swift` | 263 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/InkButtonStyle.swift` | 259 | SwiftUI | UI/OS | SwiftUI views |
| `App/IntegrationConnections.swift` | 150 | - | Logic |  |
| `App/IntegrationRow.swift` | 348 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/IntentCardPresenter.swift` | 89 | AppKit | UI/OS | NotchPresentation plus NSWorkspace focus return |
| `App/IntentCardView.swift` | 174 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/LaunchOverrides.swift` | 21 | - | Logic |  |
| `App/LoginItem.swift` | 14 | ServiceManagement | UI/OS | SMAppService |
| `App/MaintenanceCoordinator.swift` | 304 | AppKit | Mixed |  |
| `App/MenuBarReader.swift` | 35 | ApplicationServices | UI/OS | AX menu bar read |
| `App/NotchConfirmation.swift` | 39 | SwiftUI | UI/OS | SwiftUI confirmation |
| `App/NotchDialog.swift` | 224 | SwiftUI | UI/OS | SwiftUI dialog |
| `App/NotchPresentation.swift` | 137 | AppKit SwiftUI | UI/OS | SwiftUI presenter, NSPopUpButton menu |
| `App/NotchStatusController.swift` | 199 | AppKit | UI/OS | NSPanel strip |
| `App/OAuthCoordinator.swift` | 418 | AppKit | Mixed |  |
| `App/OAuthCredentials.swift` | 202 | - | Logic |  |
| `App/OAuthSignIn.swift` | 122 | AppKit AuthenticationServices | UI/OS | ASWebAuthenticationSession |
| `App/PerformanceSampleLog.swift` | 211 | OSLog | Logic | soft dep: OSLog |
| `App/PerryApp.swift` | 60 | SwiftUI | UI/OS | SwiftUI App entry |
| `App/PerryCursorState+Guide.swift` | 67 | AppKit | Mixed |  |
| `App/PerryErasureErasers.swift` | 610 | - | Logic |  |
| `App/PerryPanel.swift` | 33 | AppKit | UI/OS | NSPanel subclass |
| `App/PerryPreferences.swift` | 154 | - | Logic |  |
| `App/PerrySchedulerController.swift` | 95 | CoreGraphics Network | Mixed | NWPathMonitor, CGSessionCopyCurrentDictionary |
| `App/PerryTheme.swift` | 111 | AppKit SwiftUI | UI/OS | NSColor/SwiftUI tokens |
| `App/PushToTalkController.swift` | 169 | AppKit | UI/OS | fn/Caps Lock hold over CGEventFlags |
| `App/RemoteIntegrationCatalog.swift` | 364 | - | Logic |  |
| `App/RemoteIntegrationClient.swift` | 287 | - | Logic |  |
| `App/RemoteIntegrationWrites.swift` | 212 | - | Logic |  |
| `App/RoutineLibraryController.swift` | 239 | AppKit | Mixed |  |
| `App/RoutineOffer.swift` | 59 | SwiftUI | UI/OS | SwiftUI offer |
| `App/RoutineReviewView.swift` | 187 | AppKit Combine SwiftUI | UI/OS | SwiftUI review |
| `App/RoutineRunCopy.swift` | 37 | - | Logic |  |
| `App/RunHandle.swift` | 46 | - | Logic |  |
| `App/RuntimeCatalog.swift` | 38 | - | Logic |  |
| `App/RuntimeExecutableVerifier.swift` | 124 | CryptoKit Security | Mixed | SecStaticCode signature check |
| `App/RuntimeInventory.swift` | 187 | - | Logic |  |
| `App/RuntimeSetup.swift` | 106 | - | Logic |  |
| `App/ScreenDriverModels.swift` | 224 | Security | Mixed | SecCode identity types |
| `App/ScreenGuideTreeReader.swift` | 99 | - | Logic |  |
| `App/ScreenWorkerService.swift` | 410 | - | Logic |  |
| `App/SessionController.swift` | 713 | Combine | Logic | soft dep: Combine |
| `App/SessionPanelPresenter.swift` | 282 | AppKit SwiftUI | UI/OS | NSPanel placement for notch |
| `App/SoundPlayer.swift` | 75 | AppKit Intents | UI/OS | NSSound, INFocusStatusCenter |
| `App/SpatialInputMonitor.swift` | 136 | AppKit | UI/OS | NSEvent drag monitors for circle-to-ask |
| `App/SpatialSelectionController.swift` | 101 | AppKit | Mixed |  |
| `App/SpeechLanguageDetector.swift` | 20 | NaturalLanguage | UI/OS | NLLanguageRecognizer |
| `App/StatusMenuController.swift` | 105 | AppKit | UI/OS | NSMenu |
| `App/SuggestionController.swift` | 179 | CoreGraphics | Logic | imports CoreGraphics but uses no CG symbol |
| `App/SystemCalendar.swift` | 108 | EventKit | UI/OS | EventKit |
| `App/SystemCalendarRow.swift` | 76 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/SystemNotifier.swift` | 122 | UserNotifications | UI/OS | UNUserNotificationCenter with actions |
| `App/TaskQuestionView.swift` | 45 | SwiftUI | UI/OS | SwiftUI views |
| `App/TypedActionRouter.swift` | 64 | - | Logic |  |
| `App/UpdateNoticeController.swift` | 89 | AppKit Sparkle | UI/OS | Sparkle |
| `App/VoiceController.swift` | 540 | AVFoundation AppKit ApplicationServices Speech | Mixed |  |
| `App/WakeWordListener.swift` | 240 | AVFoundation Speech os | Mixed |  |

### App/Brain

Logic 6, Mixed 2, UI/OS 7.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `App/Brain/AcpAgentSection.swift` | 143 | SwiftUI | UI/OS | SwiftUI views |
| `App/Brain/BrainChoiceSection.swift` | 109 | SwiftUI | UI/OS | SwiftUI views |
| `App/Brain/BrainController.swift` | 718 | AppKit | Mixed | NSImage icons, NSWorkspace |
| `App/Brain/CloudBrainList.swift` | 128 | SwiftUI | UI/OS | SwiftUI views |
| `App/Brain/ConversationLearner.swift` | 72 | - | Logic |  |
| `App/Brain/LocalBenchmark.swift` | 131 | - | Logic |  |
| `App/Brain/LocalBrain.swift` | 193 | os | Logic | soft dep: os |
| `App/Brain/LocalBrainView.swift` | 195 | SwiftUI | UI/OS | SwiftUI views |
| `App/Brain/LocalEngine.swift` | 219 | AppKit Darwin | Mixed | spawns llama-server; Darwin sockets for port |
| `App/Brain/LocalEngineProvider.swift` | 49 | - | Logic |  |
| `App/Brain/LocalModelList.swift` | 83 | SwiftUI | UI/OS | SwiftUI views |
| `App/Brain/MachineProfile.swift` | 63 | IOKit IOKit.ps Metal | UI/OS | Metal working set, IOKit power source |
| `App/Brain/ModelDownloader.swift` | 194 | CryptoKit | Logic | soft dep: CryptoKit |
| `App/Brain/ModelProfiles.swift` | 72 | - | Logic |  |
| `App/Brain/ModelProfilesSection.swift` | 197 | SwiftUI | UI/OS | SwiftUI views |

### App/Browser

Logic 0, Mixed 3, UI/OS 0.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `App/Browser/BrowserLane.swift` | 203 | AppKit | Mixed |  |
| `App/Browser/BrowserTools.swift` | 464 | AppKit | Mixed |  |
| `App/Browser/ChromeDevTools.swift` | 285 | AppKit | Mixed | CGWindowList, browser profile paths, CDP WebSocket |

### App/Home

Logic 1, Mixed 2, UI/OS 8.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `App/Home/BackgroundTasksView.swift` | 318 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Home/HistoryView.swift` | 246 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Home/HomeController.swift` | 616 | AppKit Combine SwiftUI | Mixed |  |
| `App/Home/HomeConversationView.swift` | 538 | AppKit SwiftUI | UI/OS | SwiftUI thread view |
| `App/Home/HomeHoverIntent.swift` | 80 | - | Logic |  |
| `App/Home/HomeModel.swift` | 258 | Combine SwiftUI | Mixed |  |
| `App/Home/HomeView.swift` | 472 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Home/NotchWorkspaceView.swift` | 708 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Home/PerryEditorView.swift` | 189 | SwiftUI | UI/OS | SwiftUI views |
| `App/Home/WhatsNewView.swift` | 63 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Home/WorkspaceComponents.swift` | 176 | SwiftUI | UI/OS | SwiftUI views |

### App/Notch

Logic 0, Mixed 0, UI/OS 8.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `App/Notch/NotchExpansion.swift` | 11 | SwiftUI | UI/OS | ObservableObject flag |
| `App/Notch/NotchEyes.swift` | 240 | AppKit SwiftUI | UI/OS | SwiftUI eyes, NSPanel |
| `App/Notch/NotchGeometry.swift` | 58 | AppKit | UI/OS | NSScreen notch insets |
| `App/Notch/NotchLayout.swift` | 90 | AppKit | UI/OS | notch sizes from NSScreen |
| `App/Notch/NotchListeningView.swift` | 125 | SwiftUI | UI/OS | SwiftUI views |
| `App/Notch/NotchPeekView.swift` | 255 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Notch/NotchPresence.swift` | 305 | AppKit Combine SwiftUI | UI/OS | NSEvent monitors, per-screen NSPanels |
| `App/Notch/NotchShape.swift` | 54 | SwiftUI | UI/OS | SwiftUI Shape |

### App/Onboarding

Logic 1, Mixed 3, UI/OS 8.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `App/Onboarding/FirstGoalBeat.swift` | 183 | SwiftUI | UI/OS | SwiftUI views |
| `App/Onboarding/HelloGreetingView.swift` | 215 | SwiftUI | UI/OS | SwiftUI views |
| `App/Onboarding/InterviewBeat.swift` | 425 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Onboarding/InterviewListener.swift` | 70 | AppKit SwiftUI | UI/OS | speech listener for interview |
| `App/Onboarding/InterviewMemory.swift` | 65 | AppKit SwiftUI | Mixed |  |
| `App/Onboarding/InterviewModel.swift` | 368 | AppKit SwiftUI | Mixed |  |
| `App/Onboarding/OnboardingBeats.swift` | 353 | SwiftUI | UI/OS | SwiftUI views |
| `App/Onboarding/OnboardingCoordinator.swift` | 107 | AppKit Combine | Mixed |  |
| `App/Onboarding/OnboardingDirector.swift` | 170 | - | Logic |  |
| `App/Onboarding/OnboardingNotchView.swift` | 75 | SwiftUI | UI/OS | SwiftUI views |
| `App/Onboarding/OnboardingParts.swift` | 316 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Onboarding/SetupBeat.swift` | 442 | AVFoundation SwiftUI | UI/OS | SwiftUI beat |

### App/Permissions

Logic 0, Mixed 1, UI/OS 5.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `App/Permissions/AppBundleDragView.swift` | 127 | AppKit SwiftUI | UI/OS | NSView drag source of the app bundle |
| `App/Permissions/GrantMonitor.swift` | 130 | AppKit | Mixed |  |
| `App/Permissions/PermissionGuideCoordinator.swift` | 211 | AppKit Combine SwiftUI | UI/OS | permission flow, opens panes |
| `App/Permissions/PermissionHelperPanel.swift` | 195 | AppKit SwiftUI | UI/OS | NSPanel beside System Settings |
| `App/Permissions/PrivacyPane.swift` | 36 | AppKit | UI/OS | x-apple.systempreferences URLs |
| `App/Permissions/SettingsWindowTracker.swift` | 119 | AppKit | UI/OS | locates System Settings window via CGWindowList and AX |

### App/Realtime

Logic 1, Mixed 7, UI/OS 1.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `App/Realtime/OpenAICompatibleRealtimeVoiceTransport.swift` | 344 | AVFoundation | Mixed |  |
| `App/Realtime/RealtimeProvider.swift` | 117 | - | Logic |  |
| `App/Realtime/RealtimeTaskLedger.swift` | 82 | AVFoundation | Mixed |  |
| `App/Realtime/RealtimeVoiceAudioIngress.swift` | 44 | AVFoundation | Mixed |  |
| `App/Realtime/RealtimeVoiceModels.swift` | 143 | AVFoundation | Mixed |  |
| `App/Realtime/RealtimeVoicePipeline.swift` | 354 | AVFoundation | Mixed |  |
| `App/Realtime/RealtimeVoiceResponses.swift` | 378 | AVFoundation | Mixed |  |
| `App/Realtime/RealtimeVoiceSection.swift` | 123 | SwiftUI | UI/OS | SwiftUI views |
| `App/Realtime/RealtimeVoiceSession.swift` | 1015 | AVFoundation | Mixed |  |

### App/Settings

Logic 0, Mixed 0, UI/OS 10.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `App/Settings/AppsSettingsPage.swift` | 89 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Settings/BrainSettingsPage.swift` | 97 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Settings/DictationSettingsPage.swift` | 160 | SwiftUI | UI/OS | SwiftUI views |
| `App/Settings/GeneralSettingsPage.swift` | 79 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Settings/PrivacySettingsPage.swift` | 148 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Settings/SettingsPage.swift` | 405 | SwiftUI | UI/OS | SwiftUI views |
| `App/Settings/ShortcutsSettingsPage.swift` | 105 | SwiftUI | UI/OS | SwiftUI views |
| `App/Settings/VoiceKeyCapture.swift` | 78 | AppKit | UI/OS | NSWorkspace/NSPasteboard key capture |
| `App/Settings/VoiceSettingsPage.swift` | 320 | AVFoundation AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Settings/YouSettingsPage.swift` | 228 | AppKit SwiftUI | UI/OS | SwiftUI views |

### App/Shortcuts

Logic 1, Mixed 0, UI/OS 4.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `App/Shortcuts/Gesture.swift` | 162 | AppKit | UI/OS | key codes and CGEventFlags model |
| `App/Shortcuts/KeyEventSource.swift` | 157 | AppKit | UI/OS | CGEvent tap and NSEvent monitors |
| `App/Shortcuts/ShortcutCheck.swift` | 77 | SwiftUI | UI/OS | SwiftUI try-it check |
| `App/Shortcuts/ShortcutRecorder.swift` | 344 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `App/Shortcuts/ShortcutRole.swift` | 102 | - | Logic |  |

### App/Talk

Logic 2, Mixed 4, UI/OS 5.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `App/Talk/InkAccentSampler.swift` | 48 | CoreGraphics ImageIO | UI/OS | CGImage pixel sampling |
| `App/Talk/LocalTalkObserver.swift` | 292 | AppKit ApplicationServices ScreenCaptureKit | UI/OS | AX tree, CGWindowList, ScreenCaptureKit screenshot |
| `App/Talk/ModifierHoldMonitor.swift` | 181 | AppKit | UI/OS | modifier hold/tap state machine over KeyEventSource |
| `App/Talk/PointerTraceRecorder.swift` | 116 | AppKit QuartzCore | UI/OS | NSEvent.mouseLocation, CGWindowList, CACurrentMediaTime |
| `App/Talk/RealtimeTalkVoice.swift` | 322 | QuartzCore | Mixed |  |
| `App/Talk/TalkContext.swift` | 50 | - | Logic |  |
| `App/Talk/TalkMarks.swift` | 147 | AppKit | Mixed |  |
| `App/Talk/TalkObservationCapture.swift` | 63 | ApplicationServices | UI/OS | AXIsProcessTrusted gate |
| `App/Talk/TalkSession+Ask.swift` | 165 | - | Logic |  |
| `App/Talk/TalkSession.swift` | 741 | AppKit Combine OSLog | Mixed |  |
| `App/Talk/TalkSpeech.swift` | 252 | AVFoundation AppKit Speech | Mixed |  |

### App/Tools

Logic 4, Mixed 8, UI/OS 2.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `App/Tools/AgentCoordinator.swift` | 618 | AppKit | Mixed |  |
| `App/Tools/AgentObservationStore.swift` | 143 | - | Logic |  |
| `App/Tools/AppToolHost.swift` | 88 | AppKit | Mixed |  |
| `App/Tools/AppTools.swift` | 67 | AppKit | Mixed |  |
| `App/Tools/DocumentTools.swift` | 86 | ApplicationServices PDFKit | Mixed | AX kAXDocument, PDFKit |
| `App/Tools/DrawTools.swift` | 198 | AppKit | Mixed |  |
| `App/Tools/ForegroundWorkerLease.swift` | 74 | ApplicationServices CoreGraphics | UI/OS | AX and Screen Recording preflight |
| `App/Tools/IntegrationBackendAdapter.swift` | 115 | - | Logic |  |
| `App/Tools/MCPSocketLifecycle.swift` | 90 | - | Logic |  |
| `App/Tools/PerryMCPSocket.swift` | 308 | Security | Mixed | AF_UNIX socket server; SecRandom token |
| `App/Tools/ScreenTools.swift` | 278 | AppKit | Mixed |  |
| `App/Tools/ToolApprovalPresenter.swift` | 77 | AppKit | UI/OS | approval card |
| `App/Tools/ToolWorkerContext.swift` | 16 | - | Logic |  |
| `App/Tools/UITools.swift` | 718 | AppKit | Mixed |  |

### App/Voice

Logic 1, Mixed 4, UI/OS 3.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `App/Voice/DictationInsertion.swift` | 220 | AVFoundation AppKit ApplicationServices Speech | Mixed | AX focused value, NSRunningApplication |
| `App/Voice/KokoroVoice.swift` | 220 | os | Logic | spawns perry-voice |
| `App/Voice/MicCapture.swift` | 76 | AVFoundation Accelerate AudioToolbox | UI/OS | AVAudioEngine tap, vDSP RMS |
| `App/Voice/MicrophoneDevices.swift` | 85 | AVFoundation AudioToolbox CoreAudio | UI/OS | CoreAudio device list |
| `App/Voice/MicrophoneLevelMeter.swift` | 55 | AVFoundation CoreAudio | UI/OS | CoreAudio level |
| `App/Voice/NeuralSpeech.swift` | 342 | AVFoundation | Mixed |  |
| `App/Voice/RecognitionSession.swift` | 264 | AVFoundation Speech | Mixed |  |
| `App/Voice/SpeechOutput.swift` | 379 | AVFoundation AppKit ApplicationServices Speech | Mixed |  |

### Helpers

Logic 0, Mixed 0, UI/OS 1.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `Helpers/perry-voice/main.swift` | 60 | FluidAudio | UI/OS | FluidAudio Kokoro (CoreML/ANE) |

### PerryBrain (PerryBrain)

Logic 53, Mixed 3, UI/OS 2.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `Packages/PerryBrain/Sources/PerryBrain/BrainModelDefaults.swift` | 27 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Codex/CodexAccount.swift` | 120 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Codex/CodexAppServerProcess.swift` | 266 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Codex/CodexAppServerProvider.swift` | 559 | ImageIO | Mixed | ImageIO image resize |
| `Packages/PerryBrain/Sources/PerryBrain/Codex/JSONRPCConnection.swift` | 227 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/ConversationContext.swift` | 272 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Grounding/ClickGrounder.swift` | 208 | CoreGraphics CoreImage CoreImage.CIFilterBuiltins ImageIO UniformTypeIdentifiers | Mixed | CoreImage, ImageIO |
| `Packages/PerryBrain/Sources/PerryBrain/HTTPStreaming.swift` | 198 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/JSONValue.swift` | 107 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Local/ModelFit.swift` | 247 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/MCP/MCPAuthorization.swift` | 293 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/MCP/MCPConnector.swift` | 453 | OSLog | Logic | soft dep: OSLog |
| `Packages/PerryBrain/Sources/PerryBrain/MCP/MCPLoopbackAuthorizationUserAgent.swift` | 117 | Network | UI/OS | NWListener loopback OAuth redirect |
| `Packages/PerryBrain/Sources/PerryBrain/MCP/MCPOAuthSession.swift` | 101 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/MCP/MCPScope.swift` | 17 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/MCP/MCPServer.swift` | 154 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/ModelTypes.swift` | 226 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/OAuth/OAuthClient.swift` | 117 | CryptoKit | Logic | soft dep: CryptoKit |
| `Packages/PerryBrain/Sources/PerryBrain/Perrys/MemoryFiles.swift` | 64 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Perrys/PerryStore.swift` | 178 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Perrys/SuggestionEngine.swift` | 40 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Privacy/PersonalDetails.swift` | 209 | NaturalLanguage | Mixed | NLTagger names |
| `Packages/PerryBrain/Sources/PerryBrain/Privacy/RedactingProvider.swift` | 100 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Prompt/MemoryExtraction.swift` | 139 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Prompt/ProfileExtraction.swift` | 71 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Prompt/PromptAssembler.swift` | 288 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Providers/AcpAgentProvider.swift` | 315 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Providers/AcpRegistry.swift` | 136 | CryptoKit | Logic | soft dep: CryptoKit |
| `Packages/PerryBrain/Sources/PerryBrain/Providers/AgentTurn.swift` | 92 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Providers/AnthropicWire.swift` | 174 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Providers/AppleFoundationModelProvider.swift` | 86 | FoundationModels | UI/OS | FoundationModels |
| `Packages/PerryBrain/Sources/PerryBrain/Providers/ClaudeCodeProvider.swift` | 224 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Providers/GeminiWire.swift` | 137 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Providers/HTTPModelProvider.swift` | 146 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Providers/OpenAIChatWire.swift` | 148 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Providers/OpenAIResponsesWire.swift` | 162 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Providers/ProviderPreset.swift` | 104 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Providers/ToolImageMessages.swift` | 33 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Router/LocalServerDiscovery.swift` | 101 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Router/ModelCapabilityProbe.swift` | 109 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Router/ProviderDecorator.swift` | 26 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Router/ProviderRouter.swift` | 152 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Setup/SetupAdvisor.swift` | 90 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Talk/DeixisResolver.swift` | 177 | CoreGraphics | Logic | CGPoint/CGRect/CGVector only |
| `Packages/PerryBrain/Sources/PerryBrain/Talk/InlineMarkupParser.swift` | 129 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Talk/Pronunciation.swift` | 61 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Talk/SentenceChunker.swift` | 81 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Talk/SpeechText.swift` | 95 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Talk/TalkPrompt.swift` | 52 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Talk/ToolSurface.swift` | 55 | OSLog | Logic | soft dep: OSLog |
| `Packages/PerryBrain/Sources/PerryBrain/ThreadStore.swift` | 418 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Tools/AgentLoop.swift` | 334 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Tools/FileTools.swift` | 419 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Tools/IntegrationTools.swift` | 154 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Tools/MemoryTools.swift` | 94 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Tools/PerryTools.swift` | 173 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Tools/ToolConsent.swift` | 63 | - | Logic |  |
| `Packages/PerryBrain/Sources/PerryBrain/Tools/ToolHost.swift` | 218 | OSLog os | Logic | soft dep: OSLog os |

### PerryBrain (perry-brain-smoke)

Logic 1, Mixed 0, UI/OS 0.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `Packages/PerryBrain/Sources/perry-brain-smoke/main.swift` | 271 | - | Logic |  |

### PerryBrain (perry-mcp)

Logic 1, Mixed 0, UI/OS 0.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `Packages/PerryBrain/Sources/perry-mcp/main.swift` | 86 | - | Logic | AF_UNIX socket client via POSIX calls |

### PerryCore (PerryCore)

Logic 14, Mixed 0, UI/OS 2.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `Packages/PerryCore/Sources/PerryCore/ActionPolicy.swift` | 115 | - | Logic |  |
| `Packages/PerryCore/Sources/PerryCore/ActivityLog.swift` | 221 | - | Logic |  |
| `Packages/PerryCore/Sources/PerryCore/DictationBackup.swift` | 83 | - | Logic |  |
| `Packages/PerryCore/Sources/PerryCore/DictationLearning.swift` | 40 | - | Logic |  |
| `Packages/PerryCore/Sources/PerryCore/EndOfTurnDetector.swift` | 141 | - | Logic |  |
| `Packages/PerryCore/Sources/PerryCore/IntegrationDescriptor.swift` | 44 | - | Logic |  |
| `Packages/PerryCore/Sources/PerryCore/KeychainStore.swift` | 89 | Security | UI/OS | SecItem |
| `Packages/PerryCore/Sources/PerryCore/NetworkEndpointPolicy.swift` | 48 | - | Logic |  |
| `Packages/PerryCore/Sources/PerryCore/PerryPermissionProbe.swift` | 72 | AVFoundation AppKit | UI/OS | AXIsProcessTrusted, CGPreflightScreenCaptureAccess, AVCaptureDevice |
| `Packages/PerryCore/Sources/PerryCore/PersistedFileLoader.swift` | 120 | - | Logic |  |
| `Packages/PerryCore/Sources/PerryCore/PersistenceError.swift` | 34 | - | Logic |  |
| `Packages/PerryCore/Sources/PerryCore/SymbolicHotkeys.swift` | 37 | - | Logic |  |
| `Packages/PerryCore/Sources/PerryCore/TaskID.swift` | 39 | - | Logic |  |
| `Packages/PerryCore/Sources/PerryCore/TranscriptStore.swift` | 377 | - | Logic |  |
| `Packages/PerryCore/Sources/PerryCore/TrustGuard.swift` | 154 | - | Logic |  |
| `Packages/PerryCore/Sources/PerryCore/VoiceConfiguration.swift` | 296 | - | Logic |  |

### PerryGuide (PerryGuide)

Logic 21, Mixed 1, UI/OS 0.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `Packages/PerryGuide/Sources/PerryGuide/AXModels.swift` | 177 | CoreGraphics | Logic | CGRect/CGPoint only; swift-corelibs-foundation has them |
| `Packages/PerryGuide/Sources/PerryGuide/AppSkillLibrary.swift` | 173 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/ClickAdvanceMatcher.swift` | 63 | CoreGraphics | Logic | CGRect/CGPoint only |
| `Packages/PerryGuide/Sources/PerryGuide/GuideEngine.swift` | 444 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/GuidePlan.swift` | 424 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/GuideSupport.swift` | 87 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/IntentCard.swift` | 51 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/LearnedRoutine.swift` | 486 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/MemoryStore.swift` | 355 | NaturalLanguage | Mixed | NaturalLanguage embeddings or tagging |
| `Packages/PerryGuide/Sources/PerryGuide/ResumableTaskRunner.swift` | 165 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/RoutineReplay.swift` | 229 | CryptoKit | Logic | soft dep: CryptoKit |
| `Packages/PerryGuide/Sources/PerryGuide/RuntimeLadder.swift` | 286 | CoreFoundation | Logic | CFGetTypeID for JSON bools |
| `Packages/PerryGuide/Sources/PerryGuide/TaskCoordinator.swift` | 652 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/TaskNotification.swift` | 36 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/TaskPlan.swift` | 45 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/TaskRecord.swift` | 369 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/TaskStore.swift` | 353 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/WakeWordGate.swift` | 27 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/WorkspaceActionJournal.swift` | 249 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/WorkspaceExecutionJournal.swift` | 261 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/WorkspaceRunJournal.swift` | 70 | - | Logic |  |
| `Packages/PerryGuide/Sources/PerryGuide/WorkspaceUndo.swift` | 227 | Darwin | Logic | Darwin file identity |

### PerryOverlay (PerryOverlay)

Logic 1, Mixed 0, UI/OS 9.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `Packages/PerryOverlay/Sources/PerryOverlay/CaptionLayer.swift` | 190 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `Packages/PerryOverlay/Sources/PerryOverlay/CaptionPlacer.swift` | 84 | CoreGraphics | Logic | CGRect/CGSize only |
| `Packages/PerryOverlay/Sources/PerryOverlay/CompanionFollower.swift` | 292 | AppKit Combine SwiftUI | UI/OS | NSEvent cursor tracking |
| `Packages/PerryOverlay/Sources/PerryOverlay/GhostCursor.swift` | 42 | SwiftUI | UI/OS | SwiftUI views |
| `Packages/PerryOverlay/Sources/PerryOverlay/GuidanceModels.swift` | 280 | AppKit | UI/OS | NSColor/NSScreen guidance models |
| `Packages/PerryOverlay/Sources/PerryOverlay/InkLayer.swift` | 450 | AppKit SwiftUI | UI/OS | SwiftUI views |
| `Packages/PerryOverlay/Sources/PerryOverlay/InkStroke.swift` | 223 | SwiftUI | UI/OS | SwiftUI path drawing |
| `Packages/PerryOverlay/Sources/PerryOverlay/OverlayHost.swift` | 209 | AppKit SwiftUI | UI/OS | click-through NSWindow per screen |
| `Packages/PerryOverlay/Sources/PerryOverlay/PerryCharacter.swift` | 578 | SwiftUI | UI/OS | SwiftUI character drawing |
| `Packages/PerryOverlay/Sources/PerryOverlay/PerryTypes.swift` | 219 | SwiftUI | UI/OS | SwiftUI state and types |

### PerryRuntimes (PerryRuntimes)

Logic 16, Mixed 0, UI/OS 0.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `Packages/PerryRuntimes/Sources/PerryRuntimes/ActionPolicyTable.swift` | 142 | - | Logic |  |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/AgentRuntime.swift` | 46 | - | Logic |  |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/BYOKAgentEndpoint.swift` | 13 | CoreFoundation | Logic | imports CoreFoundation, no CF symbol |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/CLIRuntime.swift` | 284 | Darwin | Logic | Process, POSIX signals |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/CodexRuntime.swift` | 157 | - | Logic |  |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/DirectAIProvider.swift` | 39 | - | Logic |  |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/DoSupervisor.swift` | 527 | - | Logic |  |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/ExecutableActionDecoding.swift` | 321 | - | Logic |  |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/ExecutionApprovalGrant.swift` | 165 | - | Logic |  |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/ExecutionApprovalRegistry.swift` | 38 | - | Logic |  |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/ExecutionPlan.swift` | 440 | CryptoKit | Logic | soft dep: CryptoKit |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/PlanDecodingFields.swift` | 46 | - | Logic |  |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/RuntimeStatus.swift` | 87 | - | Logic |  |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/RuntimeTypes.swift` | 119 | - | Logic |  |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/WorkspaceFilePlanFabricator.swift` | 59 | - | Logic |  |
| `Packages/PerryRuntimes/Sources/PerryRuntimes/WorkspaceFileRuntime.swift` | 1019 | Darwin | Logic | Darwin realpath/lstat |

### PerryRuntimes (perry-demo)

Logic 1, Mixed 0, UI/OS 0.

| File | Lines | Apple imports beyond Foundation | Class | Coupling note |
|---|---|---|---|---|
| `Packages/PerryRuntimes/Sources/perry-demo/PerryDemo.swift` | 95 | - | Logic |  |

