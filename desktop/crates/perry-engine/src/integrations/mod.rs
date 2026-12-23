pub mod app_icons;
pub mod catalog;
pub mod client;
pub mod connections;
pub mod custom_connectors;
pub mod oauth;
pub mod oauth_credentials;
pub mod sign_in;
pub mod system_calendar;
pub mod writes;

/// Deliberate differences from the Swift app: the Swift `path:line`, then what differs here.
pub const DIVERGENCES: [(&str, &str); 12] = [
    (
        "App/CustomConnectors.swift:277",
        "A command connector runs `/bin/sh -lc <line>` on Linux. On Windows the line is split into a program and its arguments (double quotes group, backslashes stay literal), so PATH and PATHEXT find `npx.cmd`.",
    ),
    (
        "App/CustomConnectors.swift:324",
        "The MCP client version is this crate's version, not the bundle's CFBundleShortVersionString.",
    ),
    (
        "App/OAuthSignIn.swift:49",
        "Bundled client IDs and secrets come from the PERRY_OAUTH_* build variables, read at build time under their Info.plist key names.",
    ),
    (
        "App/OAuthSignIn.swift:108",
        "The custom-scheme sign-in goes through perry-platform's AuthSession with the `dev.perry.perry` deep link, not ASWebAuthenticationSession, so there is no presentation anchor.",
    ),
    (
        "AppTests/OAuthSignInTests.swift:174",
        "The presentationContextProvider assertion becomes an assertion on the callback scheme the session waits for.",
    ),
    (
        "App/OAuthSignIn.swift:101",
        "A cancelled browser session and a cancelled task both report OAuthError::Cancelled; Swift passes a task's CancellationError through unchanged.",
    ),
    (
        "App/OAuthCoordinator.swift:213",
        "Authorization URL values also percent-encode `+`, which URLComponents.queryItems leaves bare and providers read as a space. `&` and `=` are encoded as in Swift.",
    ),
    (
        "App/OAuthCoordinator.swift:294",
        "The redirect port compares url crate ports, which drop a scheme's default port, so `https://host:443/cb` matches `https://host/cb`; URL.port keeps an explicit 443.",
    ),
    (
        "App/OAuthCredentials.swift:133",
        "The credential store is not an actor: each secret-store call runs on a blocking thread through spawn_blocking.",
    ),
    (
        "App/RemoteIntegrationClient.swift:112",
        "The 6,000 limit on a summarized response counts Unicode scalars, not grapheme clusters.",
    ),
    (
        "App/Tools/IntegrationBackendAdapter.swift:40",
        "The calendar service is \"Calendar (this Mac)\" on macOS and \"Calendar (this computer)\" elsewhere (`perry_core::machine`), with Swift's error text on every system. On Windows the calendar reports Unavailable (plan decision 7).",
    ),
    (
        "AppTests/SystemCalendarTests.swift:101",
        "The two AppIntegrationBackend tests call SystemCalendar::service and perform, which E3's backend adapter delegates to.",
    ),
];
