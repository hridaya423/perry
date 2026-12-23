use std::path::{Path, PathBuf};

use perry_core::protected_apps::current_protected_app_ids;
use perry_drivers::cua::manifest::{CapabilityApp, materialize};

struct Fixture {
    directory: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        Self { directory: tempfile::Builder::new().prefix("CuaCapabilityManifestTests-").tempdir().unwrap() }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    fn materialize(&self, application_directories: &[PathBuf], extra: &[&str]) -> Option<String> {
        let blocked: Vec<String> = current_protected_app_ids().into_iter().map(str::to_owned).collect();
        let extra: Vec<CapabilityApp> = extra.iter().map(|id| CapabilityApp::named(*id)).collect();
        let url = materialize(&self.path("CuaDriver"), "dev.perry.Perry", &blocked, application_directories, &extra)?;
        Some(std::fs::read_to_string(url).unwrap())
    }
}

/// Installs an app the way this system's scan finds it and returns the identifier the manifest
/// lists it by: a bundle on macOS, an `.exe` on Windows, a desktop entry on Linux.
fn make_app(directory: &Path, stem: &str, bundle_id: &str, prefix: &str) -> String {
    std::fs::create_dir_all(directory).unwrap();
    if cfg!(target_os = "macos") {
        let contents = directory.join(format!("{stem}.app")).join("Contents");
        std::fs::create_dir_all(&contents).unwrap();
        let plist = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\t<key>CFBundleIdentifier</key>\n\t<string>{bundle_id}</string>\n</dict>\n</plist>\n"
        );
        std::fs::write(contents.join("Info.plist"), plist).unwrap();
        bundle_id.to_owned()
    } else if cfg!(windows) {
        let executable = directory.join(format!("{stem}.exe"));
        std::fs::write(&executable, b"MZ").unwrap();
        executable.to_string_lossy().into_owned()
    } else {
        let entry = directory.join(format!("{stem}.desktop"));
        std::fs::write(&entry, format!("[Desktop Entry]\nType=Application\nName={stem}\nExec=/opt/{stem}/{stem} %U\n"))
            .unwrap();
        format!("{prefix}{stem}.desktop")
    }
}

fn listed(id: &str) -> String {
    format!("bundle_id: {}", serde_json::to_string(id).unwrap())
}

#[cfg(target_os = "macos")]
const PASSWORD_MANAGER: (&str, &str) = ("OnePassword", "com.agilebits.onepassword7");
#[cfg(windows)]
const PASSWORD_MANAGER: (&str, &str) = ("1Password", "1Password.exe");
#[cfg(all(unix, not(target_os = "macos")))]
const PASSWORD_MANAGER: (&str, &str) = ("1password", "1password.desktop");

#[cfg(target_os = "macos")]
const RUNNING_PASSWORD_MANAGER: &str = "com.bitwarden.desktop";
#[cfg(windows)]
const RUNNING_PASSWORD_MANAGER: &str = "Bitwarden.exe";
#[cfg(all(unix, not(target_os = "macos")))]
const RUNNING_PASSWORD_MANAGER: &str = "bitwarden.desktop";

#[test]
fn test_materialize_generates_allowlist_minus_blocklist() {
    let fixture = Fixture::new();
    let applications = fixture.path("Applications");
    let browser = make_app(&applications, "Browser", "com.example.Browser", "");
    make_app(&applications, PASSWORD_MANAGER.0, PASSWORD_MANAGER.1, "");

    let yaml = fixture
        .materialize(std::slice::from_ref(&applications), &["com.example.RunningOnly", "dev.perry.Perry"])
        .unwrap();

    assert!(yaml.contains("display: true"));
    assert!(yaml.contains(&listed(&browser)), "{yaml}");
    assert!(yaml.contains(&listed("com.example.RunningOnly")));
    assert!(!yaml.to_lowercase().contains("password"), "blocked bundle IDs must not reach the manifest");
    assert!(!yaml.contains("dev.perry.Perry"), "Perry must not be able to drive itself");
    assert!(!yaml.contains("- get_desktop_state"), "only tools the client calls are allowed");
    assert!(yaml.contains("- list_windows"));
    assert!(yaml.contains("- set_value"));
    assert!(yaml.contains("launch: true"));
    assert!(yaml.contains("terminate: deny"));
}

