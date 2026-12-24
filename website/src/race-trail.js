export function drawTrail(canvas, ink) {
  const ctx = canvas.getContext('2d');
  let seed = 629;
  const random = () => (seed = Math.imul(seed, 16807) >>> 0) / 4294967296;
  const ramp = ctx.createLinearGradient(0, 0, 1000, 0);
  ramp.addColorStop(0, ink + '00');
  ramp.addColorStop(0.56, ink + '65');
  ramp.addColorStop(0.9, ink);
  ramp.addColorStop(0.965, ink + 'e0');
  ramp.addColorStop(0.989, ink + '00');
  ctx.clearRect(0, 0, 1000, 128);
  ctx.globalCompositeOperation = 'lighter';
  ctx.strokeStyle = ramp;
  for (let i = 0; i < 1100; i++) {
    const y = (random() + random() - 1) * 58;
    const x = random() ** 1.5 * 845;
    ctx.beginPath();
    ctx.moveTo(x, 64 + y);
    ctx.bezierCurveTo(x + 124, 64 + y, 870, 64 + y * 0.88 + random() * 9 - 4.5, 988, 64 + y * 0.03);
    ctx.lineWidth = random() * 1.15;
    ctx.globalAlpha = 0.014 + random() * 0.043;
    ctx.stroke();
  }
  ctx.fillStyle = ramp;
  for (let i = 0; i < 14000; i++) {
    const x = random() * 987;
    const spread = (62 - 0.032 * x) * (1 - Math.exp((x - 987) / 87));
    ctx.globalAlpha = random() * 0.36;
    ctx.fillRect(x, 63.5 + (random() + random() - 1) * spread, random() * 2 + 1, 1);
  }
}
