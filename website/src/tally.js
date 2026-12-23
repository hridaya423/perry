import { program } from './flight/gl';
import { bird } from './identity';
import { reduced, onMotion } from './motion';

const vertex = `#version 300 es
in vec3 perch;
uniform vec4 view;
uniform vec3 mouse;
uniform vec4 place;
uniform float time, arrival, size;
out vec3 ink;
out vec2 heading;
void main(){
  vec2 p=perch.xy;
  float seed=perch.z,lost=step(1.5,seed);
  seed=fract(seed);
  float t=clamp((arrival*1.32-p.x*.72-seed*.3)/.3,0.,1.);
  float open=1.-pow(1.-t,3.);
  float away=1.-open;
  vec2 from=vec2(-.7-seed*.5,(seed-.5)*1.5+.16*sin(p.x*9.+seed*6.));
  p+=away*from+vec2(0.,.10*sin(open*3.14159+seed*5.)*away);
  float beat=sin(time*(1.+seed)+seed*40.);
  p+=vec2(beat,cos(time*1.3+seed*31.))*.0007;
  vec2 gap=(p-mouse.xy)*vec2(1.,view.y/view.x);
  float push=mouse.z*exp(-dot(gap,gap)*190.);
  p+=vec2(-gap.y,gap.x)*push*.55*vec2(1.,view.x/view.y);
  float bank=-.12+.2*beat*.4+away*(seed-.5)*2.+push*1.4;
  if(lost>.5){
    p=vec2(.955+.004*beat,.88+.012*sin(time*1.1));
    bank=.62;
  }
  heading=vec2(cos(bank),sin(bank));
  float glint=exp(-pow((perch.x+perch.y*.12-fract(time*.13)*1.7+.3)/.055,2.));
  float u=clamp(perch.x+.2*(seed-.5),0.,1.);
  vec3 cold=mix(vec3(.13,.33,1.),vec3(.46,.7,1.),seed);
  vec3 warm=mix(vec3(1.,.34,.05),vec3(1.,.7,.34),seed);
  ink=mix(cold,warm,smoothstep(.16,.5,u));
  ink=mix(ink,vec3(1.,.93,.8),smoothstep(.62,1.,u)*.75+glint*.8+step(.93,seed)*.5);
  if(lost>.5)ink=vec3(.52,.62,.9);
  p=place.xy+p*place.zw;
  gl_Position=vec4(p.x*2.-1.,1.-p.y*2.,0.,1.);
  gl_PointSize=size*mix(1.+.5*seed*seed+away*2.+push,5.6,lost);
}`;
const fragment = `#version 300 es
precision highp float;
in vec3 ink;
in vec2 heading;
uniform sampler2D swift;
out vec4 color;
void main(){
  vec2 p=gl_PointCoord-.5;
  p=vec2(p.x*heading.x+p.y*heading.y,p.y*heading.x-p.x*heading.y);
  color=vec4(ink,1.)*texture(swift,p+.5).a;
}`;

// One bird per target, evenly spread over the digits.
function perches(count, text, family, ratio) {
  const w = 1600,
    h = Math.round(w * ratio);
  const page = document.createElement('canvas');
  page.width = w;
  page.height = h;
  const pen = page.getContext('2d', { willReadFrequently: true });
  pen.letterSpacing = '-7px';
  pen.font = `700 100px ${family}`;
  const size = Math.min((w / pen.measureText(text).width) * 97, h * 1.12);
  pen.letterSpacing = -0.07 * size + 'px';
  pen.font = `700 ${size}px ${family}`;
  pen.fillText(text, -0.04 * size, h * 0.5 + size * 0.34);
  const { data } = pen.getImageData(0, 0, w, h);
  function spread(gap) {
    const spots = [];
    for (let y = gap / 2, row = 0; y < h; y += gap * 0.866, row++)
      for (let x = (row % 2 ? 0.75 : 0.25) * gap; x < w; x += gap)
        if (data[4 * (Math.floor(y) * w + Math.floor(x)) + 3] > 127) spots.push([x / w, y / h]);
    return spots;
  }
  let low = 1,
    high = 30;
  for (let i = 0; i < 14; i++) {
    const gap = (low + high) / 2;
    if (spread(gap).length >= count) low = gap;
    else high = gap;
  }
  const spots = spread(low);
  const out = new Float32Array((count + 1) * 3);
  for (let i = 0; i < count; i++) {
    const [x, y] = spots[Math.floor((i * spots.length) / count)];
    const seed = (Math.sin(i * 127.1) * 43758.5453) % 1;
    out.set([x, y, Math.abs(seed) * 0.999], i * 3);
  }
  out.set([0.95, 0.88, 2.5], count * 3);
  return { out, gap: low / w };
}

