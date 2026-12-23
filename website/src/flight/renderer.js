import { program, surface } from './gl';
import { buildFields } from './fields';
import { atmosphere, cameraAt } from './atmosphere';

import { arrow } from './arrow';
import { wingbeat, streakVertex, streakFragment } from './wingbeat';
import { slipstream, vertices, createStream } from './slipstream';
import { flightState, smooth } from './trajectory';
import { resolve } from './resolve';
import { createVapour } from './vapour';

export function createRenderer(canvas) {
  const gl = canvas.getContext('webgl2', {
    alpha: true,
    depth: false,
    stencil: false,
    antialias: false,
    powerPreference: 'default',
  });
  if (!gl) return null;
  const sky = program(gl, atmosphere);
  const finish = program(gl, resolve);
  const wakes = program(gl, wingbeat),
    filaments = program(gl, streakFragment, streakVertex),
    cursor = program(gl, arrow);
  const track = program(gl, slipstream, vertices);
  const stream = createStream(gl, track);
  const vapor = createVapour(gl);
  const noise = buildFields(gl);
  const world = surface(gl);
  function draw(frame) {
    const {
      width,
      height,
      resolution = 1,
      time = 0,
      progress = 0,
      quality = 1,
      night = 0,
      lookX = 0,
      lookY = 0,
      velocity = 0,
      launch = 1,
      still = false,
      plain = false,
      impulse = [0, 0, 0],
      stir = 0,
      press = 0,
    } = frame;
    if (canvas.width !== width || canvas.height !== height) {
      canvas.width = width;
      canvas.height = height;
    }
    const cam = cameraAt(progress, width / height, time, night, lookX, lookY);
    if (!frame.reuseSky) {
      world.bind(Math.round(width * resolution), Math.round(height * resolution));
      gl.useProgram(sky.id);
      const u = sky.uniforms;
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_3D, noise);
      gl.uniform1i(u.field, 0);
      gl.uniformMatrix3fv(u.camera, false, cam.matrix);
      gl.uniform3fv(u.eye, cam.eye);
      gl.uniform3fv(u.sun, cam.sun);
      gl.uniform2fv(u.lens, cam.lens);
      gl.uniform1f(u.focus, cam.focus);
      gl.uniform1f(u.flight, progress);
      gl.uniform1f(u.quality, quality);
      gl.uniform1f(u.night, night);
      gl.uniform1f(u.time, time);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    }
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    gl.viewport(0, 0, width, height);
    gl.useProgram(finish.id);
    gl.bindTexture(gl.TEXTURE_2D, world.color);
    const f = finish.uniforms;
    gl.uniform1i(f.clouds, 0);
    gl.uniform2f(f.pixel, 1 / (width * resolution), 1 / (height * resolution));
    gl.uniform1f(f.flight, progress);
    gl.uniform1f(f.night, night);
    gl.uniform1f(f.velocity, velocity);
    gl.uniform1f(f.aspect, width / height);
    const [x, y, z] = cam.sun;
    const m = cam.matrix;
    const dx = x * m[0] + y * m[1] + z * m[2],
      dy = x * m[3] + y * m[4] + z * m[5];
    gl.uniform2f(f.sunUV, 0.5 + Math.min(0.435, dx * 0.59), 0.5 + Math.max(0.531, dy * 0.58));
    gl.drawArrays(gl.TRIANGLES, 0, 3);

    frame.capture?.(canvas);
    if (plain || night || (progress > 0.939 && frame.complete)) return;
    const state = flightState({ ...frame, time, progress, launch, still });
    if (progress < 0.26) {
      const wake = vapor.step(time, impulse, state);
      gl.bindFramebuffer(gl.FRAMEBUFFER, null);
      gl.viewport(0, 0, width, height);
      gl.bindTexture(gl.TEXTURE_2D, wake);
    }
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    if (progress < 0.26) {
      for (const pass of [filaments, wakes]) {
        gl.useProgram(pass.id);
        const w = pass.uniforms;
        gl.uniform1i(w.current, 0);
        gl.uniform2f(w.size, width, height);
        gl.uniform2fv(w.anchor, state.origin);
        gl.uniform1f(w.units, state.scale);
        gl.uniform1f(w.time, time);
        gl.uniform1f(w.stir, stir);
        gl.uniform1f(w.flight, progress);
        gl.uniform1f(w.entry, state.entry);
        if (pass === filaments) gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, 2150);
        else {
          gl.uniform3fv(w.impulse, impulse);
          gl.drawArrays(gl.TRIANGLES, 0, 3);
        }
      }
    }
    gl.bindTexture(gl.TEXTURE_2D, world.color);
    if (progress > 0.04) stream.draw({ ...frame, progress, time }, state);
    gl.useProgram(cursor.id);
    const c = cursor.uniforms;
    gl.uniform1i(c.clouds, 0);
    gl.uniform2f(c.size, width, height);
    gl.uniform1f(c.time, time);
    gl.uniform1f(c.fold, state.fold);
    gl.uniform1f(c.land, state.land);
    gl.uniform1f(c.flight, progress);
    gl.uniform1f(c.bank, state.bank);
    const echo = smooth(0.269, 0.401, progress) * (1 - smooth(0.528, 0.622, progress));
    gl.enable(gl.SCISSOR_TEST);
    if (echo) {
      for (let i = 4; i > 0; i--) {
        const delay = i * 0.057;
        const old = flightState({ ...frame, progress: progress - delay, time: time - delay, launch: 1 });
        const scale = state.size * (0.77 - 0.078 * i);
        const radius = scale * 760;
        const portrait = 1 - smooth(0.45, 1, width / height);
        const x = old.tip[0] + width * (0.036 + 0.04 * portrait + delay * 0.147);
        const y = old.tip[1] - Math.min(height, width * 0.69) * delay * (0.18 - 0.24 * portrait);
        gl.scissor(x - radius, height - y - radius, 2 * radius + 1, 2 * radius + 1);
        gl.uniform2f(c.tip, x, y);
        gl.uniform1f(c.angle, old.angle);
        gl.uniform1f(c.units, scale);
        gl.uniform1f(c.echo, echo * (0.51 - 0.076 * i));
        gl.drawArrays(gl.TRIANGLES, 0, 3);
      }
    }
    const extent = Math.ceil(state.size * 770) + 3;
    gl.scissor(state.tip[0] - extent, height - state.tip[1] - extent, 2 * extent, 2 * extent);
    gl.uniform1f(c.echo, 0);
    gl.uniform2fv(c.tip, state.tip);
    gl.uniform1f(c.units, state.size * (1 - 0.12 * press));
    gl.uniform1f(c.angle, state.angle);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
    gl.disable(gl.SCISSOR_TEST);
    gl.disable(gl.BLEND);
  }
  return {
    draw,
    dispose() {
      vapor.dispose();
      world.dispose();
      stream.dispose();
      gl.deleteTexture(noise);
      for (const pass of [sky, finish, wakes, filaments, cursor, track]) gl.deleteProgram(pass.id);
    },
  };
}
