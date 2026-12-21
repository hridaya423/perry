use std::path::Path;

use async_trait::async_trait;
use perry_core::TrustTier;

use crate::error::BrainError;
use crate::json_value::{JsonLookup, JsonValue};
use crate::model_types::{ModelContentPart, ToolSpec};
use crate::providers::base64;
use crate::tools::tool_host::ToolResult;

/// `MCPBridge`: what an MCP server exposes.
#[async_trait]
pub trait McpBridge: Send + Sync {
    async fn tools(&self) -> Result<Vec<ToolSpec>, BrainError>;
    async fn call(&self, name: &str, arguments: JsonValue) -> Result<ToolResult, BrainError>;
}

pub const PROTOCOL_VERSION: &str = "2024-11-05";

/// `MCPServer`: answers one JSON-RPC line at a time.
pub struct McpServer {
    bridge: std::sync::Arc<dyn McpBridge>,
    server_name: String,
    version: String,
}

impl McpServer {
    pub fn new(bridge: std::sync::Arc<dyn McpBridge>, version: impl Into<String>) -> Self {
        Self::named(bridge, "perry", version)
    }

    pub fn named(
        bridge: std::sync::Arc<dyn McpBridge>,
        server_name: impl Into<String>,
        version: impl Into<String>,
    ) -> Self {
        Self { bridge, server_name: server_name.into(), version: version.into() }
    }

    pub async fn handle(&self, line: &str) -> Option<String> {
        let request = JsonValue::parse(line.as_bytes()).ok()?;
        let method = request.at("method").str()?.to_owned();
        let id = request.get("id").cloned();
        if method.starts_with("notifications/") {
            return None;
        }
        let id = id?;
        Some(self.respond(&method, id, request.get("params")).await)
    }

    async fn respond(&self, method: &str, id: JsonValue, params: Option<&JsonValue>) -> String {
        let ok = |value: JsonValue| {
            JsonValue::object([("jsonrpc", JsonValue::string("2.0")), ("id", id.clone()), ("result", value)])
        };
        let err = |code: i64, message: &str| {
            JsonValue::object([
                ("jsonrpc", JsonValue::string("2.0")),
                ("id", id.clone()),
                (
                    "error",
                    JsonValue::object([
                        ("code", JsonValue::Number(code as f64)),
                        ("message", JsonValue::string(message)),
                    ]),
                ),
            ])
        };
        let response = match method {
            "initialize" => ok(JsonValue::object([
                ("protocolVersion", JsonValue::string(PROTOCOL_VERSION)),
                ("capabilities", JsonValue::object([("tools", JsonValue::empty_object())])),
                (
                    "serverInfo",
                    JsonValue::object([
                        ("name", JsonValue::string(&self.server_name)),
                        ("version", JsonValue::string(&self.version)),
                    ]),
                ),
            ])),
            "ping" | "logging/setLevel" => ok(JsonValue::empty_object()),
            "tools/list" => match self.bridge.tools().await {
                Ok(specs) => ok(JsonValue::object([(
                    "tools",
                    JsonValue::Array(
                        specs
                            .iter()
                            .map(|spec| {
                                JsonValue::object([
                                    ("name", JsonValue::string(&spec.name)),
                                    ("description", JsonValue::string(&spec.description)),
                                    ("inputSchema", spec.input_schema.clone()),
                                    (
                                        "annotations",
                                        JsonValue::object([
                                            ("readOnlyHint", JsonValue::Bool(spec.read_only)),
                                            ("destructiveHint", JsonValue::Bool(spec.tier >= TrustTier::Orange)),
                                        ]),
                                    ),
                                ])
                            })
                            .collect(),
                    ),
                )])),
                Err(_) => err(-32603, "tools/list failed"),
            },
            "resources/list" => ok(JsonValue::object([("resources", JsonValue::Array(vec![]))])),
            "resources/templates/list" => ok(JsonValue::object([("resourceTemplates", JsonValue::Array(vec![]))])),
            "prompts/list" => ok(JsonValue::object([("prompts", JsonValue::Array(vec![]))])),
            "tools/call" => match params.at("name").str() {
                None => err(-32602, "tools/call requires params.name"),
                Some(name) => {
                    let arguments = params.at("arguments").cloned().unwrap_or_else(JsonValue::empty_object);
                    match self.bridge.call(name, arguments).await {
                        Ok(result) => {
                            let content = result
                                .content
                                .iter()
                                .map(|part| match part {
                                    ModelContentPart::Text(text) => JsonValue::object([
                                        ("type", JsonValue::string("text")),
                                        ("text", JsonValue::string(text)),
                                    ]),
                                    ModelContentPart::Image { data, mime_type } => JsonValue::object([
                                        ("type", JsonValue::string("image")),
                                        ("data", JsonValue::String(base64(data))),
                                        ("mimeType", JsonValue::string(mime_type)),
                                    ]),
                                })
                                .collect();
                            ok(JsonValue::object([
                                ("content", JsonValue::Array(content)),
                                ("isError", JsonValue::Bool(result.is_error)),
                            ]))
                        }
                        Err(_) => err(-32603, "tools/call failed"),
                    }
                }
            },
            other => err(-32601, &format!("unknown method: {other}")),
        };
        response.to_json_string()
    }
}

