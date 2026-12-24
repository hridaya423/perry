# Control your computer in real time.

The site is a Next.js static export. Run `npm ci` in `website/`, then `npm run dev` on port 8790. `npm run build` exports to `dist/`. `npm run preview` serves the export on port 8791.

The star count is a build-time snapshot of the GitHub repository. If that lookup fails the link reads GitHub. The server components and the text route read the latest public GitHub release at build time. Set `GITHUB_TOKEN` in the build environment if the public API rate limit is a problem. Rebuild after a release to update both download links and the software metadata.

## Following the pointer

The [Afterburn study](../docs/design/2026-12-23-flyby/03-afterburn.png) sets the composition. In `src/flight/swift.js`, one SVG outline opens its wings and folds into the cursor. The WebGL2 shader in `src/afterburn-shader.js` traces the two wingtips and tail. Each slice of the wake keeps its earlier heading and scale as the cursor banks.

`src/afterburn.js` ties the dive to native scrolling. After a layout change, `src/flight/course.js` measures the gaps between lines of text and plots a route to Play or the selected example. The route accounts for the tilted flight on phones. The launch runs once. Clicking the artwork leaves it in flight. With reduced motion, the hero stays still and the visitor starts playback. The Canvas fallback in `src/flight/exposure.js` also draws the PDF poster.

Headings use the bundled Inter variable font except in the comparison, which uses Archivo with a wider heading and tabular times. The Express wordmark, flock and PDF share the paths in `src/identity.js`. After editing the logo, run `node scripts/wordmark.mjs` from `website/` to refresh the website SVG and both desktop assets. The website uses orange on black. The desktop sidebars tint the SVG to match the current text color. The headline is platform neutral. The download and examples describe the current Mac release.

The demo in `app/examples.jsx` plays the synthesized [Air Mail command](../docs/design/2026-12-23-airmail/README.md) when the cursor first reaches Play. A trusted page click lets the demo request sound on landing. Scrolling alone keeps it muted. If the browser blocks sound, the demo retries muted. The Speed link skips the demo. Playback time drives the waveform, Clock and Stopwatch. The order follows [EarlyTalkTests](../AppTests/EarlyTalkTests.swift). The timing illustrates the interaction and does not measure agent latency. The PDF and editable note stay in the browser.

After the model picker, the filmstrip and Finder house in `app/routine.jsx` use two lazy-loaded WebPs. The frame buttons and slider replay three steps ending at a draft. The house overlays the clock, queued swift, memory note and drawing on one still. Keep the SVG viewBox and room targets aligned with the artwork if it changes. The examples follow v0.1.0. Three background tasks can run at once, schedules need an awake and unlocked Mac, and memory starts off. The site's motion switch and the system preference disable transitions.

The comparison in `app/compare.jsx` follows native scrolling from OSWorld-50 to Aim Trainer. In `src/race-motion.js`, the times roll between results and the trails follow the change in rank. OSWorld-50 opens one extra lane above Perry. Scrolling back reverses the movement. Selecting a benchmark moves to the same point in the scroll. With reduced motion the controls switch views in place. OSWorld-50 retains the median or mean selection when you switch back. Aim Trainer shows the published mean per target. Each view puts the shortest time first. Perry stays unmeasured until a benchmark is published.

The [FlashCUA study](https://cmu-l3.github.io/blog/2026/flashcua/) supplies OSWorld-50 task times and scores for Qwen4 and both Skydive modes, plus average Aim Trainer reaction times. Keep the two experiments separate. Changes to the results in `app/benchmarks.js` should include updates to the takeaways in `app/compare.jsx` and checks in `scripts/verify.cjs`.

The [model picker](../docs/design/2026-12-23-wake/index.html) uses WebGL2 in `src/wake.js` and `src/wake-shader.js`. Update names and setup text in `src/providers.js` against the app’s [provider presets](../Packages/PerryBrain/Sources/PerryBrain/Providers/ProviderPreset.swift). Each button and its 3D mark share an SVG outline. The renderer turns the outline into a distance field, traces the side walls and lights the bevel. Light travels from the selected provider to Perry’s beak and out along both wings. The names stay visible on a scrollable strip. A horizontal swipe on the artwork changes the provider. With reduced motion, the connection stays still. If WebGL is unavailable, Canvas draws the same connection to the selected SVG.

The [flock](../docs/design/2026-12-23-pursuit/flock.html) gathers from a line of swifts. Birds near a moving pointer bank and catch the light, then settle as it stops. The flock holds its shape through clicks and while visitors use the footer links. The keyboard motion control near the skip link and the system preference share `src/motion.js`.

## Guide pages

The setup, uses and privacy pages share `app/guide-page.jsx` and `app/guides.css`. The wake under each heading is a static SVG in the hero's colors, and they have no client script of their own.

Comparison pages open with `Burn` (`src/burn.js`). The rival's fact fills the screen in gray, and scrolling flies the bird through it, leaving Perry's answer behind. Keep each answer to one or two short words, since both sides share one type size. The same facts are in the exported HTML and show as plain text with reduced motion, without scripts or without WebGL.

The Skydive page draws 17,719 birds, one per target hit in the lab run described in `docs/perry-latency.md`, plus one for the miss. Change the count only with a new run. The HeyClicky page flies to real elements on the page, so its selectors must keep matching; the site check presses every question. Speed against competitors stays off these pages until Perry has a published benchmark.

## Verification

Run checks on the Mac mini. Sync `dist/` and `scripts/verify.cjs` together. Set `PW` to an existing Playwright installation and run `node scripts/verify.cjs dist` there. The checks serve the export through Playwright routing. Repeat with `WK=1` where WebKit is installed.

Reload to see the launch. Click the trail to check that the flight continues. Scroll during launch, then reverse through the turn. Check that the wake stays attached and the cursor clears the text on desktop and phone. Verify playback, the PDF, provider changes and the flock. Refresh the social image from a 1200 × 630 browser capture with reduced motion enabled. Only the sharing metadata uses this image.
