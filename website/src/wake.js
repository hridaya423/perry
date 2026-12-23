import { marks, providers } from './providers';
import { bird } from './identity';
import { reduced, onMotion } from './motion';
import { link, locations, screen } from './flight/gl';
import { wake } from './wake-shader';

const size = 512;
const border = 32;
const span = size - 2 * border;

// Keep the antialiased SVG edge as the zero crossing. Two chamfer sweeps
// give the shader both a ray step and a distance for the bevel.
function distanceField(ctx, size) {
  const alpha = ctx.getImageData(0, 0, size, size).data;
  const count = size * size;
  const d = new Float32Array(count).fill(43);
  for (let i = size + 1; i < count - size - 1; i++) {
    const a = alpha[4 * i + 3];
    if (a > 0 && a < 255) d[i] = Math.abs(a / 255 - 0.5);
    else if (
      alpha[4 * i - 1] === 255 - a ||
      alpha[4 * i + 7] === 255 - a ||
      alpha[4 * (i - size) + 3] === 255 - a ||
      alpha[4 * (i + size) + 3] === 255 - a
    )
      d[i] = 0.5;
    d[i] = Math.min(
      d[i],
      1 + Math.min(d[i - 1], d[i - size]),
      Math.SQRT2 + Math.min(d[i - size - 1], d[i - size + 1]),
    );
  }
  const field = new Uint8ClampedArray(count).fill(255);
  for (let i = count - size - 2; i > size; i--) {
    d[i] = Math.min(
      d[i],
      1 + Math.min(d[i + 1], d[i + size]),
      Math.SQRT2 + Math.min(d[i + size - 1], d[i + size + 1]),
    );
    field[i] = 128 + (alpha[4 * i + 3] < 128 ? 3 : -3) * d[i];
  }
  return field;
}

export function plate(ctx) {
  ctx.setTransform(1.125, 0, 0, 1.125, 38.75, 74);
  ctx.fill(new Path2D(bird), 'evenodd');
  const mask = distanceField(ctx, 256);
  const data = new Uint8Array(256 * 256 * 2);
  let seed = 3701;
  for (let i = 0; i < data.length; i += 2) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    data[i] = seed >>> 24;
    data[i + 1] = mask[i / 2];
  }
  return data;
}

export function drawStill(canvas) {
  const ctx = canvas.getContext('2d');
  ctx.save();
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  ctx.globalCompositeOperation = 'lighter';
  ctx.lineCap = 'round';
  const beak = 342;
  const rays = [
    [-43, '#ff750b'],
    [34, '#2354ff'],
    [83, '#ff4800'],
    [-6, '#ffbd59'],
  ];
  for (let i = 0; i < 520; i++) {
    const [offset, ink] = rays[i % rays.length];
    const spread = Math.sin(i * 23) * 21 + Math.cos(i * 1.84) * 38;
    const y = offset + spread;
    ctx.strokeStyle = ink;
    ctx.lineWidth = 1 + (i % 5) * 0.47;
    ctx.globalAlpha = 0.052 + 0.015 * Math.cos(i);
    ctx.beginPath();
    ctx.moveTo(1140, 214 + 1.2 * y);
    ctx.bezierCurveTo(788, 193 + y * 1.8, 700, 313 + 0.61 * y, beak - 6, 310 + spread * 0.043);
    ctx.stroke();
  }
  ctx.globalCompositeOperation = 'source-over';
  ctx.globalAlpha = 1;
  ctx.translate(beak, 310);
  ctx.rotate(-0.092);
  ctx.scale(1.52, 1.52);
  ctx.translate(-158, -55);
  ctx.shadowBlur = 32;
  ctx.shadowColor = '#ff6503';
  ctx.fillStyle = '#fff5df';
  ctx.fill(new Path2D(bird), 'evenodd');
  ctx.restore();
}

