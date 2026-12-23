// Screenshot the site at scroll positions. Usage: node scripts/tour.cjs <outdir> [w] [h] [reduced]
// Positions are "selector@fraction" of that element's scrollable span, or plain px.
const { chromium } = require(
  process.env.PW || '/Users/hridyaagrawal/Honey/silk-reel/node_modules/playwright',
);
const fs = require('node:fs');

(async () => {
  const [out, w = 1440, h = 900, red] = process.argv.slice(2);
  const stops = (
    process.env.STOPS ||
    (red ? 'flight@0,flight@1,.models@0,end' : 'flight@0,flight@0.49,flight@1,.models@0,end')
  ).split(',');
  fs.mkdirSync(out, { recursive: true });
  const b = await chromium.launch({
    channel: 'chrome',
    args: ['--use-angle=metal', '--enable-gpu', '--ignore-gpu-blocklist'],
  });
  const mobile = +w < 600;
  const p = await b.newPage({
    viewport: { width: +w, height: +h },
    deviceScaleFactor: mobile ? 2 : 1,
    isMobile: mobile,
    hasTouch: mobile,
    reducedMotion: red ? 'reduce' : 'no-preference',
  });
  const errs = [];
  p.on('pageerror', (e) => errs.push(e.message));
  p.on('console', (m) => {
    if (['error', 'warning'].includes(m.type())) errs.push(m.text());
  });
  await p.goto('http://127.0.0.1:8790/');
  await p.waitForTimeout(3200);
  let i = 0;
  for (const s of stops) {
    const y = await p.evaluate((s) => {
      const map = { flight: '.hero' };
      if (s === 'end') return document.documentElement.scrollHeight;
      if (/^\d+$/.test(s)) return +s;
      const [sel, f] = s.split('@');
      const el = document.querySelector(map[sel] || sel);
      const top = el.getBoundingClientRect().top + scrollY;
      const span = sel === 'flight' ? el.offsetHeight : el.offsetHeight * 0.6;
      return top + span * +f;
    }, s);
    await p.evaluate((y) => {
      window.scrollTo({ top: y, behavior: 'instant' });
    }, y);
    await p.mouse.move(+w * 0.62, +h * 0.4);
    await p.waitForTimeout(+(process.env.SETTLE || (s.startsWith('.speed') ? 2100 : 1100)));
    await p.screenshot({
      path: `${out}/${String(i++).padStart(2, '0')}-${s.replace(/[^a-z0-9.@]/gi, '')}.png`,
    });
  }
  if (errs.length) console.log([...new Set(errs)].join('\n'));
  await b.close();
})();