export function tally(canvas, count, text) {
  const gl = canvas.getContext('webgl2', {
    antialias: false,
    premultipliedAlpha: true,
  });
  if (!gl) return;
  let shade;
  try {
    shade = program(gl, fragment, vertex);
  } catch (error) {
    console.warn('Showing the count as text', error);
    return;
  }
  const { uniforms: at } = shade;
  const sprite = document.createElement('canvas');
  sprite.width = sprite.height = 64;
  const pen = sprite.getContext('2d');
  pen.setTransform(0.36, 0, 0, 0.36, 32 - 79 * 0.36, 32 - 48 * 0.36);
  pen.fillStyle = '#fff';
  pen.fill(new Path2D(bird), 'evenodd');
  const swift = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, swift);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, sprite);
  gl.generateMipmap(gl.TEXTURE_2D);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
  const buffer = gl.createBuffer();
  const mouse = { x: 0, y: 0, power: 0 };
  let spacing = 0,
    frame = 0,
    last = 0,
    clock = 0,
    arrival = 0,
    visible = false,
    gone = false;
  const digits = canvas.parentElement;
  let place = [0, 0, 1, 1];
  function measure() {
    const scale = Math.min(2, devicePixelRatio, 2600 / canvas.clientWidth);
    canvas.width = Math.round(canvas.clientWidth * scale);
    canvas.height = Math.round(canvas.clientHeight * scale);
    const outer = canvas.getBoundingClientRect(),
      box = digits.getBoundingClientRect();
    place = [
      (box.left - outer.left) / outer.width,
      (box.top - outer.top) / outer.height,
      box.width / outer.width,
      box.height / outer.height,
    ];
    schedule();
  }
  function wanted() {
    if (reduced()) return 1;
    const box = digits.getBoundingClientRect();
    return Math.max(0, Math.min(1, (innerHeight * 0.96 - box.top) / (innerHeight * 0.5 + box.height * 0.5)));
  }
  function draw(now) {
    frame = 0;
    if (!visible || gone) return;
    const dt = Math.min(0.05, (now - (last || now)) / 1000);
    last = now;
    const calm = reduced();
    if (!calm) clock += dt;
    arrival = calm ? 1 : arrival + (wanted() - arrival) * (1 - Math.exp(-6 * dt));
    mouse.power *= Math.exp(-dt * 2.6);
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    gl.useProgram(shade.id);
    gl.uniform4f(at.view, canvas.width * place[2], canvas.height * place[3], 0, 0);
    gl.uniform4fv(at.place, place);
    gl.uniform3f(at.mouse, mouse.x, mouse.y, calm ? 0 : mouse.power);
    gl.uniform1f(at.time, clock);
    gl.uniform1f(at.arrival, arrival);
    gl.uniform1f(at.size, spacing * canvas.width * place[2] * 1.75);
    gl.drawArrays(gl.POINTS, 0, count + 1);
    if (!calm) schedule();
  }
  function schedule() {
    if (!frame && visible && !gone) frame = requestAnimationFrame(draw);
  }
  function steer(event) {
    if (event.pointerType === 'touch') return;
    const box = digits.getBoundingClientRect();
    mouse.x = (event.clientX - box.left) / box.width;
    mouse.y = (event.clientY - box.top) / box.height;
    mouse.power = Math.min(1, mouse.power + 0.16);
  }
  const watch = new IntersectionObserver((entries) => {
    visible = entries.at(-1).isIntersecting;
    last = 0;
    schedule();
  });
  const sized = new ResizeObserver(measure);
  const off = onMotion(schedule);
  const family = getComputedStyle(canvas).fontFamily;
  document.fonts
    .load(`700 100px ${family}`)
    .catch(() => {})
    .then(() => {
      if (gone) return;
      const { out, gap } = perches(count, text, family, digits.offsetHeight / digits.offsetWidth);
      spacing = gap;
      gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
      gl.bufferData(gl.ARRAY_BUFFER, out, gl.STATIC_DRAW);
      const slot = gl.getAttribLocation(shade.id, 'perch');
      gl.enableVertexAttribArray(slot);
      gl.vertexAttribPointer(slot, 3, gl.FLOAT, false, 0, 0);
      digits.dataset.live = '';
      watch.observe(canvas);
      sized.observe(canvas);
    });
  function lost() {
    gone = true;
    delete digits.dataset.live;
  }
  canvas.addEventListener('pointermove', steer);
  canvas.addEventListener('webglcontextlost', lost);
  return () => {
    gone = true;
    cancelAnimationFrame(frame);
    watch.disconnect();
    sized.disconnect();
    off();
    canvas.removeEventListener('pointermove', steer);
    canvas.removeEventListener('webglcontextlost', lost);
    gl.deleteTexture(swift);
    gl.deleteBuffer(buffer);
    gl.deleteProgram(shade.id);
  };
}
