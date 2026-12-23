export const SITE = 'https://perry.hridya.tech/';
export const REPO = 'hridaya423/perry';
export const GITHUB = 'https://github.com/' + REPO;
export const WRITEUP = 'https://www.hridya.tech/projects/perry';
export const title = 'Perry | Free AI that controls your Mac by voice';
export const description =
  'Ask Perry how to do something and it points at each control. Or let it click and type for you. Free and open source for Apple silicon, macOS 14+.';
export const LICENSE = { name: 'Apache 2.0', url: 'https://www.apache.org/licenses/LICENSE-2.0' };
export const updated = '2026-12-23';

export async function getRelease() {
  const get = (path) =>
    fetch(`https://api.github.com/repos/${REPO}${path}`, {
      headers: process.env.GITHUB_TOKEN ? { authorization: `Bearer ${process.env.GITHUB_TOKEN}` } : {},
      signal: AbortSignal.timeout(12000),
    });
  const [res, stars] = await Promise.all([
    get('/releases/latest'),
    get('')
      .then((response) => (response.ok ? response.json() : null))
      .then((repo) => repo?.stargazers_count)
      .catch(() => undefined),
  ]);
  if (!res.ok) throw new Error(`GitHub releases API returned ${res.status}`);
  const release = await res.json();
  const dmg = release.assets.find((a) => a.name.endsWith('.dmg'));
  if (!dmg) throw new Error(`Release ${release.tag_name} has no .dmg asset`);
  const version = release.tag_name.replace(/^v/, '');
  return { version, dmg, release, stars, faq: questions(version) };
}

function questions(version) {
  return [
    {
      q: 'What is Perry?',
      a: `Perry is a free, open-source AI helper that lives in your Mac’s notch. Ask how to do something in any app, and Perry points at each control in turn. Ask it to do the task, and it does the work while you watch, with a stop button always in reach.`,
    },
    {
      q: 'How do I ask Perry something?',
      a: `Hold ⌃⌥ and talk, or double-tap ⌃ to type. Perry opens from the notch at the top of your screen and answers there.`,
    },
    {
      q: 'What does it cost?',
      a: `Perry is free and open source under ${LICENSE.name}. You don’t need a Perry account or subscription. Your AI provider may charge for a plan or API use.`,
    },
    {
      q: 'Which AI plans can I use?',
      a: `Claude and ChatGPT connect directly. Google AI Pro and Ultra, GitHub Copilot, Cursor, Grok, Mistral, Kimi and others connect through their own coding agents, which you can add in Perry’s settings. You can also use an API key or a local model.`,
    },
    {
      q: 'Which Macs does it run on?',
      a: `Macs with Apple silicon on macOS 14 or later. Macs without a notch get the same home at the top edge of the screen.`,
    },
    {
      q: 'What can it see?',
      a: `The window you’re working in, or your whole screen when a task needs more than one window, and only during a session you start. Perry never reads or acts in a password manager, and it asks before it looks at a banking, sign-in or checkout window. It explains Accessibility, Screen Recording and Microphone access before macOS asks for each one.`,
    },
    {
      q: 'Does it keep my screenshots?',
      a: `No. Screenshots stay in memory while you work together. Perry never saves them.`,
    },
    {
      q: 'Where do my requests go?',
      a: `Straight from your Mac to the brain you pick: your Claude, ChatGPT, Google or Copilot plan, an API key, or a model on your own Mac. Perry has no server and no telemetry. API keys stay in the macOS Keychain.`,
    },
    {
      q: 'Will it act without asking?',
      a: `Only on what you asked for. If you say “send it”, Perry sends it. If sending, paying or deleting wasn’t part of your request, Perry stops and waits for your click or a key.`,
    },
    {
      q: 'Is there a free alternative to OpenAI Skydive?',
      a: `Yes, Perry is one. Skydive comes with ChatGPT Pro, from $100 a month, and needs macOS 26. Perry is free, runs on macOS 14 or later, and works with the AI plan or API key you already have.`,
    },
    {
      q: 'Is it out yet?',
      a: `Yes. Perry ${version} is a public beta, signed with a Developer ID and notarized by Apple. Download it from GitHub. Later versions arrive through the built-in updater.`,
    },
  ];
}
