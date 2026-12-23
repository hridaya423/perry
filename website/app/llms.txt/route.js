import { getRelease, WRITEUP, REPO, description } from '../release';
export const dynamic = 'force-static';
export async function GET() {
  const { version, dmg, release, faq } = await getRelease();
  const published = release.published_at.slice(0, 10);
  return new Response(
    `# Perry

> ${description}

Perry is a macOS app by Hridya Agrawal (https://www.hridya.tech). How it works: ${WRITEUP}. Version ${version} is a public beta, released ${published}, signed with a Developer ID and notarized by Apple. It is free and open source under Apache 2.0.

- Download: ${dmg.browser_download_url}
- Requirements: a Mac with Apple silicon, macOS 14 or later
- Talk: hold Control and Option. Type: double-tap Control.
- Brains: a ChatGPT plan, a Claude plan with Claude Code, an API key (OpenAI, Anthropic, Gemini, OpenRouter and others), or a model on the Mac
- Privacy: no Perry server, no telemetry, screenshots in memory only, API keys in the macOS Keychain

## Questions

${faq.map(({ q, a }) => `### ${q}\n\n${a}`).join('\n\n')}

## Docs

- [README](https://github.com/${REPO}/blob/main/README.md): install, features, brains and privacy
- [Release notes](${release.html_url}): what changed in ${version}
- [Product contract](https://github.com/${REPO}/blob/main/PRD.md): architecture and trust tiers
- [Source code](https://github.com/${REPO}): Swift and SwiftUI, Apache 2.0
`,
    { headers: { 'content-type': 'text/plain; charset=utf-8' } },
  );
}
