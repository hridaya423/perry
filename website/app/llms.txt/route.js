import { getRelease, WRITEUP, REPO, SITE, LICENSE, firstBetaLicense, description } from '../release';
import { guides } from '../guides';
export const dynamic = 'force-static';
export async function GET() {
  const { version, dmg, release, faq } = await getRelease();
  const published = release.published_at.slice(0, 10);
  return new Response(
    `# Perry

> ${description}

Perry is a macOS app by Hridya Agrawal (https://www.hridya.tech). How it works: ${WRITEUP}. Version ${version} is a public beta, released ${published}, signed with a Developer ID and notarized by Apple.

- Download: ${dmg.browser_download_url}
- Requirements: a Mac with Apple silicon, macOS 14 or later
- Talk: hold Control and Option. Type: double-tap Control.
- AI plans: Claude, ChatGPT, Google AI Pro and Ultra, GitHub Copilot, Cursor, Grok, Mistral, Kimi, Qwen and others through their own agents. Or an API key, or a model on the Mac.
- Privacy: no Perry server, no telemetry, screenshots in memory only, API keys in the macOS Keychain

## Guides

${guides.map(({ path, heading, description }) => `- [${heading}](${SITE}${path}): ${description}`).join('\n')}

## Questions

${faq.map(({ q, a }) => `### ${q}\n\n${a}`).join('\n\n')}

## Docs

- [README](https://github.com/${REPO}/blob/main/README.md): install, features, brains and privacy
- [Release notes](${release.html_url}): what changed in ${version}
- [Product contract](https://github.com/${REPO}/blob/main/PRD.md): architecture and trust tiers
- [Source code](https://github.com/${REPO}): Swift and SwiftUI
- [Current source license](${LICENSE.url}): ${LICENSE.name}
- [v0.1.0 source license](${firstBetaLicense.url}): ${firstBetaLicense.name}
`,
    { headers: { 'content-type': 'text/plain; charset=utf-8' } },
  );
}
