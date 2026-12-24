const { chromium, webkit } = require(
  process.env.PW || '/Users/hridyaagrawal/Honey/silk-reel/node_modules/playwright',
);
const assert = require('node:assert/strict');
const path = require('node:path');
const fs = require('node:fs');

async function movement(page, paused) {
  const capture = async () =>
    (
      await page.screenshot({
        clip: { x: 0, y: 330, width: 1330, height: 570 },
      })
    ).toString('base64');
  const first = await capture();
  await page.waitForTimeout(330);
  const second = await capture();
  const delta = await page.evaluate(
    async (images) => {
      const frames = await Promise.all(
        images.map(async (data) => {
          const picture = new Image();
          picture.src = 'data:image/png;base64,' + data;
          await picture.decode();
          const canvas = document.createElement('canvas');
          canvas.width = picture.width;
          canvas.height = picture.height;
          const ctx = canvas.getContext('2d');
          ctx.drawImage(picture, 0, 0);
          return ctx.getImageData(0, 0, picture.width, picture.height).data;
        }),
      );
      const regions = {
        filaments: [10, 50, 228, 200],
        swift: [258, 62, 470, 199],
        pressure: [501, 65, 954, 182],
        cursor: [992, 17, 1254, 251],
      };
      const changes = {};
      for (const [key, [x, y, right, bottom]] of Object.entries(regions)) {
        let count = 0;
        for (let i = y; i < bottom; i++)
          for (let j = x; j < right; j++) {
            const offset = (1330 * i + j) * 4;
            if (Math.abs(frames[1][offset] - frames[0][offset]) > 3) count++;
          }
        changes[key] = +((count * 100) / ((right - x) * (bottom - y))).toFixed(2);
      }
      return changes;
    },
    [first, second],
  );
  console.log(paused ? 'paused' : 'flight', 'changed pixels (%)', delta);
  for (const [part, pct] of Object.entries(delta)) {
    assert.ok(paused ? pct === 0 : pct > 0.22, part + ' changed ' + pct + '%');
  }
}

async function flight(page, click) {
  const stage = page.locator('.flight');
  assert.equal(await stage.evaluate((el) => el.tabIndex), -1);
  await page.waitForFunction(() => document.querySelector('.tip').getScreenCTM().e > 0.9 * innerWidth);
  await page.waitForTimeout(360);
  if (click) {
    const outline = await page.locator('.tip path').getAttribute('d');
    await stage.click();
    await page.waitForTimeout(150);
    assert.equal(await page.locator('.tip path').getAttribute('d'), outline, 'Click restarted the flight');
    assert.ok(await page.locator('audio').evaluate((a) => a.paused));
  }
  const result = await page.evaluate(async () => {
    const flight = document.querySelector('.flight');
    const path = flight.querySelector('.tip path');
    const wake = flight.querySelector('canvas:not([hidden])');
    const play = document.querySelector('#play');
    const audio = document.querySelector('audio');
    const button = play.getBoundingClientRect();
    const travel = Math.max(
      document.querySelector('.hero').getBoundingClientRect().height * 0.8,
      button.top + scrollY + button.height / 2 - 0.8 * innerHeight,
    );
    const length = path.getTotalLength();
    const points = Array.from({ length: 40 }, (_, i) => path.getPointAtLength((i * length) / 40));
    const text = [
      ...document.querySelectorAll('h1, .hero-bottom p, .demo-top h2, .switcher button, .line'),
    ].flatMap((el) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      return [...range.getClientRects()].map((box) => ({
        left: box.left,
        right: box.right,
        top: box.top + scrollY,
        bottom: box.bottom + scrollY,
      }));
    });
    const frame = () => new Promise(requestAnimationFrame);
    for (const fraction of [0.12, 0.23, 0.31, 0.48, 0.54, 0.72, 0.39, 0.78, 0.96, 0.51, 1]) {
      scrollTo({ top: Math.ceil(travel * fraction), behavior: 'instant' });
      await frame();
      await frame();
      const transform = path.getScreenCTM();
      const shape = points.map((p) => p.matrixTransform(transform));
      const { x, y } = shape[0];
      const box = wake.getBoundingClientRect();
      if (x < box.left - 1 || x > box.right + 1 || y < box.top - 1 || y > box.bottom + 1)
        return 'Wake detached at ' + fraction;
      if (shape.some((p) => p.x < 0 || p.x > innerWidth)) return 'Clipped wing at ' + fraction;
      if (
        text.some((r) =>
          shape.some(
            (p) => p.x > r.left && p.x < r.right && p.y + scrollY > r.top && p.y + scrollY < r.bottom,
          ),
        )
      )
        return 'Crossed text at ' + fraction;
      if (fraction < 1 && (!audio.paused || flight.hasAttribute('data-landed'))) return 'Demo started early';
    }
    const { x, y } = new DOMPoint(0, 0).matrixTransform(path.getScreenCTM());
    const target = play.getBoundingClientRect();
    if (Math.hypot(x - target.left - target.width / 2, y - target.top - target.height / 2) > 1)
      return 'Missed the play button';
    return 'landed';
  });
  assert.equal(result, 'landed');
  await page.waitForFunction((sound) => {
    const audio = document.querySelector('audio');
    return (
      document.querySelector('.flight[data-landed]') &&
      audio.muted !== sound &&
      !audio.paused &&
      audio.currentTime > 0.06
    );
  }, click);
  assert.equal(await page.locator('.audio').getAttribute('aria-pressed'), String(click));
  await page.evaluate(() => scrollTo({ top: 0, behavior: 'instant' }));
  await page.waitForFunction(() => document.querySelector('.flight:not([data-landed])'));
}

