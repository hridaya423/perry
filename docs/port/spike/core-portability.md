# Core packages on Linux and Windows: portability spike

Date: 2026-11-11. Scope: PerryCore, PerryRuntimes, PerryBrain and PerryGuide, built with the swift.org toolchain. PerryOverlay is out of scope; PerryGuide no longer needs it off macOS (see "Changes that touch macOS").

The patch is `core-portability.patch` in this folder. It applies to the current working tree with `git apply --check` (verified). It also edits one line in `AgentLoopTests.swift`, a file with uncommitted changes from the owner. If that file changes, the patch hunk for it must be redone.

## Toolchains

| Machine | Toolchain | Notes |
|---|---|---|
| macOS (reference) | Apple Swift 6.4 (swiftlang-6.4.0.34.1) | MacBook `swift --version`; the macOS build and test run used the Mac mini, same version. |
| Linux | Swift 6.4.2-RELEASE, `swift:6.4.2` Docker image, x86_64, Ubuntu 26.04.1 LTS | Ran in the native dockerd of the WSL Ubuntu distro on the Windows PC. |
| Windows | Swift 6.4.2-RELEASE (+assertions), x86_64-unknown-windows-msvc | VS Build Tools 2022 and 2026, Windows SDK 10.0.26100. |

6.4.2 is the release closest to the Mac's 6.4.

The winget install of the Windows toolchain failed. The installer reported `Error 0x80070070: Failed to set end of file`, which is "disk full": C: had 644 MB free. I unpacked the bundle's MSI cabinets to `D:\perry-port-spike\Swift` with `msiexec /a` instead. Two private assemblies (`FoundationXML`, `swiftRegexBuilder`) live in the IDE MSI, so I added them by hand. A clean install on a machine with free space should not need this.

## Results

The test counts are test cases, not assertions. "Excluded" means compiled out on that OS by the patch.

| Package | macOS (patched) | Linux build | Linux tests | Windows build | Windows tests |
|---|---|---|---|---|---|
| PerryCore | 74 run, 0 fail | yes | 74 run, 1 fail | yes | 74 run, 1 fail |
| PerryRuntimes | 101 run, 0 fail | yes | 101 run, 3 fail | yes | 68 run, 8 fail; 33 excluded |
| PerryBrain | 440 run, 0 fail, 2 skip | yes | 430 run, 14 fail, 7 skip; 10 excluded | yes | 430 compiled: 360 pass, 30 fail, 7 skip, 4 crash, 29 not run (crash aborted their class); 10 excluded |
| PerryGuide | 277 run, 1 fail | yes | 277 run, 3 fail | yes | 277 run, 38 fail |

Without the patch, all four packages fail to build on both systems. The first error is `KeychainStore.swift:2:8: error: no such module 'Security'`. PerryGuide also stops at `CaptionLayer.swift:1:8: error: no such module 'AppKit'` in PerryOverlay.

The PerryBrain Windows numbers come from one `swift test --filter` run per test class. A whole-suite run dies at the first `fatalError` (see FileManager below). The Linux whole-suite run also hung on a stub, and the per-class run located it.

The one macOS failure is `testKeychainRoundTrip`, which returned `-25308` (errSecInteractionNotAllowed). The login keychain is locked in an SSH session. The Security code path is unchanged by the patch.

### Why each test fails

PerryCore, both OSes: `TranscriptStoreTests.testDeleteFailureKeepsEntriesVisibleForRetry` sets a folder to mode 0o555 and expects deletion to fail. Windows does not enforce POSIX mode bits. The Linux container runs as root, which ignores them. This is an assumption in the test.

PerryRuntimes, Linux:

- `testRenameRejectsChangedSourceIdentity` and `testMoveToTrashRejectsReplacedSourceIdentity`: real portability bug. Delete-then-recreate reuses the inode on ext4, so the `(st_dev, st_ino)` approval check accepts a replaced file. I confirmed the reuse on plain WSL ext4: inode 206457 both times.
- `testInheritedOutputDescriptorCannotOutliveTheDeadline`: Foundation `Process` difference. The error text did not contain "output". I did not isolate the root cause.

PerryRuntimes, Windows: all 8 failures are tests that run `/bin/sh` scripts or `/bin/sleep` as fake CLIs. Windows cannot execute them. These are POSIX-only fixtures. The 33 excluded tests are `CLIProcessLifetimeTests` (13, all `/bin/sh`) and `TypedWorkspaceFileRuntimeTests` (20, stubbed runtime).