#[test]
fn test_materialize_recurses_one_level_into_application_folders() {
    let fixture = Fixture::new();
    let applications = fixture.path("Applications");
    let top = make_app(&applications, "Top", "com.example.Top", "");
    let utilities = applications.join("Utilities");
    let nested = make_app(&utilities, "Nested", "com.example.Nested", "Utilities-");
    make_app(&utilities.join("Deep"), "TooDeep", "com.example.TooDeep", "Utilities-Deep-");

    let yaml = fixture.materialize(&[applications], &[]).unwrap();

    assert!(yaml.contains(&listed(&top)), "{yaml}");
    assert!(yaml.contains(&listed(&nested)), "{yaml}");
    assert!(!yaml.contains("TooDeep"), "folders are scanned one level only");
}

#[test]
fn test_materialize_returns_nil_when_no_apps_allowed() {
    let fixture = Fixture::new();
    assert_eq!(fixture.materialize(&[fixture.path("Empty")], &[RUNNING_PASSWORD_MANAGER]), None);
}

#[test]
fn test_materialize_escapes_bundle_id_quotes() {
    let fixture = Fixture::new();
    let yaml = fixture.materialize(&[], &["com.example.odd\"id"]).unwrap();
    assert!(yaml.contains("bundle_id: \"com.example.odd\\\"id\""));
}

#[test]
fn test_host_is_left_out_however_this_system_names_it() {
    let fixture = Fixture::new();
    let applications = fixture.path("Applications");
    let host = make_app(&applications, "Perry", "dev.perry.Perry", "");
    let yaml = materialize(
        &fixture.path("CuaDriver"),
        &host.to_uppercase(),
        &[],
        &[applications],
        &[CapabilityApp::named("com.example.Other")],
    )
    .map(|url| std::fs::read_to_string(url).unwrap())
    .unwrap();
    assert!(!yaml.to_lowercase().contains(&listed(&host).to_lowercase()), "{yaml}");
    assert!(yaml.contains(&listed("com.example.Other")));
}

#[test]
fn test_an_app_blocked_by_its_executable_name_is_left_out() {
    let fixture = Fixture::new();
    let app = CapabilityApp { bundle_id: "vault.desktop".into(), executables: vec!["/opt/vault/vault-gui".into()] };
    let yaml = materialize(
        &fixture.path("CuaDriver"),
        "dev.perry.Perry",
        &["vault-gui".into()],
        &[],
        &[app, CapabilityApp::named("com.example.Other")],
    )
    .map(|url| std::fs::read_to_string(url).unwrap())
    .unwrap();
    assert!(!yaml.contains("vault"), "{yaml}");
}

#[test]
fn test_an_executable_path_is_written_for_the_driver_to_match() {
    let fixture = Fixture::new();
    let app = CapabilityApp { bundle_id: "editor.desktop".into(), executables: vec!["/opt/editor/editor".into()] };
    let yaml = materialize(&fixture.path("CuaDriver"), "dev.perry.Perry", &[], &[], &[app])
        .map(|url| std::fs::read_to_string(url).unwrap())
        .unwrap();
    assert!(yaml.contains("    - bundle_id: \"editor.desktop\"\n      launch: true\n      windows: all\n      terminate: deny\n    - executable: \"/opt/editor/editor\"\n"), "{yaml}");
}

