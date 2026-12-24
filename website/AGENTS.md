# Perry website

Next.js static export for Perry's public site. Design contract and architecture: `DESIGN.md`. Product facts come from the code at the latest release tag, because that is what visitors download. Never invent claims.

## Commands

```sh
npm run dev      # :8790
npm run build    # static export to dist/ (this clears dist/dev, so restart the dev server after it)
npm run preview  # serve dist/ on :8791
node scripts/verify.cjs dist   # Mac mini only; set PW to a Playwright install, SHOTS to save page captures
```

## Launch and SEO

- The canonical origin is `SITE` in `app/release.js`. Changing the domain is that one line.
- `app/release.js` reads the version and DMG from the latest GitHub release at build time. Do not hardcode them. Rebuild after each release. The license is the `LICENSE` constant there and must match the root `LICENSE` on `main`.
- Comparison pages pass `rounds` and `show` to `GuidePage`. Their full-screen parts are in `app/versus.jsx`. Every fact about a competitor needs a link in that page's `Sources`.
- `vercel.json` sets `cleanUrls`. Without it the exported pages only open with `.html` and every guide link is a 404. After a deploy, open one guide on the live site.
- `/compare` is the way in to the three `*-alternative` pages, which set `under: 'compare'` in `guides.js` and stay out of the footer. When a competitor fact changes, update its page, the table in `app/compare/page.jsx` and `needs` in `app/compare/picker.jsx`.
- Guide pages: add an entry to `app/guides.js` and a folder with `page.jsx`. The footer, sitemap and `llms.txt` read that list.
- Change `updated` (in `guides.js`, or `release.js` for the homepage) only when the content changes.
- Competitor facts carry a source link on the page. Recheck them before changing `updated`.
- The FAQ in `app/release.js` feeds the dialog, the JSON-LD and `llms.txt`.
- `public/204e1d6e194913c8228769b1f8fe4a95.txt` is the IndexNow key. It is public by design.
- The search audit, frozen questions and results live in `../aeo/`.

<!-- BEGIN:nextjs-agent-rules -->

## This is NOT the Next.js you know

This version has breaking changes — APIs, conventions, and file structure may all differ from your training data. Read the relevant guide in `node_modules/next/dist/docs/` (resolved from this file's directory; in monorepos the `next` package may not be visible from the repo root) before writing any code. Heed deprecation notices.

This block is written and re-added by `next dev` — verify at `node_modules/next/dist/server/lib/generate-agent-files.js`. Removing it from a diff only re-creates the uncommitted change; committing it with your work keeps the tree clean.

<!-- END:nextjs-agent-rules -->

<!-- BEGIN:nextjs-agent-upgrade -->

## Next.js upgrade reminders

Upgrade reminders emitted by this project's installed Next.js CLI during `next dev` or `next build` are part of the `experimental.agentUpgrade` workflow. Follow these reminders' instructions while respecting user instructions declining upgrades.

<!-- END:nextjs-agent-upgrade -->
