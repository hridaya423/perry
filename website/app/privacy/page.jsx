import { GuidePage, guideMetadata } from '../guide-page';
import { getRelease, GITHUB } from '../release';
const path = 'privacy';
export const metadata = guideMetadata(path);

export default async function Page() {
  const { version } = await getRelease();
  return (
    <GuidePage
      path={path}
      lede="Perry looks at the window you’re using, or the whole screen when a task needs it, only during a session you start. What it needs goes from your Mac to the AI you chose. There’s no Perry server, account or telemetry."
    >
      <h2>What leaves your Mac</h2>
      <p>
        Your request, and the screen content needed to answer it, go to the AI you connected. That company’s privacy
        policy applies. If you connect an app such as Slack or Notion, Perry also contacts that service.
      </p>
      <p>
        Perry can replace names, emails, phone numbers, addresses, card numbers and keys with placeholders before a
        message is sent. This covers text. Screenshots are sent as they are. A picture of the whole screen
        leaves out password managers and any window whose title makes Perry ask first.
      </p>
      <h2>What stays</h2>
      <ul>
        <li>Screenshots are held in memory while you work and never saved.</li>
        <li>API keys are stored in the macOS Keychain.</li>
        <li>
          Perry remembers requests that worked, so it can repeat them faster. It keeps the names of the buttons it
          used, the addresses of sites it worked in and a scrambled form of your request. What you type or search
          for isn’t kept. Turn this off or clear it in <b>Settings → Brain</b>.
        </li>
        <li>Memory is off until you agree to it. You can erase it by category or all at once.</li>
        <li>“Hey Perry” is off by default. When it’s on, your Mac listens for the phrase and keeps no transcript.</li>
      </ul>
      <h2>Windows Perry stays out of</h2>
      <p>
        Perry won’t read or act in Keychain Access, 1Password, LastPass, Bitwarden, Dashlane or Keeper. It never
        types into password boxes or answers macOS’s own permission prompts.
      </p>
      <p>
        In every other app, including browsers, it asks before it looks at a window whose title mentions a bank,
        password, payment, billing, checkout or sign-in. If your request is about that window, it doesn’t ask.
      </p>
      <p>
        The title check looks for English words, so it can miss a bank’s page with an unusual title or one in another
        language. Close anything you wouldn’t want an AI to see.
      </p>
      <h2>What needs your approval</h2>
      <p>
        Asking for something is your approval. Say “send it” and Perry sends it. If a step would send, pay for or
        delete something you didn’t ask for, Perry stops and shows you what it’s about to do. You answer
        with a click or a key.
      </p>
      <p>
        Perry goes by the English name on the button, so it can miss one with an unusual name or in another language.
        Stay close for anything you can’t undo.
      </p>
      <h2>Keeping everything on your Mac</h2>
      <p>
        Connect a local model through Ollama, LM Studio, llama.cpp, vLLM or Jan, and choose an on-device voice. Your
        requests and screen content then go to the model running on your own computer.{' '}
        <a href="/setup">Set up a local model</a>.
      </p>
      <h2>Check it yourself</h2>
      <p>
        The blocked apps and title checks are in{' '}
        <a href={`${GITHUB}/blob/v${version}/Packages/PerryCore/Sources/PerryCore/TrustGuard.swift`}>TrustGuard.swift</a>.
        The rules for asking first are in{' '}
        <a href={`${GITHUB}/blob/v${version}/App/Tools/Leave.swift`}>Leave.swift</a>.
      </p>
    </GuidePage>
  );
}
