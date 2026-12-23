import { program } from './flight/gl';
import { burn as shader } from './burn-shader';
import { plate } from './wake';

const stride = 1.5;
const flown = 0.62;
const turn = 0.74;
export const travel = (count) => (count - 1) * stride + stride * 0.7 + 1;

const clamp = (x) => Math.max(0, Math.min(1, x));
const ease = (x) => x * x * (3 - 2 * x);

export function burn(section, canvas, rounds, fail) {
  const gl = canvas.getContext('webgl2', { alpha: false, antialias: false });
  if (!gl) return fail();
  let shade;
  try {
    shade = program(gl, shader);
  } catch (error) {
    console.warn('Showing the comparison as text', error);
    return fail();
  }
  const { uniforms: at } = shade;
  const opening = section.querySelector('.opening');
  const page = document.createElement('canvas');
  const pen = page.getContext('2d', { alpha: false });
  const family = getComputedStyle(canvas).fontFamily;
  const label = getComputedStyle(document.body).fontFamily;
  const texture = (filter) => {
    const id = gl.createTexture();
    gl.bindTexture(gl.TEXTURE_2D, id);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, filter);
    return id;
  };
  const grain = texture(gl.LINEAR);
  const scratch = document.createElement('canvas');
  scratch.width = scratch.height = 256;
  gl.texImage2D(
    gl.TEXTURE_2D,
    0,
    gl.RG8,
    256,
    256,
    0,
    gl.RG,
    gl.UNSIGNED_BYTE,
    plate(scratch.getContext('2d', { willReadFrequently: true })),
  );
  const sheets = rounds.map(() =>
    [0, 1].map(() => {
      const id = texture(gl.LINEAR_MIPMAP_LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      return id;
    }),
  );
  let ready = false,
    disposed = false,
    visible = false,
    frame = 0,
    last = 0,
    clock = 0,
    place = 0,
    centres = [],
    halt = 0,
    width = 0,
    height = 0;

  function wrap(text, room) {
    const lines = [''];
    for (const word of text.split(' ')) {
      const longer = (lines.at(-1) + ' ' + word).trim();
      if (pen.measureText(longer).width > room && lines.at(-1)) lines.push(word);
      else lines[lines.length - 1] = longer;
    }
    return lines;
  }
  function print() {
    const w = canvas.clientWidth,
      h = canvas.clientHeight;
    const scale = Math.min(2, devicePixelRatio, 2560 / w);
    width = canvas.width = page.width = Math.round(w * scale);
    height = canvas.height = page.height = Math.round(h * scale);
    const tall = h > w;
    const edge = parseFloat(getComputedStyle(opening).paddingLeft);
    const room = w - 2 * edge;
    const small = Math.max(17, Math.min(30, w * 0.0185));
    const above =
      opening.querySelector('h1').getBoundingClientRect().bottom - canvas.getBoundingClientRect().top;
    const below =
      opening.querySelector('.close').getBoundingClientRect().top - canvas.getBoundingClientRect().top;
    rounds.forEach((round, i) => {
      const gap = i ? h * (tall ? 0.62 : 0.72) : below - above;
      const centre = (centres[i] = i ? (tall ? 0.47 : 0.52) : (above + below) / 2 / h);
      const sides = [round.them, round.us];
      const words = sides.map((text) => (tall ? text.split(' ') : [text]));
      const deep = Math.max(...words.map((lines) => lines.length));
      pen.setTransform(1, 0, 0, 1, 0, 0);
      pen.letterSpacing = '-7px';
      pen.font = `650 100px ${family}`;
      const widest = Math.max(...words.flat().map((line) => pen.measureText(line).width));
      const size = Math.min((room / widest) * 100, (gap - small * 5) / (deep * 0.9 + 0.12));
      const step = size * 0.9;
      if (!i) {
        const theirs = Math.max(...words[0].map((line) => pen.measureText(line).width));
        halt = (edge + 0.66 * theirs * (size / 100)) / h;
      }
      pen.letterSpacing = '0px';
      pen.font = `650 ${size}px ${family}`;
      const rise = Math.max(...words.map((lines) => pen.measureText(lines[0]).actualBoundingBoxAscent));
      const drop = Math.max(...words.map((lines) => pen.measureText(lines.at(-1)).actualBoundingBoxDescent));
      sides.forEach((_, side) => {
        pen.setTransform(scale, 0, 0, scale, 0, 0);
        pen.fillStyle = '#000';
        pen.fillRect(0, 0, w, h);
        pen.fillStyle = '#fff';
        pen.textBaseline = 'alphabetic';
        pen.letterSpacing = -0.07 * size + 'px';
        pen.font = `650 ${size}px ${family}`;
        const lines = words[side];
        const top = h * centre - (deep * step) / 2;
        const base = top + step * 0.88;
        lines.forEach((line, n) => pen.fillText(line, edge - size * 0.045, base + n * step));
        pen.letterSpacing = -0.03 * small + 'px';
        pen.font = `500 ${small}px ${label}`;
        pen.fillText(side ? round.we : round.who, edge, base - rise - small * 0.95);
        pen.fillStyle = side ? '#8a8a8a' : '#fff';
        pen.font = `400 ${small}px ${label}`;
        const end = base + (deep - 1) * step + drop + small * 1.75;
        wrap(side ? round.ours : round.their, Math.min(room, small * 32)).forEach((line, n) =>
          pen.fillText(line, edge, end + n * small * 1.35),
        );
        gl.bindTexture(gl.TEXTURE_2D, sheets[i][side]);
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.R8, gl.RED, gl.UNSIGNED_BYTE, page);
        gl.generateMipmap(gl.TEXTURE_2D);
      });
    });
    ready = true;
    schedule();
  }
  const wanted = () => {
    const box = section.getBoundingClientRect();
    return Math.max(0, -box.top / (canvas.clientHeight * stride));
  };
  function pass(index, flight, slide) {
    const aspect = width / height;
    gl.viewport(0, Math.round(slide * height), width, height);
    [sheets[index][0], sheets[index][1], grain].forEach((id, unit) => {
      gl.activeTexture(gl.TEXTURE0 + unit);
      gl.bindTexture(gl.TEXTURE_2D, id);
    });
    const size = aspect < 1 ? 0.12 : 0.21;
    gl.uniform4f(at.view, width, height, size, centres[index]);
    gl.uniform1f(at.beak, -0.1 + flight * (aspect + 1.5));
    gl.uniform1f(at.time, clock + index * 7);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }
  function draw(now) {
    frame = 0;
    if (!visible || !ready || disposed) return;
    const dt = Math.min(0.05, (now - (last || now)) / 1000);
    last = now;
    clock += dt;
    const goal = wanted();
    place += (goal - place) * (1 - Math.exp(-13 * dt));
    if (Math.abs(goal - place) > 1.2) place = goal;
    const index = Math.min(rounds.length - 1, Math.floor(place));
    const f = place - index;
    const aspect = width / height;
    const rest = ((halt + 0.1) / (aspect + 1.5)) * (1 - Math.exp(-2.4 * Math.max(0, clock - 0.25)));
    const flight = index ? clamp(f / flown) : rest + (1 - rest) * clamp(f / flown);
    const slide = index < rounds.length - 1 ? ease(clamp((f - turn) / (1 - turn))) : 0;
    opening.style.opacity = 1 - clamp(place / 0.16);
    opening.inert = place > 0.12;
    gl.useProgram(shade.id);
    gl.uniform1i(at.before, 0);
    gl.uniform1i(at.after, 1);
    gl.uniform1i(at.grain, 2);
    pass(index, flight, slide);
    if (slide) pass(index + 1, 0, slide - 1);
    schedule();
  }
  function schedule() {
    if (!frame && visible && ready && !disposed) frame = requestAnimationFrame(draw);
  }
  const watch = new IntersectionObserver((entries) => {
    visible = entries.at(-1).isIntersecting;
    last = 0;
    if (visible) place = wanted();
    schedule();
  });
  const sized = new ResizeObserver(() => {
    if (
      ready &&
      (canvas.width !== width ||
        Math.abs(page.width / canvas.clientWidth - height / canvas.clientHeight) > 0.001)
    )
      print();
  });
  document.fonts
    .load(`650 100px ${family}`)
    .catch(() => {})
    .then(() => {
      if (disposed) return;
      print();
      watch.observe(section);
      sized.observe(canvas);
    });
  function lost(event) {
    event.preventDefault();
    disposed = true;
    opening.style.opacity = '';
    opening.inert = false;
    fail();
  }
  canvas.addEventListener('webglcontextlost', lost);
  return () => {
    disposed = true;
    cancelAnimationFrame(frame);
    watch.disconnect();
    sized.disconnect();
    canvas.removeEventListener('webglcontextlost', lost);
    opening.style.opacity = '';
    opening.inert = false;
    for (const id of [grain, ...sheets.flat()]) gl.deleteTexture(id);
    gl.deleteProgram(shade.id);
  };
}