async function checkProvider(page) {
  const art = page.locator('.models .art');
  const image = await art.screenshot({ scale: 'css' });
  const coverage = await page.evaluate(async (src) => {
    const img = new Image();
    img.src = 'data:image/png;base64,' + src;
    await img.decode();
    const c = document.createElement('canvas');
    c.width = c.height = 96;
    const ctx = c.getContext('2d');
    ctx.drawImage(
      img,
      img.width * 0.56,
      img.height * 0.14,
      img.width * 0.38,
      img.height * 0.72,
      0,
      0,
      96,
      96,
    );
    const pixels = ctx.getImageData(0, 0, 96, 96).data;
    let lit = 0;
    for (let i = 0; i < pixels.length; i += 4) if (pixels[i] > 110) lit++;
    ctx.drawImage(img, 0, 0, 96, 96);
    const strip = (x) =>
      ctx.getImageData(x, 40, 2, 32).data.some((channel, i) => i % 4 !== 3 && channel > 80);
    const bird = ctx.getImageData(0, 40, 27, 32).data;
    const columns = new Set();
    for (let i = 0; i < bird.length; i += 4) {
      if (bird[i] > 190 && bird[i + 1] > 162 && bird[i + 2] > 140) columns.add((i / 4) % 27);
    }
    return {
      mark: lit / (96 * 96),
      between: strip(38),
      beyond: strip(0),
      bird: columns.size / 96,
    };
  }, image.toString('base64'));
  assert(
    coverage.mark > 0.1 && coverage.mark < 0.82,
    'Expected the Claude outline and open space between the arms',
  );
  assert(coverage.between && !coverage.beyond, 'The light from the provider should end at the bird');
  assert(coverage.bird >= (page.viewportSize().width <= 640 ? 0.15 : 0.125), 'Perry should stay prominent');
}

async function checkRaceArtwork(page) {
  await page.waitForFunction(() =>
    [...document.querySelectorAll('#compare .finish-flag, #compare li:not([aria-hidden]) canvas')].every(
      (c) =>
        c
          .getContext('2d')
          .getImageData(c.width / 2, 0, 1, c.height)
          .data.some((v) => v > 24),
    ),
  );
}

