import { bird } from './identity';

let shape;
export const LIFE = 620;

export function drawTrail(pen, trail, now, width = 13) {
  pen.lineCap = 'butt';
  for (let i = 1; i < trail.length; i++) {
    const u = Math.max(0, 1 - (now - trail[i][2]) / LIFE);
    pen.strokeStyle = u > 0.72 ? '#ffd9a5' : u > 0.38 ? '#ff812c' : '#4d7dff';
    pen.globalAlpha = u * u;
    pen.lineWidth = width * u;
    pen.beginPath();
    pen.moveTo(trail[i - 1][0], trail[i - 1][1]);
    pen.lineTo(trail[i][0], trail[i][1]);
    pen.stroke();
  }
  pen.globalAlpha = 1;
}

export function drawBird(pen, x, y, angle, size = 0.42) {
  shape ??= new Path2D(bird);
  pen.save();
  pen.translate(x, y);
  pen.rotate(angle);
  pen.scale(size, size);
  pen.translate(-140, -52);
  pen.shadowColor = '#ff5a00';
  pen.shadowBlur = 26;
  pen.fillStyle = '#fff5df';
  pen.fill(shape, 'evenodd');
  pen.restore();
}