/// `SocketAuth`: the token a `perry-mcp` client presents to Perry's socket.
pub mod socket_auth {
    use super::*;

    pub const TOKEN_FILE_NAME: &str = "perry-mcp.token";

    /// Perry's support folder, which holds the token and, off Windows, the socket:
    /// `~/Library/Application Support/Perry` on macOS, `%LOCALAPPDATA%\Perry` on Windows (never the roaming
    /// profile), `$XDG_DATA_HOME/Perry` (or `~/.local/share/Perry`) elsewhere. A non-empty
    /// `PERRY_DATA_DIRECTORY` replaces it, as `AppController.supportDirectory` allows.
    pub fn support_directory() -> std::path::PathBuf {
        if let Some(directory) = std::env::var_os("PERRY_DATA_DIRECTORY").filter(|value| !value.is_empty()) {
            return directory.into();
        }
        let home = crate::fs_util::home_directory();
        if cfg!(target_os = "macos") {
            home.join("Library/Application Support/Perry")
        } else if cfg!(windows) {
            std::env::var_os("LOCALAPPDATA")
                .filter(|value| !value.is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| home.join("AppData").join("Local"))
                .join("Perry")
        } else {
            std::env::var_os("XDG_DATA_HOME")
                .filter(|value| !value.is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| home.join(".local/share"))
                .join("Perry")
        }
    }

    /// The endpoint `perry-mcp` connects to: the current user's `perry-mcp` pipe on Windows,
    /// `perry-mcp.sock` in the support folder elsewhere.
    pub fn endpoint(support: &Path) -> std::io::Result<String> {
        perry_platform::owner_socket::endpoint(support, "perry-mcp")
    }

    pub fn ensure_token(directory: &Path) -> Result<String, BrainError> {
        if let Ok(existing) = std::fs::read_to_string(directory.join(TOKEN_FILE_NAME)) {
            let existing = perry_core::text::trim(&existing);
            if perry_core::text::character_count(existing) >= 32 {
                return Ok(existing.to_owned());
            }
        }
        mint_token(directory)
    }

    pub fn mint_token(directory: &Path) -> Result<String, BrainError> {
        let path = directory.join(TOKEN_FILE_NAME);
        std::fs::create_dir_all(directory)?;
        let bytes: [u8; 32] = rand::random();
        let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        crate::fs_util::write_atomic(&path, token.as_bytes())?;
        crate::fs_util::set_owner_only(&path)?;
        Ok(token)
    }

    pub fn authorize(presented: &str, directory: &Path) -> bool {
        let Ok(stored) = std::fs::read_to_string(directory.join(TOKEN_FILE_NAME)) else { return false };
        let stored = perry_core::text::trim(&stored);
        !stored.is_empty() && constant_time_equal(presented, stored)
    }

    pub fn constant_time_equal(presented: &str, stored: &str) -> bool {
        let (a, b) = (presented.as_bytes(), stored.as_bytes());
        a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }
}
