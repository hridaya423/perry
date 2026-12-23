import { GuidePage, guideMetadata } from '../guide-page';
import { getRelease } from '../release';
const path = 'setup';
export const metadata = guideMetadata(path);

export default async function Page() {
  const { version, dmg } = await getRelease();
  return (
    <GuidePage
      path={path}
      lede="Install Perry, connect an AI, then hold Control and Option and say what you want done. You need a Mac with Apple silicon and macOS 14 or later."
    >
      <h2>Install Perry</h2>
      <ol>
        <li>
          Download <a href={dmg.browser_download_url}>Perry {version}</a> and drag it to Applications. Apple has
          notarized it, so it opens like any other app.
        </li>
        <li>
          Open Perry. It asks for Accessibility to click and type, Screen Recording to see the window you’re using,
          and Microphone to hear you.
        </li>
        <li>
          Open <b>Settings → Brain</b> and connect one of the options below.
        </li>
      </ol>
      <h2>Use your Claude plan</h2>
      <p>
        Install Claude Code and sign in with your Claude account. Perry finds it on your Mac. You don’t need an API
        key.
      </p>
      <h2>Use your ChatGPT plan</h2>
      <p>
        Choose ChatGPT and sign in. Perry connects through Codex, so your normal ChatGPT plan limits apply.
      </p>
      <h2>Use your Google, Copilot, Cursor or other plan</h2>
      <p>
        In <b>Settings → Brain</b>, open <b>More coding agents</b> and load the list. Choose the agent from the
        company you pay, then sign in with that account.
      </p>
      <ul>
        <li>
          <b>Google AI Pro or Ultra.</b> Choose Google Antigravity.
        </li>
        <li>
          <b>GitHub Copilot.</b> Choose GitHub Copilot.
        </li>
        <li>
          <b>Cursor, Grok, Kimi, Mistral, Qwen and others.</b> Choose the agent with that name.
        </li>
      </ul>
      <p>
        Perry says so if an agent needs Node.js or another tool first. To work with your screen, the agent has to
        accept images.
      </p>
      <h2>Use an API key</h2>
      <p>
        Paste a key from OpenAI, Anthropic, Google Gemini, OpenRouter, xAI, Groq, Cerebras, Mistral, DeepSeek,
        Together AI or Fireworks. Any other service with an OpenAI-compatible API works too. Keys are saved in the
        macOS Keychain, and the provider bills you directly.
      </p>
      <h2>Use Ollama or another local model</h2>
      <p>
        Start your model server and pick it in Perry. Ollama, LM Studio, llama.cpp, vLLM and Jan are listed, each at
        its usual address, such as <code>http://127.0.0.1:11434</code> for Ollama. To work with your screen, choose
        a model that can read images and call tools. Small models make more mistakes.
      </p>
      <h2>Give your first command</h2>
      <ul>
        <li>
          <b>By voice.</b> Hold <kbd>⌃</kbd> <kbd>⌥</kbd>, talk, then let go.
        </li>
        <li>
          <b>By typing.</b> Double-tap <kbd>⌃</kbd>.
        </li>
        <li>
          <b>Hands free.</b> Turn on “hey Perry” in <b>Settings → Shortcuts</b>.
        </li>
      </ul>
      <p>
        Open System Settings and ask “How do I turn on dark mode?” Perry points at each step. Ask “Turn on dark
        mode” and it does the clicking. You can pause, take over or stop at any time.
      </p>
      <h2>If something doesn’t work</h2>
      <p>
        Check that Perry is on under Accessibility and Screen Recording in System Settings, then quit and reopen it.
        If that doesn’t help, <a href="https://github.com/hridaya423/perry/issues">report the problem on GitHub</a>.
      </p>
      <p>
        See <a href="/uses">what to try next</a> or <a href="/privacy">what Perry can see</a>.
      </p>
    </GuidePage>
  );
}