export function flight(gl, stage, canvas, still, active, backup) {
  const compact = matchMedia('(max-width:640px)');
  const parallel = gl.getExtension('KHR_parallel_shader_compile');
  const program = link(gl, wake, screen);
  const scratch = document.createElement('canvas');
  scratch.width = scratch.height = size;
  const ctx = scratch.getContext('2d', { willReadFrequently: true });
  const fields = new Map();
  function texture(data, noise = false) {
    const id = gl.createTexture();
    const w = noise ? 256 : size;
    gl.bindTexture(gl.TEXTURE_2D, id);
    gl.texImage2D(
      gl.TEXTURE_2D,
      0,
      noise ? gl.RG8 : gl.R8,
      w,
      w,
      0,
      noise ? gl.RG : gl.RED,
      gl.UNSIGNED_BYTE,
      data,
    );
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
    if (!noise) {
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    }
    return id;
  }
  function mark(index) {
    if (!fields.has(index)) {
      ctx.resetTransform();
      ctx.clearRect(0, 0, size, size);
      ctx.setTransform(span / 24, 0, 0, span / 24, border, border);
      for (const path of marks[providers[index][0]]) ctx.fill(new Path2D(path), 'evenodd');
      fields.set(index, texture(distanceField(ctx, size)));
    }
    return fields.get(index);
  }
  const noise = texture(plate(ctx), true);
  let from = mark(active),
    to = from,
    pending = to;
  let loc,
    visible = false,
    frame = 0,
    last = 0,
    elapsed = 0,
    sent = 0,
    phase = 1;
  let yaw = 0,
    pitch = 0,
    dx = 0,
    dy = 0,
    drag = 0,
    velocity = 0,
    held = false;
  let idle;
  function prepare(deadline) {
    idle = undefined;
    if (!visible || document.hidden || fields.size === providers.length) return;
    if (deadline.timeRemaining() >= 7) mark(providers.findIndex((_, i) => !fields.has(i)));
    idle = window.requestIdleCallback(prepare);
  }
  function start() {
    if (!frame && visible && !canvas.hidden && !document.hidden) frame = requestAnimationFrame(draw);
  }
  function select(index) {
    pending = mark(index);
    start();
  }
  function draw(now) {
    frame = 0;
    if (!visible || canvas.hidden || document.hidden) return;
    if (!loc) {
      if (parallel && !gl.getProgramParameter(program, parallel.COMPLETION_STATUS_KHR)) return start();
      try {
        loc = locations(gl, program);
      } catch (error) {
        backup();
        console.warn('Using the static provider mark', error);
        return;
      }
      gl.useProgram(program);
      gl.uniform1i(loc.before, 0);
      gl.uniform1i(loc.after, 1);
      gl.uniform1i(loc.grain, 2);
      gl.activeTexture(gl.TEXTURE2);
      gl.bindTexture(gl.TEXTURE_2D, noise);
    }
    const dt = Math.min((now - last) * 0.001, 0.05);
    last = now;
    const calm = reduced();
    if (!calm) elapsed += dt;
    if (pending !== to && (calm || phase < 0.12 || phase >= 0.66)) {
      if (phase >= 0.66) from = to;
      to = pending;
      sent = elapsed;
      phase = 0;
    }
    phase = calm ? 1 : Math.min(1, phase + dt / (pending === to ? 0.56 : 0.14));
    yaw += (dx - yaw) * (1 - Math.exp(-8 * dt));
    pitch += (dy - pitch) * (1 - Math.exp(-8 * dt));
    if (!held && drag) {
      const v = velocity + 22 * drag;
      const damp = Math.exp(-22 * dt);
      drag = (drag + v * dt) * damp;
      velocity = (velocity - 22 * v * dt) * damp;
      if (Math.abs(drag) < 0.0002 && Math.abs(velocity) < 0.01) drag = 0;
    }
    const w = canvas.width,
      h = canvas.height;
    gl.uniform4f(loc.view, w, h, w * (compact.matches ? 0.525 : 0.355), compact.matches ? 0.67 : 0.743);
    gl.uniform2f(loc.turn, calm ? 0 : yaw + drag, calm ? 0 : pitch);
    gl.uniform1f(loc.time, calm ? 0 : elapsed);
    gl.uniform1f(loc.phase, phase);
    gl.uniform1f(loc.signal, calm ? -1 : (elapsed - sent) % 2.7);
    gl.activeTexture(gl.TEXTURE0);
    gl.bindTexture(gl.TEXTURE_2D, from);
    gl.activeTexture(gl.TEXTURE1);
    gl.bindTexture(gl.TEXTURE_2D, to);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    still.hidden = true;
    if (!calm) start();
  }
  const resizeObserver = new ResizeObserver(() => {
    const ratio = Math.min(2, devicePixelRatio, 1920 / canvas.clientWidth);
    canvas.width = Math.round(canvas.clientWidth * ratio);
    canvas.height = Math.round(canvas.clientHeight * ratio);
    gl.viewport(0, 0, canvas.width, canvas.height);
    start();
  });
  resizeObserver.observe(canvas);
  stage.onpointermove = (e) => {
    if (e.pointerType !== 'mouse' || held) return;
    const rect = stage.getBoundingClientRect();
    dx = ((e.clientX - rect.left) / rect.width - 0.5) * 0.67;
    dy = ((e.clientY - rect.top) / rect.height - 0.5) * 0.44;
  };
  stage.onpointerleave = () => {
    dx = dy = 0;
  };
  const observer = new IntersectionObserver((entries) => {
    visible = entries.at(-1).isIntersecting;
    if (visible && idle === undefined) idle = window.requestIdleCallback?.(prepare);
    start();
  });
  observer.observe(canvas);
  document.addEventListener('visibilitychange', start);
  const off = onMotion(start);
  return {
    select,
    rotate(offset, speed) {
      held = speed === undefined;
      drag = offset;
      velocity = speed ?? 0;
    },
    dispose() {
      off();
      stage.onpointermove = stage.onpointerleave = null;
      document.removeEventListener('visibilitychange', start);
      observer.disconnect();
      resizeObserver.disconnect();
      cancelAnimationFrame(frame);
      if (idle !== undefined) window.cancelIdleCallback(idle);
      gl.deleteTexture(noise);
      for (const id of fields.values()) gl.deleteTexture(id);
      gl.deleteProgram(program);
    },
  };
}