async function checkBenchmarks(page, reduce) {
  const section = page.locator('#compare');
  const tabs = section.locator('.events button');
  const metric = section.getByRole('group', { name: 'Time per task' }).getByRole('button');
  const score = () => section.locator('.entrant b:not([aria-hidden] *)').allTextContents();
  const times = () => section.locator('.finish:not([aria-hidden] *)').allTextContents();
  const go = async (position) => {
    await section.evaluate((root, p) => {
      const board = root.querySelector('.standings');
      const start = root.getBoundingClientRect().top + scrollY - parseFloat(getComputedStyle(board).top);
      const distance = root.offsetHeight - board.offsetHeight;
      window.scrollTo({ top: start + distance * p, behavior: 'instant' });
    }, position);
  };
  const onView = async (index) => {
    await page.waitForFunction(
      (i) =>
        document.querySelectorAll('#compare .events button')[i].getAttribute('aria-pressed') === 'true' &&
        !document.querySelector('#compare .standings[data-moving]'),
      index,
    );
    const box = await section.locator('.events').boundingBox();
    const note = await section.locator('.timing-notes > button').boundingBox();
    if (!reduce) {
      assert(box.y >= 0 && note.y + note.height <= page.viewportSize().height + 1, 'Pinned results must fit');
    }
    assert.equal(await section.getByRole('listitem').count(), index === 0 ? 4 : 3);
    assert.equal(await section.locator('li:last-child canvas').count(), 0);
    assert.equal(await section.locator('li:last-child .finish').textContent(), '—');
    return box.y;
  };
  assert.equal(await section.locator('table,.task-picker,.race-toggle').count(), 0);
  assert.deepEqual(await tabs.allTextContents(), ['OSWorld-50', 'Aim Trainer']);
  await go(0);
  const y = await onView(0);
  assert.deepEqual(await section.locator('.entrant strong:not([aria-hidden] *)').allTextContents(), [
    'FlashCUA',
    'Skydive',
    'Skydive',
    'Perry',
  ]);
  assert.deepEqual(await times(), ['6.36s', '7.98s', '13.40s', '—']);
  assert.deepEqual(await score(), ['75.8%', '88.3%', '87.6%']);
  assert.equal(await section.locator('a[download]').count(), 0);
  assert.equal(
    await section.locator('.timing-notes > p a').getAttribute('href'),
    'https://cmu-l3.github.io/blog/2026/flashcua/',
  );
  await checkRaceArtwork(page);
  const tails = await section.locator('li:not([aria-hidden]) .elapsed canvas').evaluateAll((canvases) =>
    canvases.map((canvas) => {
      const ctx = canvas.getContext('2d');
      const lit = (x) =>
        ctx.getImageData(x, 0, 1, canvas.height).data.filter((v, i) => i % 4 === 3 && v > 15).length;
      return lit(canvas.width * 0.85) > lit(canvas.width * 0.96) && lit(canvas.width - 1) === 0;
    }),
  );
  assert.deepEqual(tails, [true, true, true], 'All wakes should narrow before the tip');
  if (!reduce && page.viewportSize().width === 1440) {
    const motion = await section.evaluate(async (root) => {
      const board = root.querySelector('.standings');
      const start = root.getBoundingClientRect().top + scrollY - parseFloat(getComputedStyle(board).top);
      const step = root.offsetHeight - board.offsetHeight;
      const first = root.querySelector('li');
      const last = root.querySelector('li:last-child');
      const marker = root.querySelector('.events i');
      const positions = new Set();
      const heights = new Set();
      const tips = [...root.querySelectorAll('.elapsed svg')].slice(0, 2);
      for (let i = 1; i <= 36; i++) {
        scrollTo({ top: start + (step * i) / 36, behavior: 'instant' });
        await new Promise(requestAnimationFrame);
        positions.add(Math.round(marker.getBoundingClientRect().left));
        heights.add(first.offsetHeight);
        const [a, b] = tips.map((tip) => tip.getBoundingClientRect());
        if (Math.abs(a.x - b.x) < a.width && Math.abs(a.y - b.y) < a.height) throw Error('Arrows collided');
      }
      return {
        continuous: first.isConnected && last.isConnected,
        steps: positions.size,
        sizes: heights.size,
      };
    });
    assert(motion.continuous, 'Keep the same lanes while switching benchmarks');
    assert(
      motion.steps > 6 && motion.sizes > 6,
      'The marker and lanes should move through intermediate positions',
    );
    await onView(1);
    await go(0.24);
    await onView(0);
    await go(0.2);
    const drift = await section.locator('.events i').evaluate(async (line) => {
      const start = line.getBoundingClientRect().left;
      let max = 0;
      for (let i = 0; i < 8; i++) {
        await new Promise(requestAnimationFrame);
        max = Math.max(max, Math.abs(line.getBoundingClientRect().left - start));
      }
      return max;
    });
    assert(drift < 1, 'Resuming the same scroll direction should keep the selected marker in place');
    await go(0);
  }
  const method = section.getByRole('button', { name: 'How timing works' });
  await method.click();
  assert.match(await section.locator('dialog[open]').innerText(), /50 OSWorld tasks/);
  await page.keyboard.press('Escape');
  assert(await method.evaluate((el) => document.activeElement === el));
  await metric.last().click();
  assert.deepEqual(await times(), ['13.0s', '16.1s', '20.7s', '—']);
  assert.deepEqual(await score(), ['88.3%', '75.8%', '87.6%']);
  if (!reduce) {
    for (const i of [1, 0]) {
      await go(i);
      assert(Math.abs((await onView(i)) - y) < 2, 'The benchmark buttons must stay in place');
      if (i === 0) assert.deepEqual(await times(), ['13.0s', '16.1s', '20.7s', '—']);
      if (i === 1) assert.deepEqual(await times(), ['219ms', '504ms', '—']);
    }
    if (page.viewportSize().width === 1440) {
      await tabs.first().press('PageDown');
      await page.waitForTimeout(600);
      await onView(1);
      await go(0);
      await onView(0);
    }
  } else {
    assert(await section.evaluate((el) => el.offsetHeight === el.querySelector('.standings').offsetHeight));
  }
  await tabs.last().press('Enter');
  await onView(1);
  assert.deepEqual(await times(), ['219ms', '504ms', '—']);
  assert.equal(await metric.count(), 0);
  await method.click();
  assert.match(await section.locator('dialog[open]').innerText(), /Aim Trainer/);
  await page.keyboard.press('Escape');
  await tabs.first().click();
  await onView(0);
  assert.deepEqual(await times(), ['13.0s', '16.1s', '20.7s', '—']);
}

