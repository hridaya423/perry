/** `perry-brain/src/providers/provider_preset.rs` `ProviderPreset::all()`, in order; `providers.test.ts` keeps the two equal. */
import type { AcpAgentRow, CodexDownload } from "../contract.ts";
export type ProviderPreset = { id: string; name: string; base_url: string | null; key_required: boolean; deep: string; fast: string };

const cloud = (id: string, name: string, base_url: string, deep = "", fast = ""): ProviderPreset => ({ id, name, base_url, key_required: true, deep, fast });
const local = (id: string, name: string, base_url: string): ProviderPreset => ({ id, name, base_url, key_required: false, deep: "", fast: "" });

export const presets: ProviderPreset[] = [
  cloud("openai", "OpenAI", "https://api.openai.com", "gpt-5", "gpt-5-mini"),
  cloud("anthropic", "Anthropic", "https://api.anthropic.com", "claude-sonnet-5-5", "claude-haiku-5-5"),
  cloud("gemini", "Google Gemini", "https://generativelanguage.googleapis.com", "gemini-2.5-pro", "gemini-2.5-flash"),
  cloud("openrouter", "OpenRouter", "https://openrouter.ai/api", "openai/gpt-5", "openai/gpt-5-mini"),
  cloud("xai", "xAI", "https://api.x.ai"),
  cloud("groq", "Groq", "https://api.groq.com/openai"),
  cloud("cerebras", "Cerebras", "https://api.cerebras.ai"),
  cloud("mistral", "Mistral", "https://api.mistral.ai"),
  cloud("deepseek", "DeepSeek", "https://api.deepseek.com"),
  cloud("together", "Together AI", "https://api.together.xyz"),
  cloud("fireworks", "Fireworks", "https://api.fireworks.ai/inference"),
  local("ollama", "Ollama", "http://127.0.0.1:11434"),
  local("lmstudio", "LM Studio", "http://127.0.0.1:1234"),
  local("llamacpp", "llama.cpp server", "http://127.0.0.1:8080"),
  local("vllm", "vLLM", "http://127.0.0.1:8000"),
  local("jan", "Jan", "http://127.0.0.1:1337"),
  { id: "custom", name: "Custom OpenAI-compatible", base_url: null, key_required: false, deep: "", fast: "" },
];

const loopback = new Set(["127.0.0.1", "localhost", "[::1]"]);

export const isLocal = (preset: ProviderPreset) => preset.base_url !== null && loopback.has(new URL(preset.base_url).hostname);

export function safeEndpoint(text: string): string | null {
  try {
    const url = new URL(text.trim());
    if (url.protocol === "https:" || (url.protocol === "http:" && loopback.has(url.hostname))) return url.href.replace(/\/$/, "");
  } catch {
    return null;
  }
  return null;
}

/** `perry-brain/src/providers/acp_agent.rs` `AcpAgent::known()`, in order. */
export const knownAgents: AcpAgentRow[] = [
  { id: "cursor", name: "Cursor", command: "cursor-agent", arguments: ["acp"], environment: {} },
  { id: "gemini", name: "Gemini CLI", command: "gemini", arguments: ["--experimental-acp"], environment: {} },
  { id: "opencode", name: "OpenCode", command: "opencode", arguments: ["acp"], environment: {} },
  { id: "goose", name: "Goose", command: "goose", arguments: ["acp"], environment: {} },
];

export function customAgent(name: string, command: string): AcpAgentRow | null {
  const parts = command.trim().split(/\s+/).filter((part) => part !== "");
  if (parts.length === 0) return null;
  return { id: "custom", name: name.trim() || parts[0], command: parts[0], arguments: parts.slice(1), environment: {} };
}

/** `BrainController.claudeCodeModels`: Automatic leaves the choice to Perry. */
export const claudeCodeModels = [
  { id: null, title: "Automatic" },
  { id: "claude-haiku-5-5", title: "Haiku 5.5" },
  { id: "claude-sonnet-5-5", title: "Sonnet 5.5" },
  { id: "claude-opus-5-5", title: "Opus 5.5" },
];

/** `BrainController.chatGPTModels`, with `perry-brain/src/brain_model_defaults.rs`' Codex fast and deep models. */
export const chatGptModels = [
  { id: null, title: "Automatic" },
  { id: "gpt-5.6-terra", title: "gpt-5.6-terra" },
  { id: "gpt-6-luna", title: "gpt-6-luna" },
];

/** `perry-voice/src/realtime/provider.rs` `RealtimeProvider::new`, in `RealtimeProviderID::ALL` order. */
export const realtimeProviders = [
  { id: "openAI", name: "OpenAI Realtime", model: "gpt-realtime-2.1", voices: ["marin", "cedar", "alloy", "ash", "ballad", "coral", "echo", "sage", "shimmer", "verse"], cost: "Charged for the audio you send and hear. Nothing while idle." },
  { id: "grok", name: "Grok Voice", model: "grok-voice-latest", voices: ["eve", "ara", "rex", "sal", "leo"], cost: "Charged by the minute while connected. Perry connects when you talk and hangs up after." },
  { id: "custom", name: "Custom endpoint", model: "", voices: [] as string[], cost: "Billed by your provider under its own terms." },
];

/** `perry-voice/src/realtime/models.rs` `RealtimeVoiceProtocolMode::ALL`. */
export const realtimeProtocols = [
  { id: "automatic", title: "Automatic" },
  { id: "openAIGA", title: "OpenAI current" },
  { id: "openAIBeta", title: "OpenAI beta" },
  { id: "compatible", title: "Compatible endpoint" },
  { id: "grok", title: "xAI Grok" },
];

/** The sign-in button while Connect ChatGPT downloads Codex (`BrainSlice.codex_download`), then while it waits for the browser. */
export function signInLabel(download: CodexDownload | null): string {
  if (!download) return "Waiting for sign-in…";
  if (download.kind === "downloading") {
    const done = percentDone(download.received, download.total);
    return done === null ? "Downloading…" : `Downloading, ${done}%…`;
  }
  return download.kind === "unpacking" ? "Unpacking…" : "Starting ChatGPT…";
}

export function byteSize(count: number): string {
  if (count >= 999.5e6) return `${(count / 1e9).toFixed(2)} GB`;
  return count >= 999.5e3 ? `${Math.round(count / 1e6)} MB` : `${Math.round(count / 1e3)} KB`;
}

/** Whole percent done, never 100 before the last byte; `null` while the size is unknown. */
export const percentDone = (received: number, total: number): number | null =>
  total > 0 ? Math.min(Math.floor((received * 100) / total), 100) : null;