PerryBrain, Linux (14):

- 11 are a real portability bug in Foundation semantics. `FileManager.replaceItemAt(_:withItemAt:)` creates a missing destination on Darwin but throws "file doesn't exist" in corelibs. Every first save fails in MemoryFiles (4), PerryStore (3), ToolConsentStore (2) and ToolExecutorCore (2).
- 1 (`HTTPStreamingTests`) is a FoundationNetworking defect combined with a stub. The test's URLProtocol delivers one byte per `didLoad`. Async `data(for:)` returned only `"l"`, the last byte.
- 2 (`PersonalDetailsTests`, `RedactingToolProviderTests`) come from the NLTagger stub. Person names are not redacted.

PerryBrain, Windows: 30 failures and 4 crashes.

- 27 failures are POSIX-only fixtures: 24 Codex tests hard-code `/usr/bin/python3`, and the AcpAgent, ClaudeCode and MCPConnector tests launch `#!/usr/bin/env python3` scripts.
- 3 failures match Linux: the streaming defect and the two NLTagger-stub tests.
- 4 crashes: `Foundation/FileManager.swift:540: Fatal error: replaceItemAt(_:withItemAt:backupItemName:options:) is not yet implemented`. These kill the test process, and 29 more tests in those classes never run.

PerryGuide, Linux (3): the keychain stub, the NLEmbedding stub (`testRelevantFactsComeFirst`) and the inode-reuse bug (`testRenameInverseConflictsWhenItemWasReplaced`).

PerryGuide, Windows (38): 35 are the WorkspaceFileRuntime stub ("workspace runtime binding is unavailable", "Trash directory binding is unavailable"). One each comes from the keychain stub and the NLEmbedding stub. The last one is my FileManager-based identity shim, which did not detect a replaced file.

Skips: 2 live-network tests skip on every OS. Off Apple platforms the patch also skips the 4 loopback-OAuth tests and one AcpRegistry download test. The loopback stub throws before the browser callback, so one test waited forever. That run timed out (exit 124) on both OSes. The download test is skipped because corelibs `URLSession.download(for:)` traps on Linux when a URLProtocol stub completes the task.

## Stubs and shims in the patch

Each stub compiles and fails closed, or degrades. None of them is production quality.

