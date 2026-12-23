export const SITE = 'https://perry.hridya.tech/';
export const REPO = 'hridaya423/perry';
export const GITHUB = 'https://github.com/' + REPO;
export const WRITEUP = 'https://www.hridya.tech/projects/perry';
export const title = 'Perry | Control your computer in real time.';
export const description =
  'Control your Mac by voice. Perry points, clicks and types as you speak. Free and open source. Apple silicon, macOS 14+.';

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
      a: `Perry is free and open source under Apache 2.0. You don’t need a Perry account or subscription. Your AI provider may charge for a plan or API use.`,
    },
    {
      q: 'Which Macs does it run on?',
      a: `Macs with Apple silicon on macOS 14 or later. Macs without a notch get the same home at the top edge of the screen.`,
    },
    {
      q: 'What can it see?',
      a: `Only the window you’re working in, and only during a session you start. Perry never reads or acts in banking, password manager or checkout windows. It explains Accessibility, Screen Recording and Microphone access before macOS asks for each one.`,
    },
    {
      q: 'Does it keep my screenshots?',
      a: `No. Screenshots stay in memory while you work together. Perry never saves them.`,
    },
    {
      q: 'Where do my requests go?',
      a: `Straight from your Mac to the brain you pick: your ChatGPT or Claude plan, an API key, or a model on your own Mac. Perry has no server and no telemetry. API keys stay in the macOS Keychain.`,
    },
    {
      q: 'Will it act without asking?',
      a: `Not on anything that can’t be undone. Sending, deleting, overwriting and buying wait for your click. Your voice alone is never enough.`,
    },
    {
      q: 'Is it out yet?',
      a: `Yes. Perry ${version} is a public beta, signed with a Developer ID and notarized by Apple. Download it from GitHub. Later versions arrive through the built-in updater.`,
    },
  ];
}
