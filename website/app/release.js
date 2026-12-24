export const SITE = 'https://perry.hridya.tech/';
export const socialImage = {
  url: '/og.png?v=flight',
  width: 1200,
  height: 630,
  alt: 'Perry. Control your Mac as you speak. A cursor leaves a trail of orange and blue light.',
};
export const REPO = 'hridaya423/perry';
export const GITHUB = 'https://github.com/' + REPO;
export const WRITEUP = 'https://www.hridya.tech/projects/perry';
export const title = 'Perry | Free AI that controls your Mac by voice';
export const description =
  'Ask Perry how to do something and it points at each control. Or let it click and type for you. Free and open source for Apple silicon, macOS 14+.';
export const LICENSE = { name: 'Apache 2.0', url: GITHUB + '/blob/main/LICENSE' };
export const updated = '2026-12-24';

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
      a: `Perry for Mac is a free, open-source AI assistant by Hridya Agrawal. It lives in your Mac’s notch. Ask how to do something in any app, and Perry points at each control in turn. Ask it to do the task, and it does the work while you watch, with a stop button always in reach.`,
    },
    {
      q: 'How do I ask Perry something?',
      a: `Hold ⌃⌥ and talk, or double-tap ⌃ to type. Perry opens from the notch at the top of your screen and answers there.`,
    },
    {
      q: 'What does it cost?',
      a: `Perry is free. You don’t need a Perry account or subscription. Your AI provider may charge for a plan or API use.`,
    },
    {
      q: 'Which license does Perry use?',
      a: `${LICENSE.name}, starting with version 0.2.0. The first beta, 0.1.0, was released under AGPL v3.`,
    },
    {
      q: 'Which AI plans can I use?',
      a: `Connect Claude through Claude Code or ChatGPT through Codex. Google AI Pro and Ultra, GitHub Copilot, Cursor, Grok, Mistral, Kimi and others connect through their own coding agents, which you can add in Perry’s settings. You can also use an API key or a local model.`,
    },
    {
      q: 'Which Macs does it run on?',
      a: `Macs with Apple silicon on macOS 14 or later. Macs without a notch get the same home at the top edge of the screen.`,
    },
    {
      q: 'What can it see?',
      a: `The window you’re working in, or your whole screen when a task needs more than one window, and only during a session you start. Perry stays out of known password managers. It asks before it looks at a window whose title mentions banking, sign-in or payment, unless your request is about that window. It checks for English words, so it can miss unusual titles and other languages. Close sensitive windows before starting.`,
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
      a: `Asking is your approval. If you say “send this email”, Perry sends it. If a step would send, pay for or delete something you didn’t ask for, Perry stops and shows you first. It goes by the English names on buttons, so it can miss some. You can stop it at any time.`,
    },
    {
      q: 'Is there a free alternative to OpenAI Skydive?',
      a: `Yes, Perry is one. Regular Skydive access requires an eligible ChatGPT Pro plan or Business Premium seat and macOS 26 or later on a Mac. Perry is free, runs on macOS 14 or later, and works with the AI plan or API key you already have.`,
    },
    {
      q: 'Is it out yet?',
      a: `Yes. Perry ${version} is a public beta, signed with a Developer ID and notarized by Apple. Download it from GitHub. Later versions arrive through the built-in updater.`,
    },
  ];
}