| # | Stub | Behavior now | Real implementation: Windows | Real implementation: Linux |
|---|---|---|---|---|
| 1 | `KeychainStore` | Throws `unhandled(-4)` | Credential Manager (`CredWriteW`/`CredReadW`) or DPAPI | Secret Service over D-Bus (libsecret); a policy for headless hosts |
| 2 | `PerryPermissionProbe` | Returns false / `.notDetermined` | No accessibility-trust model; microphone privacy settings; capture consent | AT-SPI, xdg-desktop-portal ScreenCast, PipeWire |
| 3 | `PlatformImageCodec` (ClickGrounder decode, crop, resize, JPEG; Codex PNG transcode) | Decode returns nil; grounding reports an unreadable screenshot | WIC | libjpeg-turbo + libpng, or libvips |
| 4 | NLTagger person names (`PersonalDetails`) | Finds no names. Privacy redaction is weaker. | No OS API; bundled NER model (for example ONNX) | Same |
| 5 | NLEmbedding ranking (`MemoryStore`) | Falls back to recency order | Local sentence-embedding model | Same |
| 6 | Loopback OAuth receiver (Network `NWListener`) | Throws `browserUnavailable` | Winsock listener or SwiftNIO | POSIX socket listener or SwiftNIO |
| 7 | WorkspaceFileRuntime syscalls on Windows | All return -1 (ENOSYS); `realpath` returns nil | `NtCreateFile` with a `RootDirectory` handle, `FILE_ID_INFO`, `SetFileInformationByHandle` rename without replace, `FlushFileBuffers` | Not stubbed; see the identity bug |
| 8 | `perry-mcp` on Windows | Exits with "not implemented" | AF_UNIX via Winsock (Windows 10 1803+) or named pipes | Works after two type fixes |
| 9 | HTTP streaming (`HTTPStreaming.lines`) | Downloads the whole body, then yields it. No token streaming. | URLSessionDataDelegate stream or AsyncHTTPClient | Same |
| 10 | `FileHandle.bytes.lines` | Thread-based line reader; drops empty lines | Keep, or a pipe reader on Dispatch I/O | Same |
| 11 | OSLog `Logger`, `OSAllocatedUnfairLock` | `Logger` writes to stderr; the lock wraps `NSLock` | swift-log with an ETW backend | swift-log with a journald backend |
| 12 | Process kill on Windows | `OpenProcess` + `TerminateProcess`. No process groups, so descendants survive. | Job objects with kill-on-close | Native |
| 13 | `renameatx_np` on Linux | `renameat2` through `@_silgen_name` | n/a | A small C target |
| 14 | `F_SETNOSIGPIPE` | Skipped off Darwin | n/a | Ignore SIGPIPE explicitly. `MCPConnector` already ignores it process-wide, but only once a connector exists. |
| 15 | WorkspaceUndo `lstat` on Windows | FileManager attributes (`systemNumber`, `systemFileNumber`) | `GetFileInformationByHandleEx(FileIdInfo)` | n/a |
| 16 | `requireWorkspace` path check on Windows | Accepts `/x` and `C:/x` | A real Windows path model (drive, UNC, `\\?\`) | n/a |
| 17 | `ProcessInfo.ThermalState`, `CGVector` | Local definitions | Real thermal source if needed | Same |

## Foundation behavior differences found

- URLSession: types moved to `FoundationNetworking`, so 20 files need a guarded import. `bytes(for:)` does not exist. Async `data(for:)` lost all but the last chunk from a URLProtocol (Linux and Windows). `download(for:)` traps with a URLProtocol stub (Linux).
- Process: Windows cannot run shebang scripts (`NSCocoaErrorDomain Code=3584`, `WindowsError Code=2`). Windows has no process groups. One Linux deadline test behaves differently.
- FileManager: `replaceItemAt` throws on Linux when the destination is missing. It is a `fatalError` on Windows. Windows ignores POSIX mode bits on folders.
- File identity: ext4 reuses an inode number at once, while APFS does not. Code that treats `(dev, ino)` as identity is unsound on Linux.
- Paths: on Windows, `URL.path` for a real absolute path is `C:/...`. Code that tests `hasPrefix("/")` rejects it but accepts drive-relative `/tmp/...`. Hard-coded `/usr/bin:/bin`, `/bin/zsh`, `Library/Application Support` and `/opt/homebrew/bin/claude` paths are macOS-only.
- JSON: corelibs has no public `CFGetTypeID`/`CFBooleanGetTypeID`. The patch tells booleans apart with `objCType == "c"`. The JSON and planner tests pass with it on both OSes.
- `CharacterSet`: `alphanumerics.inverted` followed by `remove(charactersIn:)` traps in corelibs ("Immutable character set passed to mutable function"). The patch builds the equivalent set without mutation.
- Strings: `enumerateSubstrings(options: .byWords)` is unavailable ("Enumeration by words isn't supported in swift-corelibs-foundation"). The patch splits on non-letters and non-digits, which differs from ICU word breaking.
- `ProcessInfo.thermalState` and `CGVector` do not exist.
- XCTest: `fulfillment(of:)` needs an explicit `timeout:`.
- Date, Swift `Regex`, `NSRegularExpression` and Swift concurrency: no differences observed in these tests.

## New dependencies

| Package | Version resolved | License | Why |
|---|---|---|---|
| swift-crypto | 4.5.2 | Apache-2.0 | SHA-256 in place of CryptoKit. Linked only on Linux and Windows. On macOS, `import CryptoKit` stays. |
| swift-asn1 | 1.7.4 | Apache-2.0 | Transitive dependency of swift-crypto. |

SwiftPM still resolves and fetches both packages on macOS, so the first macOS build needs network access. AGENTS.md requires approval for new third-party dependencies; this spike adds them only in the patch.

## Changes that touch macOS

The rest of the patch is behind `#if` and leaves macOS untouched. These lines compile on macOS too:

- `DictationLearning.swift`: separators become `alphanumerics ∪ quotes`, inverted. This is the same set as before.
- `CFGetTypeID(n) == CFBooleanGetTypeID()` moves into `NSNumber.isJSONBoolean`, which runs the same call on Darwin.
- `PerryPermissionProbe.swift`: removes a self-import of `PerryCore` and adds `import Foundation`.
- `perry-mcp/main.swift`: `src.baseAddress!` instead of an optional.
- `AgentLoopTests.swift`: `timeout: .infinity`, which equals the Darwin default.
- `Package.swift`: the swift-crypto dependency. PerryOverlay becomes a macOS-only dependency of PerryGuide. PerryGuide imports it but uses none of its types.

Evidence: on the Mac mini, the patched packages built with tests and gave the macOS column above.

## Remaining work for production quality

These are estimates for the four packages only, in engineer-weeks:

| Item | Weeks |
|---|---|
| Keychain on Windows and Linux | 1 to 2 |
| Image codec (WIC; libjpeg/libpng) | 1 to 2 |
| NER for privacy redaction, with parity tests against NLTagger | 2 to 4 |
| Sentence embeddings | 1 to 2 |
| Loopback listener | 0.5 |
| WorkspaceFileRuntime on Windows (handle-relative NT calls, file IDs) | 2 to 3 |
| Safe file identity on Linux (`statx` birth time, or open-by-handle) | 1 |
| Job objects and process-tree kill on Windows | 1 |
| Real HTTP streaming off Apple | 1 to 2 |
| Replace `replaceItemAt` with a portable atomic swap | 0.5 |
| Path-semantics audit (ExecutionPlan, workspace paths, CLI locators, PATH, support folders) | 2 to 3 |
| Port the POSIX test fixtures (python3, `/bin/sh`) | 1 to 2 |
| CI on three OSes | 1 |
| Permission model per OS | 1 |
| **Total** | **about 17 to 28** |

This excludes everything above the engine: capture, accessibility, overlay, input, and the app. Those layers are larger and are macOS-only today.

## Is "one Swift engine on three operating systems" a bad idea?

The goal "behavior is identical" is false today, and compiling does not make it true. The evidence:

1. Foundation on Linux and Windows is a different implementation, and its gaps appear at run time. `replaceItemAt` is a `fatalError` on Windows. Perry would crash on its first memory, consent or Perry-store save. On Linux, the same call throws where Darwin succeeds. URLSession dropped streamed data and trapped on downloads in tests. A `CharacterSet` call that is valid on macOS traps on Linux. Each of these compiled cleanly.
2. Safety checks rest on Darwin semantics, and they weaken without an error. The `(dev, ino)` approval check accepts a replaced file on ext4. `renameatx_np`, `F_SETNOSIGPIPE` and process-group kill have no direct equivalents. Only the tests found the inode bug.
3. Key features depend on Apple frameworks with no Swift equivalent elsewhere: NLTagger (privacy redaction), NLEmbedding, FoundationModels, Network and ImageIO. Replacements will be different models and libraries. Behavior will differ by design, and redaction quality becomes a per-OS risk.
4. The domain model is macOS-shaped: AX role strings such as `AXButton`, bundle IDs, Apple chip names in `MachineProfile`, `appleIntelligenceAvailable`, and POSIX paths. A shared engine shares these assumptions, not portable behavior.
5. The Windows toolchain is heavy. The installer is 2.1 GB. Private side-by-side assemblies must be present, or `swift-build.exe` fails with exit code 14001. Cold builds took about ten minutes. `swift --version` once took five minutes on a loaded machine.

The counter-evidence is strong too. The pure logic (plans, approvals, agent loop, routing, prompts, JSON, journals) compiled with small changes. On Linux, 854 of 882 run tests passed, with 21 failures and 7 skips. Every failure maps to a named stub, a test assumption, or a specific Foundation or filesystem difference. A shared Swift engine is feasible if the claim changes from "identical behavior" to "shared logic behind explicit per-OS platform services". It also needs CI on all three OSes and a budget for Foundation workarounds.

## Reproduce

Work files on the Windows PC are in `D:\perry-port-spike` (17 GB): logs in `out-*`, the toolchain in `Swift`, and per-class Windows logs in `out-wb2`. C: was full during this spike, so nothing lives in `C:\Users\mukes\perry-port-spike`. To remove the leftovers: delete `D:\perry-port-spike`, run `docker volume rm perry-spike-work` and `docker rmi swift:6.4.2` inside the WSL Ubuntu distro.

The spike pulled the 4.2 GB `swift:6.4.2` image twice into the Ubuntu dockerd, whose disk is a VHDX file on C:. The image disappeared between the two pulls. During the spike, another job's render cache (`%TEMP%\vrf-cache\hyperframes`) filled C: to 0 bytes, and sshd dropped connections. Later, someone freed C: to about 107 GB.
