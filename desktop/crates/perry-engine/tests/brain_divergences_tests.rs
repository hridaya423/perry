use perry_engine::brain::local::engine::{LLAMA_SERVER_CPU_PINS, LLAMA_SERVER_PINS, binary_name};
use perry_engine::brain::runtimes::{
    CODEX_RUNTIME_PINS, CODEX_RUNTIME_VERSION, RuntimeAuthenticationCommand, RuntimePin, codex_binary_sha256,
};

const DIVERGENCES: [(&str, &str); 29] = [
    (
        "App/Brain/BrainController.swift:174",
        "A look for coding agents that finishes after a newer one started, or after setup stopped, is dropped. Swift applied whichever finished last, so a slow sign-in check could replace the answer from Check again.",
    ),
    (
        "Packages/PerryRuntimes/Sources/PerryRuntimes/CLIRuntime.swift:59",
        "The `claude auth status` and `codex login status` checks get 60 s on Windows (cli_runtime::LOGIN_STATUS_TIMEOUT), where Defender can hold back a new executable's first run far past Swift's 3 s. Linux keeps 3 s.",
    ),
    (
        "Packages/PerryBrain/Sources/PerryBrain/Prompt/PromptAssembler.swift:96",
        "The system prompt, the local-model line and the memory prompt name this computer (`perry_core::machine::COMPUTER`): \"the user's computer\", \"on this computer\" and \"a computer assistant\" on Windows and Linux. Swift says Mac; the Mac build keeps it.",
    ),
    (
        "Packages/PerryBrain/Sources/PerryBrain/Prompt/PromptAssembler.swift:205",
        "The no-brain answer (`PromptAssembler::NO_BRAIN_ANSWER`) offers a brain that runs on this computer instead of Apple Intelligence, which exists only on the Mac. The Mac build keeps Swift's sentence.",
    ),
    (
        "App/Brain/BrainController.swift:405",
        "With ChatGPT chosen and no signed-in account, a request the router cannot place gets the no-brain answer (Connect ChatGPT). Swift gave it only for signedOut; with no bundled Codex to ask (a Linux or Windows build without CodexRuntime) the account stays unknown, and the router's \"selected model is unavailable\" left the person nowhere to go.",
    ),
    (
        "App/RuntimeExecutableVerifier.swift:70",
        "Claude Code counts as Anthropic's only through perry-platform CodeIdentity. Windows checks the Authenticode signer \"Anthropic, PBC\" through the system CodeIdentity the app now passes in; claude.exe 2.1.325 win32-x64 carries that signature with a DigiCert timestamp. Linux binaries carry no signature, so Linux trusts a binary only when its size and SHA-256 match the per-version manifest Anthropic publishes (perry_platform::claude_release).",
    ),
    (
        "App/RuntimeExecutableVerifier.swift:40",
        "The Codex and Claude Code verifiers are passed into RuntimeCliDefinition::production; E2 owns RuntimeExecutableVerifier.",
    ),
    (
        "Packages/PerryRuntimes/Sources/PerryRuntimes/CodexRuntime.swift:8",
        "The pinned Codex binary hash is per system (CODEX_RUNTIME_PINS, 0.158.0): Windows x64 and arm64 from the .exe.tar.gz assets, Linux x64 and arm64 from the musl archives.",
    ),
    (
        "App/Brain/LocalEngineInstaller.swift:5",
        "llama-server b11927 uses the Vulkan builds on Windows and Linux (x64 and arm64); the CPU builds are pinned but unused. The Windows archive holds llama-server.exe beside llama-server-impl.dll at its root; the Linux archive holds it under llama-b11927/.",
    ),
    (
        "App/RuntimeInventory.swift:163",
        "The Mac bundles Codex; the Windows and Linux packages do not. Connect ChatGPT downloads the pinned Codex for this system (CODEX_RUNTIME_PINS), checks the archive's and the program's SHA-256, refuses entries or links that leave the folder, and unpacks it into <data>/Codex/<version>, apart from Codex's own home <data>/CodexRuntime; then sign-in starts. Until then ChatGPT reports NeedsSignIn, not NotInstalled. Lookup (codex_executable): that folder, then resources/CodexRuntime/bin/codex (.exe on Windows), never PATH.",
    ),
    (
        "App/RuntimeSetup.swift:97",
        "Swift reads an empty record list as unchecked, which on the Mac only happens when the look fails, because Codex is bundled. Windows and Linux bundle no coding agent, so a finished look can find none. RuntimeSetupSnapshot::looked tells the two apart: a finished look with no record shows the agent as not installed; a failed or stopped look leaves every agent unchecked.",
    ),
    (
        "App/Brain/LocalBrain.swift:112",
        "The Mac bundles llama-server; the Windows and Linux packages do not. Setting up the on-device brain downloads the pinned b11927 Vulkan build for this system (LLAMA_SERVER_PINS), checks the archive's SHA-256, refuses entries or links that leave the folder, and unpacks it into <data>/Engine/b11927 beside the models. Lookup: that folder, then resources/LocalEngine/llama-server (.exe on Windows), never PATH.",
    ),
    (
        "App/RuntimeSetup.swift:62",
        "Copyable sign-in commands are PowerShell on Windows ($env:NAME='value'; & 'exe' 'arg'); Linux keeps the POSIX /usr/bin/env form.",
    ),
    (
        "App/Brain/ModelDownloader.swift:27",
        "The default free space is perry_platform::machine_probe::free_space, the bytes free to this user on the volume, in place of volumeAvailableCapacityForImportantUsage, which can also count purgeable space. Off Windows and Linux it is unknown and the check is skipped.",
    ),
    (
        "App/Brain/LocalBrain.swift:119",
        "free_disk_bytes takes the free-space function; without one it reports 0, as Swift does when the volume query fails.",
    ),
    (
        "App/Brain/MachineProfile.swift:52",
        "MemoryPressureMonitor reads a stream of levels. On Windows and Linux, system_memory_pressure samples perry_platform::machine_probe::memory_pressure (available memory, plus Linux's PSI stall share) on an interval, where the Mac's dispatch source is pushed by the kernel.",
    ),
    (
        "App/Brain/MachineProfile.swift:14",
        "The working set is the GPU's memory capped at RAM when the probe reports one, else three quarters of RAM. The chip is parsed from the processor name, so a PC reports generation 0. Windows and Linux report no GPU core count and no low-power mode; Windows reports no thermal state, which reads as nominal.",
    ),
    (
        "AppTests/MachineProfileTests.swift:11",
        "The profile test reads SystemMachineProbe and asserts memory and working set as Swift does. A PC has no Apple chip and no GPU core count, so generation and GPU cores are not asserted positive; FixedMachineProbe tests cover the chip and thermal mapping.",
    ),
    (
        "App/Brain/LocalEngine.swift:177",
        "A stale server from a crashed Perry is reaped only on Linux, after /proc/<pid>/exe matches the binary, with SIGTERM through perry_platform::process::terminate. Windows needs nothing: the launcher's job object dies with Perry.",
    ),
    (
        "App/Brain/LocalEngine.swift:68",
        "The willTerminate observer becomes Drop: dropping the last LocalEngine handle stops the server and deletes its key file.",
    ),
    ("App/Brain/LocalEngine.swift:203", "findFreePort binds a std TcpListener to 127.0.0.1:0."),
    (
        "AppTests/LocalEngineTests.swift:71",
        "The key file check uses perry_platform::private_file::is_owner_only on every system, plus the 0600 mode on Unix.",
    ),
    (
        "App/Brain/BrainController.swift:256",
        "The capability probe image draws its digits with a 5 by 7 bitmap font in the same 500 by 120 box, not with AppKit text.",
    ),
    ("App/Brain/BrainController.swift:692", "smokeTest, a DEBUG lab hook, is not ported."),
    (
        "App/Brain/BrainController.swift:677",
        "The default Codex provider is found in BrainOptions.resources; without a resources directory there is no ChatGPT provider.",
    ),
    (
        "App/Brain/LocalEngineProvider.swift:12",
        "\"(on this Mac)\" and the other \"this Mac\" strings name the computer through `perry_core::machine`: \"this Mac\" on macOS, \"this computer\" elsewhere.",
    ),
    (
        "AppTests/BrainControllerTests.swift:320",
        "The ChatGPT default test passes a Codex provider that never starts, because the Swift test host bundles Codex.",
    ),
    (
        "AppTests/ModelDownloaderTests.swift:6",
        "The URLProtocol stub is a loopback HTTP server reached through ModelDownloader.host; the Hugging Face tree URL is asserted on the default host.",
    ),
    (
        "AppTests/BrainControllerTests.swift:257",
        "The live ChatGPT test is ignored by default and also needs PERRY_LIVE_CODEX_RESOURCES, the folder that holds CodexRuntime/bin.",
    ),
];

