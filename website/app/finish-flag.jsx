'use client';

import { useEffect, useRef } from 'react';

function weave() {
  const cloth = document.createElement('canvas');
  cloth.width = 1200;
  cloth.height = 300;
  const ctx = cloth.getContext('2d');
  const light = ctx.createLinearGradient(0, 0, 1200, 0);
  light.addColorStop(0, '#ff410000');
  light.addColorStop(0.55, '#ff6000');
  light.addColorStop(1, '#ffbc61');
  ctx.fillStyle = light;
  let seed = 802;
  const rand = () => (seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0) / 4294967296;
  for (let y = 0; y < 300; y++) {
    for (let x = Math.floor(y / 50) % 2 ? 50 : 0; x < 1200; x += 100) {
      const drag = 110 * (1 - x / 1200) ** 3;
      ctx.globalAlpha = 0.72 + rand() * 0.28;
      ctx.fillRect(x - rand() * drag, y, 50 + rand() * drag, 1);
    }
    ctx.globalAlpha = rand() * 0.17;
    ctx.fillRect(0, y, 1200, 1);
  }
  ctx.fillStyle = '#ffdaa3';
  for (let i = 0; i < 23000; i++) {
    const x = rand() * 1200;
    ctx.globalAlpha = (rand() * 0.26 * x) / 1200;
    ctx.fillRect(x, rand() * 300, rand() * 4, 1);
  }
  return cloth;
}

export default function FinishFlag({ still, progress }) {
  const canvas = useRef(null);
  useEffect(() => {
    const el = canvas.current;
    let ctx,
      cloth,
      frame,
      wind = progress.current,
      last = -100;
    function draw(now) {
      if (!still) frame = requestAnimationFrame(draw);
      const elapsed = now - last;
      if (elapsed < 1000 / 32) return;
      wind += (progress.current - wind) * (1 - Math.exp(-elapsed / 110));
      last = now;
      const t = still ? 0 : now * 0.0016 + 1.8 * wind;
      ctx.clearRect(0, 0, 1200, 540);
      for (let x = 0; x < 1200; x += 2) {
        const u = x / 1200;
        const phase = u * 11 + t;
        const fold = Math.sin(phase) + 0.34 * Math.sin(phase * 1.9 - t * 0.67);
        const depth = Math.cos(phase) + 0.48 * Math.cos(phase * 1.9 - t * 0.67);
        const y = 342 - u * 122 + fold * (68 - u * 25);
        const h = 134 + u * 157 + depth * 25;
        const sx = x + (28 * fold + 14 * Math.sin(t + u * 19)) * (1 - u);
        ctx.globalAlpha = Math.min(1, 0.74 + 0.27 * depth);
        ctx.drawImage(cloth, sx, 0, 2, 300, x, y - h / 2, 2, h);
      }
    }
    const observer = new IntersectionObserver((entries) => {
      cancelAnimationFrame(frame);
      if (!entries.at(-1).isIntersecting) return;
      ctx ??= el.getContext('2d');
      cloth ??= weave();
      draw(performance.now());
    });
    observer.observe(el);
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [still, progress]);
  return <canvas className="finish-flag" width="1200" height="540" ref={canvas} aria-hidden="true" />;
}