#[test]
fn two_apps_running_one_program_list_that_program_once() {
    let fixture = Fixture::new();
    let apps = [
        CapabilityApp { bundle_id: "editor.desktop".into(), executables: vec!["/opt/editor/editor".into()] },
        CapabilityApp { bundle_id: "editor-settings.desktop".into(), executables: vec!["/opt/editor/editor".into()] },
    ];
    let yaml = materialize(&fixture.path("CuaDriver"), "dev.perry.Perry", &[], &[], &apps)
        .map(|url| std::fs::read_to_string(url).unwrap())
        .unwrap();
    assert_eq!(yaml.matches("executable: \"/opt/editor/editor\"").count(), 1, "{yaml}");
    assert!(yaml.contains("bundle_id: \"editor-settings.desktop\""), "{yaml}");
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn test_linux_desktop_entries_resolve_their_program_past_env_assignments() {
    let fixture = Fixture::new();
    let applications = fixture.path("applications");
    std::fs::create_dir_all(&applications).unwrap();
    std::fs::write(
        applications.join("notes.desktop"),
        "[Desktop Entry]\nName=Notes\nExec=env GDK_BACKEND=x11 /opt/notes/notes --new %U\n\n[Desktop Action New]\nExec=/opt/other/other\n",
    )
    .unwrap();
    let yaml = fixture.materialize(&[applications], &[]).unwrap();
    assert!(yaml.contains("    - bundle_id: \"notes.desktop\"\n      launch: true\n      windows: all\n      terminate: deny\n    - executable: \"/opt/notes/notes\"\n"), "{yaml}");
    assert!(!yaml.contains("/opt/other/other"), "{yaml}");
}

#[cfg(all(unix, not(target_os = "macos")))]
fn launcher(fixture: &Fixture, name: &str, script: &str, files: &[(&str, &[u8])]) -> (PathBuf, PathBuf) {
    let install = fixture.path(&format!("opt/{name}"));
    std::fs::create_dir_all(&install).unwrap();
    for (file, bytes) in files {
        std::fs::write(install.join(file), bytes).unwrap();
    }
    let wrapper = install.join(name);
    std::fs::write(&wrapper, script).unwrap();
    let applications = fixture.path(&format!("applications-{name}"));
    std::fs::create_dir_all(&applications).unwrap();
    std::fs::write(
        applications.join(format!("{name}.desktop")),
        format!("[Desktop Entry]\nName={name}\nExec={} %U\n", wrapper.display()),
    )
    .unwrap();
    (applications, std::fs::canonicalize(&install).unwrap())
}

#[cfg(all(unix, not(target_os = "macos")))]
type Case = (&'static str, &'static str, &'static [(&'static str, &'static [u8])]);

#[cfg(all(unix, not(target_os = "macos")))]
const ELF: &[u8] = b"\x7fELF\x02\x01\x01\x00";

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn test_a_launcher_script_also_allows_the_elf_program_it_execs_beside_it() {
    let fixture = Fixture::new();
    let script = "#!/bin/bash\nHERE=\"`dirname \"$(readlink -f \"$0\")\"`\"\nexec < /dev/null\nexec > >(exec cat)\nexec -a \"$0\" \"$HERE/browser-bin\" \"$@\"\n";
    let (applications, install) = launcher(&fixture, "browser", script, &[("browser-bin", ELF), ("helper-bin", ELF)]);
    let yaml = fixture.materialize(&[applications], &[]).unwrap();
    assert!(yaml.contains(&format!("    - executable: \"{}\"\n", install.join("browser").display())), "{yaml}");
    assert!(yaml.contains(&format!("    - executable: \"{}\"\n", install.join("browser-bin").display())), "{yaml}");
    assert!(!yaml.contains("helper-bin"), "{yaml}");
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn test_a_launcher_script_grants_nothing_outside_its_own_folder_or_by_pattern() {
    let fixture = Fixture::new();
    std::fs::create_dir_all(fixture.path("opt")).unwrap();
    std::fs::write(fixture.path("opt/outside-bin"), ELF).unwrap();
    let cases: [Case; 6] = [
        ("parent", "#!/bin/sh\nexec \"$HERE/../outside-bin\" \"$@\"\n", &[]),
        ("glob", "#!/bin/sh\nexec $HERE/*-bin \"$@\"\n", &[("any-bin", ELF)]),
        ("elsewhere", "#!/bin/sh\nexec /usr/lib/elsewhere/elsewhere-bin \"$@\"\n", &[("elsewhere-bin", ELF)]),
        ("notelf", "#!/bin/sh\nexec \"$HERE/notelf-bin\" \"$@\"\n", &[("notelf-bin", b"#!/bin/sh\n")]),
        ("nested", "#!/bin/sh\nexec \"$HERE/lib/nested-bin\" \"$@\"\n", &[]),
        ("binary", "\x7fELF not a script\nexec \"$HERE/binary-bin\"\n", &[("binary-bin", ELF)]),
    ];
    for (name, script, files) in cases {
        let (applications, install) = launcher(&fixture, name, script, files);
        if name == "nested" {
            std::fs::create_dir_all(install.join("lib")).unwrap();
            std::fs::write(install.join("lib/nested-bin"), ELF).unwrap();
        }
        let yaml = fixture.materialize(&[applications], &[]).unwrap();
        let granted: Vec<&str> = yaml.lines().filter(|line| line.contains("executable:")).collect();
        assert_eq!(granted, [format!("    - executable: \"{}\"", install.join(name).display())], "{name}: {yaml}");
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn test_a_symbolic_link_beside_the_launcher_is_not_followed() {
    let fixture = Fixture::new();
    std::fs::create_dir_all(fixture.path("opt")).unwrap();
    std::fs::write(fixture.path("opt/real-bin"), ELF).unwrap();
    let (applications, install) = launcher(&fixture, "linked", "#!/bin/sh\nexec \"$HERE/linked-bin\"\n", &[]);
    std::os::unix::fs::symlink(fixture.path("opt/real-bin"), install.join("linked-bin")).unwrap();
    let yaml = fixture.materialize(&[applications], &[]).unwrap();
    assert!(!yaml.contains("linked-bin") && !yaml.contains("real-bin"), "{yaml}");
}