async function verify(browser, root, width, height, reduce) {
  const page = await browser.newPage({
    viewport: { width, height },
    reducedMotion: reduce ? 'reduce' : 'no-preference',
    isMobile: width < 600,
    hasTouch: width < 600,
  });
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(m.text());
  });
  page.setDefaultTimeout(6500);
  let resume;
  const scripts = new Promise((resolve) => {
    resume = resolve;
  });
  await page.route('http://perry.test/**', async (route) => {
    const url = new URL(route.request().url());
    if (reduce && url.pathname.endsWith('.js')) await scripts;
    const file = url.pathname === '/' ? '/index.html' : url.pathname;
    return route.fulfill({
      path: path.join(root, path.extname(file) ? file : file + '.html'),
    });
  });
  const bitmaps = [];
  page.on('request', (req) => {
    if (req.resourceType() === 'image' && !/icon/.test(req.url())) bitmaps.push(req.url());
  });
  const check = async (selector) => page.locator(selector).waitFor({ state: 'visible' });
  await page.goto('http://perry.test/', {
    waitUntil: reduce ? 'commit' : 'load',
  });
  let firstOutline;
  if (reduce) {
    await check('.flight:not([data-ready]) .resting');
    assert.equal(await page.locator('.tip').evaluate((el) => getComputedStyle(el).opacity), '1');
    firstOutline = await page.locator('.tip path').getAttribute('d');
  }
  resume();
  await check('.flight canvas:visible');
  await page.waitForFunction(() => document.querySelector('.tip').style.opacity === '1');
  if (reduce) assert.equal(await page.locator('.tip path').getAttribute('d'), firstOutline);
  assert.ok(
    await page.locator('.hero .download').evaluate((el) => el.getBoundingClientRect().bottom <= innerHeight),
    'Download must fit in the hero viewport',
  );
  assert.equal(await page.evaluate(() => document.body.scrollWidth), width);
  assert.equal(
    await page.innerText('h1').then((text) => text.replace(/\s+/g, ' ')),
    'Control your computer in real time.',
  );
  if (width === 1200) {
    const headlineVisible = await page.evaluate(() => {
      const heading = document.querySelector('h1');
      const canvas = document.querySelector('.flight canvas:not([hidden])');
      return (
        heading.getBoundingClientRect().bottom <= canvas.getBoundingClientRect().top ||
        Number(getComputedStyle(heading).zIndex) > 0
      );
    });
    assert.ok(headlineVisible, 'The sharing preview must keep the headline above the flight');
  }
  assert.match(await page.locator('[data-get]').first().getAttribute('href'), /\.dmg$/);
  assert.equal(await page.locator('.brand path').count(), 6);
  const paths = (selector) =>
    page.locator(selector).evaluateAll((els) => els.map((el) => el.getAttribute('d')));
  const logo = await paths('.brand path');
  assert.deepEqual(await paths('.word path'), logo.slice(1));
  assert.deepEqual(await paths('#compare .entrant svg path'), logo);
  const standalone = fs.readFileSync(path.join(root, 'perry.svg'), 'utf8');
  assert.deepEqual(
    Array.from(standalone.matchAll(/<path [^>]*?d="([^"]+)"/g), (m) => m[1]),
    logo,
  );
  if (width === 1440) {
    await page.waitForTimeout(1250);
    if (!process.env.WK) {
      await check('.flight .plume');
      const error = await page.locator('.plume').evaluate((c) => c.getContext('webgl2').getError());
      assert.equal(error, 0);
      const session = await page.context().newCDPSession(page);
      for (const deviceScaleFactor of [2, 1]) {
        await session.send('Emulation.setDeviceMetricsOverride', {
          width,
          height,
          mobile: false,
          deviceScaleFactor,
        });
        await page.waitForFunction((ratio) => {
          const canvas = document.querySelector('.plume');
          return ratio === 1 ? canvas.width === canvas.clientWidth : canvas.width > canvas.clientWidth;
        }, deviceScaleFactor);
      }
      await session.detach();
    }
    await movement(page, false);
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.waitForTimeout(200);
    await movement(page, true);
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    if (!process.env.WK) {
      await page.locator('.plume').evaluate((canvas) => {
        window.contextTest = canvas.getContext('webgl2').getExtension('WEBGL_lose_context');
        window.contextTest.loseContext();
      });
      await check('.fallback');
      await page.waitForFunction(() => {
        const c = document.querySelector('.fallback');
        return c
          .getContext('2d')
          .getImageData(c.width / 2, 0, 1, c.height)
          .data.some((v) => v > 100);
      });
      await page.evaluate(() => window.contextTest.restoreContext());
      await check('.plume');
      await page.waitForTimeout(250);
      await movement(page, false);
    }
  }
  assert.deepEqual(bitmaps, [], 'Artwork below the fold loaded before scrolling');
  if (!reduce) await flight(page, width === 1440 || width === 390);
  await page.click('header a[href="#examples"]');
  await page.waitForFunction(() => {
    const demo = document.querySelector('#examples');
    return (
      Math.abs(demo.getBoundingClientRect().top - parseFloat(getComputedStyle(demo).scrollMarginTop)) < 3
    );
  });
  await page.waitForTimeout(120);
  assert.ok(await page.locator('.demo-top h2').evaluate((h) => h.getBoundingClientRect().top >= 0));
  if (reduce) assert.equal(await page.locator('audio').evaluate((a) => a.paused), true);
  else assert.ok(await page.locator('.flight[data-landed]').count());
  if ((await page.locator('.audio').getAttribute('aria-pressed')) === 'true') {
    await page.click('.audio');
    assert.ok(await page.locator('audio').evaluate((a) => a.muted));
  }
  await page.click('.audio');
  await page.waitForFunction(() => {
    const el = document.querySelector('audio');
    return !el.muted && el.currentTime > 0.09;
  });
  await page.click('#play');
  assert.equal(await page.locator('audio').evaluate((a) => a.paused), true);
  await page.locator('#examples input[type=range]').press('End');
  await page.click('.timer');
  await check('[aria-label="Resume stopwatch"]');
  const nextExample = page.locator('.switcher button').nth(1);
  await nextExample.scrollIntoViewIfNeeded();
  const scroll = await page.evaluate(() => scrollY);
  await nextExample.click();
  await page.waitForTimeout(160);
  assert(Math.abs(scroll - (await page.evaluate(() => scrollY))) < 4, 'example tab shifted the page');
  await page.click('.menu button');
  await check('.sheet');
  await page.click('.pill');
  await page.click('.pill');
  const [download] = await Promise.all([
    page.waitForEvent('download'),
    page.click('.sheet button', { noWaitAfter: true }),
  ]);
  assert.equal(download.suggestedFilename(), 'Perry.pdf');
  assert.equal(
    fs
      .readFileSync(await download.path())
      .subarray(0, 5)
      .toString(),
    '%PDF-',
  );
  await page.locator('.switcher button').nth(2).click();
  await page.locator('textarea').focus();
  await page.locator('textarea').selectText();
  await page.keyboard.insertText('My version');
  await page.waitForTimeout(120);
  assert.equal(await page.inputValue('textarea'), 'My version');
  assert.equal(await page.locator('a').filter({ hasText: /[↗↑→]/ }).count(), 0);
  await checkBenchmarks(page, reduce);
  for (const region of ['header', 'footer']) {
    const links = page.locator(region + ' .support a');
    assert.equal(await links.count(), 2);
    assert.equal(await links.first().getAttribute('href'), 'https://github.com/hridaya423/perry');
    assert.match(await links.first().textContent(), /^[\d,]+$/);
    assert.equal(await links.last().getAttribute('href'), 'https://github.com/sponsors/hridaya423');
  }
  const models = page.locator('.models nav button');
  assert.equal(await models.count(), 26);
  for (const button of await models.all()) {
    await button.click();
    assert.equal(await button.getAttribute('aria-pressed'), 'true');
    assert.equal(await page.innerText('.models h3'), await button.innerText());
    assert.equal(await button.innerText(), await button.getAttribute('aria-label'));
  }
  await models.last().press('ArrowRight');
  assert.equal(await page.innerText('.models h3'), 'Claude');
  await page.keyboard.press('End');
  assert.equal(await page.innerText('.models h3'), 'vLLM');
  await page.keyboard.press('Home');
  await page.getByRole('button', { name: 'Next provider', exact: true }).click();
  assert.equal(await page.innerText('.models h3'), 'ChatGPT');
  await page.getByRole('button', { name: 'Previous provider', exact: true }).click();
  assert.equal(await page.innerText('.models h3'), 'Claude');
  if (!process.env.WK) {
    await page.waitForFunction(() => document.querySelector('#still').hidden);
    const error = await page.evaluate(() =>
      document.querySelector('.models canvas').getContext('webgl2').getError(),
    );
    assert.equal(error, 0);
    if (width === 1440 || width === 390) {
      await page.waitForTimeout(780);
      await checkProvider(page);
      await page.locator('.models .art > canvas').evaluate((canvas) => {
        window.providerTest = canvas.getContext('webgl2').getExtension('WEBGL_lose_context');
        window.providerTest.loseContext();
      });
      await check('#still svg');
      await checkProvider(page);
      await page.evaluate(() => window.providerTest.restoreContext());
      await page.waitForFunction(() => document.querySelector('#still').hidden);
      await checkProvider(page);
    }
  }
  await page.locator('footer').scrollIntoViewIfNeeded();
  await page.waitForFunction(() =>
    document
      .querySelector('footer canvas')
      .getContext('2d')
      .getImageData(0, 0, 1800, 756)
      .data.some((v, i) => i % 4 === 0 && v > 60),
  );
  assert.equal(await page.locator('.flock-actions').count(), 0);
  assert.equal(
    await page
      .locator('footer .credits,footer a[href="#top"],footer a[href$="/LICENSE"],footer .motion-switch')
      .count(),
    0,
  );
  if (!reduce) {
    if (width === 1440) {
      const flock = page.locator('footer canvas');
      const { x, y, width, height } = await flock.boundingBox();
      const coverage = (u, v) =>
        flock.evaluate(
          (canvas, [u, v]) => {
            const side = Math.floor(canvas.width * 0.07);
            const pixels = canvas
              .getContext('2d')
              .getImageData(canvas.width * u - side / 2, canvas.height * v - side / 2, side, side).data;
            let lit = 0;
            for (let i = 0; i < pixels.length; i += 4) {
              if (pixels[i] + pixels[i + 1] + pixels[i + 2] > 140) lit++;
            }
            return lit / (side * side);
          },
          [u, v],
        );
      const wing = y + height * 0.31;
      await page.mouse.move(x + width * 0.48, wing);
      for (const position of [0.51, 0.49, 0.5]) {
        await page.mouse.move(x + width * position, wing, { steps: 20 });
        assert((await coverage(0.5, 0.31)) > 0.34, 'A slow sweep must keep the wing intact');
      }
      await page.waitForTimeout(950);
      assert((await coverage(0.5, 0.31)) > 0.34, 'Resting the pointer on the wing must not leave a hole');
      const beak = () => coverage(0.79, 0.52);
      await flock.click();
      await page.waitForTimeout(350);
      assert((await beak()) > 0.26, 'Clicking scattered the flock');
      const support = page.locator('footer .support a');
      for (const link of await support.all()) {
        await link.hover();
        await page.waitForTimeout(550);
        assert((await beak()) > 0.26, 'Hovering a support link changed the flock');
      }
      await page.mouse.move(0, 0);
      await support.first().press('Tab');
      await page.waitForTimeout(550);
      assert((await beak()) > 0.26, 'Focusing a support link changed the flock');
    }
    await page.getByRole('button', { name: 'Pause motion' }).press('Enter');
    await page.getByRole('button', { name: 'Play motion' }).press('Enter');
  }
  assert.equal(await page.evaluate(() => document.body.scrollWidth), width);
  await page.click('.faq-link');
  await check('dialog[open]');
  const questions = await page.locator('dialog[open] h3').allTextContents();
  const answers = await page.locator('dialog[open] p').allTextContents();
  const graph = JSON.parse(await page.locator('script[type="application/ld+json"]').textContent())['@graph'];
  const faq = graph.find((entry) => entry['@type'] === 'FAQPage');
  assert.deepEqual(
    questions,
    faq.mainEntity.map((q) => q.name),
  );
  assert.deepEqual(
    answers,
    faq.mainEntity.map((q) => q.acceptedAnswer.text),
  );
  const llms = fs.readFileSync(path.join(root, 'llms.txt'), 'utf8');
  for (const text of answers) assert.ok(llms.includes(text));
  const app = graph.find((entry) => entry['@type'] === 'SoftwareApplication');
  for (const url of await page.locator('[data-get]').evaluateAll((links) => links.map((a) => a.href)))
    assert.equal(url, app.downloadUrl);
  assert.ok(llms.includes(app.downloadUrl));
  await page.keyboard.press('Escape');
  await page.evaluate(() => scrollTo({ top: 0, behavior: 'instant' }));
  await page.waitForFunction(() => scrollY === 0);

  if (width === 1440) {
    await page.locator('a.skip').focus();
    await page.keyboard.press('Enter');
    await page.waitForFunction(() => document.activeElement.id === 'examples');
    if (app.softwareVersion === '0.1.0') assert.equal(app.license, undefined);
    assert.ok(llms.includes('https://github.com/hridaya423/perry/blob/main/LICENSE'));
    assert.ok(llms.includes('https://github.com/hridaya423/perry/blob/v0.1.0/LICENSE'));
    for (const [start, id] of [
      ['?jump=compare', 'compare'],
      ['?jump=examples', 'examples'],
      ['#compare', 'examples'],
    ]) {
      await page.goto('http://perry.test/' + start);
      await check('.flight[data-ready]');
      if (start === '#compare') {
        await page.waitForFunction(
          () => Math.abs(document.getElementById('compare').getBoundingClientRect().top) < 2,
        );
        await checkRaceArtwork(page);
        assert(await page.locator('audio').evaluate((a) => a.paused && a.currentTime === 0 && !a.muted));
        await page.evaluate(() => scrollTo({ top: 0, behavior: 'instant' }));
      }
      await page.click('header a[href="#' + id + '"]');
      await page.waitForFunction((id) => document.getElementById(id).getBoundingClientRect().top < 20, id);
      const clip = page.locator('audio');
      if (id === 'compare') assert.equal(await clip.evaluate((a) => a.currentTime), 0);
      else
        await page.waitForFunction(() => {
          const a = document.querySelector('audio');
          return !a.muted && !a.paused && a.currentTime > 0.09;
        });
    }
  }
  const thumbnail = await page.locator('meta[property="og:image"]').getAttribute('content');
  const png = fs.readFileSync(path.join(root, new URL(thumbnail).pathname));
  assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [1200, 630]);
  const artwork = ['http://perry.test/routine.webp', 'http://perry.test/office.webp'];
  assert.deepEqual(bitmaps.filter((url) => !artwork.includes(url)), []);
  assert.deepEqual(errors, []);
  console.log(width, height, reduce ? 'reduced' : 'motion', 'passed');
  await page.close();
}
async function verifyGuides(browser, root) {
  const sitemap = fs.readFileSync(path.join(root, 'sitemap.xml'), 'utf8');
  const urls = [...sitemap.matchAll(/<loc>(.+?)<\/loc>/g)].map((m) => new URL(m[1]));
  const exists = (pathname) => pathname === '/' || fs.existsSync(path.join(root, pathname + '.html'));
  for (const url of urls) {
    const page = await browser.newPage({ javaScriptEnabled: false });
    const name = url.pathname === '/' ? 'index' : url.pathname.slice(1);
    await page.setContent(fs.readFileSync(path.join(root, name + '.html'), 'utf8'));
    assert.equal(await page.locator('h1').count(), 1, name);
    const canonical = new URL(await page.locator('link[rel=canonical]').getAttribute('href'));
    assert.equal(canonical.href, url.href);
    const links = await page
      .locator('a[href^="/"]')
      .evaluateAll((all) => all.map((a) => a.getAttribute('href')));
    for (const link of links) assert(exists(new URL(link, url).pathname), `${name} links to ${link}`);
    for (const block of await page.locator('script[type="application/ld+json"]').allTextContents())
      JSON.parse(block);
    await page.close();
    if (name === 'index') continue;
    for (const width of [320, 390, 768, 1440]) {
      const sized = await browser.newPage({ viewport: { width, height: 900 } });
      await sized.route('http://perry.test/**', (route) => {
        const file = new URL(route.request().url()).pathname;
        return route.fulfill({
          path: path.join(root, path.extname(file) ? file : file + '.html'),
        });
      });
      await sized.goto('http://perry.test/' + name);
      assert.equal(
        await sized.evaluate(() => document.documentElement.scrollWidth),
        width,
        `${name} ${width}`,
      );
      const questions = sized.locator('.questions button');
      for (let i = 0; i < (await questions.count()); i++) {
        await questions.nth(i).click();
        await sized.waitForFunction(() => document.querySelector('.pointing p').textContent, null, {
          timeout: 9000,
        });
      }
      if (process.env.SHOTS)
        await sized.screenshot({
          path: path.join(process.env.SHOTS, `${name}-${width}.png`),
          fullPage: true,
        });
      await sized.close();
    }
  }
  console.log(urls.length, 'pages passed');
}
(async () => {
  const browser = process.env.WK
    ? await webkit.launch()
    : await chromium.launch({
        channel: 'chrome',
        args: ['--use-angle=metal', '--enable-gpu', '--ignore-gpu-blocklist'],
      });
  try {
    await verifyGuides(browser, path.resolve(process.argv[2] || 'dist'));
    for (const [w, h, red] of [
      [1440, 900, false],
      [390, 844, false],
      [320, 568, false],
      [600, 680, false],
      [1200, 630, true],
      [320, 568, true],
      [768, 1024, true],
    ]) {
      await verify(browser, path.resolve(process.argv[2] || 'dist'), w, h, red);
    }
  } finally {
    await browser.close();
  }
})();