#[test]
fn every_e12_divergence_cites_a_swift_line_that_exists() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    assert!(repo.join("App").is_dir(), "the Swift tree must sit beside desktop/ (test-on-pc.sh ships it)");
    for (citation, _) in DIVERGENCES {
        let (file, line) = citation.split_once(':').unwrap();
        let source = std::fs::read_to_string(repo.join(file)).unwrap_or_else(|_| panic!("{citation} does not exist"));
        assert!(source.lines().count() >= line.parse().unwrap(), "{citation} does not exist");
    }
}

fn targets(pins: &[RuntimePin]) -> Vec<(&str, &str)> {
    pins.iter().map(|pin| (pin.os, pin.arch)).collect()
}

const SYSTEMS: [(&str, &str); 4] =
    [("windows", "x86_64"), ("windows", "aarch64"), ("linux", "x86_64"), ("linux", "aarch64")];

#[test]
fn every_windows_and_linux_system_has_pinned_runtimes() {
    for system in SYSTEMS {
        assert!(targets(CODEX_RUNTIME_PINS).contains(&system), "Codex {system:?}");
        assert!(targets(LLAMA_SERVER_PINS).contains(&system), "llama-server {system:?}");
        assert!(targets(LLAMA_SERVER_CPU_PINS).contains(&system), "llama-server CPU {system:?}");
    }
    let all = CODEX_RUNTIME_PINS.iter().chain(LLAMA_SERVER_PINS).chain(LLAMA_SERVER_CPU_PINS);
    for pin in all {
        assert_eq!(pin.archive_sha256.len(), 64, "{}", pin.asset);
        assert!(pin.archive_sha256.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{}", pin.asset);
        assert!(pin.url.starts_with("https://github.com/"), "{}", pin.url);
        assert!(pin.url.ends_with(pin.asset), "{}", pin.url);
    }
    for pin in CODEX_RUNTIME_PINS {
        assert!(pin.url.contains(&format!("rust-v{CODEX_RUNTIME_VERSION}/")), "{}", pin.url);
        let (path, sha) = pin.binary.expect("every Codex pin names its binary");
        assert_eq!(sha.len(), 64);
        assert_eq!(path.ends_with(".exe"), pin.os == "windows", "{path}");
    }
}

#[test]
fn this_system_gets_its_own_pins() {
    let codex = RuntimePin::for_this_system(CODEX_RUNTIME_PINS).expect("a Codex pin for this system");
    assert_eq!(codex.os, std::env::consts::OS);
    assert_eq!(codex.arch, std::env::consts::ARCH);
    assert_eq!(codex_binary_sha256(), codex.binary.map(|(_, sha)| sha));
    assert!(RuntimePin::for_this_system(LLAMA_SERVER_PINS).is_some());
    assert_eq!(binary_name(), if cfg!(windows) { "llama-server.exe" } else { "llama-server" });
    if cfg!(target_os = "macos") {
        assert_eq!(codex.archive_sha256, "341c4a08f9ce1935b3007376dc2a3d50a0a89112930e9a474ae61367218f6e8a");
        assert_eq!(codex_binary_sha256(), Some("788a818fbb9596869c7a487554507cb8bdca17584b8671112b23f9e225ba35c8"));
    }
}

#[test]
fn copyable_commands_quote_for_each_shell() {
    let command = RuntimeAuthenticationCommand::new(
        "/opt/Perry's tools/codex",
        vec!["login".into(), "--device-auth".into()],
        std::collections::BTreeMap::from([("CODEX_HOME".to_owned(), "/home/me/it's".to_owned())]),
    );
    assert_eq!(
        command.posix_text(),
        "'/usr/bin/env' 'CODEX_HOME=/home/me/it'\\''s' '/opt/Perry'\\''s tools/codex' 'login' '--device-auth'"
    );
    assert_eq!(
        command.powershell_text(),
        "$env:CODEX_HOME='/home/me/it''s'; & '/opt/Perry''s tools/codex' 'login' '--device-auth'"
    );
    let expected = if cfg!(windows) { command.powershell_text() } else { command.posix_text() };
    assert_eq!(command.shell_text(), expected);
}
