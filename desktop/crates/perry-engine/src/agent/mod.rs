pub mod approval;
pub mod coordinator;
pub mod integration_adapter;
pub mod mcp_socket;
pub mod observations;
pub mod tool_host;
pub mod tools;
pub mod worker_context;
pub mod worker_lease;

/// Deliberate differences of the agent and browser modules (E3) from the Swift `App/Tools` and `App/Browser`.
pub const DIVERGENCES: [(&str, &str); 17] = [
    (
        "App/CuaDriverClient.swift:742",
        "Plan section 8 decision 8: ui.setValue on a file's name in File Explorer or a Linux file manager renames the file with a file system rename in the folder the window's title names (the Desktop, a home folder, or home), never overwriting another file, in place of Finder's Apple Events rename.",
    ),
    (
        "App/Tools/DrawTools.swift:138",
        "Overlay marks use top-left screen coordinates, so a mark at window point y lands at y, not at the primary screen's maxY minus y; the overlay shell owns the flip.",
    ),
    (
        "App/Tools/DrawTools.swift:99",
        "Draw tools hand each mark to the main actor through a channel and return without waiting for it to be drawn.",
    ),
    (
        "App/Tools/UITools.swift:402",
        "No real pointer glide or CGEvent click before an action: the screen driver performs every click and key. The frontmost-app check before key steps is kept.",
    ),
    (
        "App/Tools/UITools.swift:395",
        "Bringing the target forward activates its app through the Workspace service; there is no Accessibility raise of the single window.",
    ),
    (
        "App/Tools/DocumentTools.swift:79",
        "PDF text comes from the focused document through the PdfText service when the focused app is the target, with no \"[Page N]\" markers.",
    ),
    (
        "App/Tools/DocumentTools.swift:42",
        "A negative maxChars is clamped to 0; Swift's prefix with a negative count traps.",
    ),
    (
        "App/Tools/AppTools.swift:54",
        "app.launch matches running apps, then asks an injected launcher; it does not scan /Applications.",
    ),
    (
        "App/Tools/AgentCoordinator.swift:448",
        "The debug AgentTrace is not ported. Each UI action marks `action.begin` and `action.end` around its driver call instead of Swift's `cua.<tool>.begin` and `.end` (`App/CuaDriverClient.swift:455`), because the screen worker hides the driver's tool name.",
    ),
    (
        "App/Tools/AgentCoordinator.swift:112",
        "With no screen worker service injected, the coordinator lends a worker that fails each driver call as unavailable, as the lazily started Swift service would fail without its helper.",
    ),
    (
        "App/Tools/ToolApprovalPresenter.swift:14",
        "The unused targetFrame parameter is dropped. The card is withdrawn when the waiting tool call stops (Stop during an approval); Swift leaves it showing until answered.",
    ),
    (
        "App/Tools/PerryMCPSocket.swift:232",
        "No code-signing team check of the peer: the platform local socket admits only the current user (owner-only Unix socket, per-user named pipe), and the token still gates every client.",
    ),
    (
        "App/Tools/PerryMCPSocket.swift:35",
        "The socket and its token live in the per-system support folder from socket_auth; on Windows the endpoint is the user's perry-mcp named pipe.",
    ),
    (
        "App/Browser/ChromeDevTools.swift:43",
        "The browser table has per-system rows: macOS bundle IDs with Application Support profiles, Windows executable names with %LOCALAPPDATA% profiles, Linux desktop file IDs with $XDG_CONFIG_HOME profiles.",
    ),
    (
        "App/Browser/ChromeDevTools.swift:114",
        "A wss:// override is accepted by discovery but the WebSocket client is built without TLS, so connecting to it fails as a lost connection.",
    ),
    (
        "App/Browser/ChromeDevTools.swift:201",
        "Opening the connection is serialized, so two calls at once share one socket instead of racing to open two.",
    ),
    (
        "App/Tools/ScreenTools.swift:29",
        "screen.observe, screen.desktop, screen.zoom and clipboard.read are marked read-only. Swift leaves them unmarked, so a stopped run that only looked reported \"I finished 1 of 1 steps\" with a changed-steps line; the port records no step for them, and MCP clients see readOnlyHint true.",
    ),
];
