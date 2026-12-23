import { approach, smooth, mix } from './trajectory';

export const vertices = `#version 300 es
precision highp float;
layout(location=0) in vec4 section;
uniform vec2 size;
out vec2 local;
out vec2 uv;
void main(){
  local=section.zw;
  uv=vec2(section.x/size.x,1.-section.y/size.y);
  gl_Position=vec4(uv*2.-1.,0.,1.);
}`;

export const slipstream = `#version 300 es
precision highp float;
in vec2 local;
in vec2 uv;
uniform sampler2D clouds;
uniform vec2 size;
uniform vec4 windowBox, menuBox;
uniform float time, flight, intensity;
uniform bool approach;
out vec4 pixels;
float sq(float x){return x*x;}
float box(vec2 p, vec4 rect){
  vec2 d=max(rect.xy-p,p-rect.zw);
  return 1.-smoothstep(-1.,1.,max(d.x,d.y));
}
void main(){
  float age=local.x, v=local.y;
  float phase=time*9.-age*25.;
  float turb=sin(phase*.71)*.082+sin(phase*2.21+v*6.7)*.012;
  float footprint=max(.003,abs(dFdx(v))+abs(dFdy(v)));
  float z=v+turb*age;
  float line=exp(-sq(z*12.));
  float mist=exp(-sq(z*2.33));
  float flicker=sin(2.2*phase+z*11.)*.22+.78;
  float filaments=0.;
  for(int i=1;i<=23;i++){
    float id=float(i);
    float k=fract(sin(id*743.42)*61.33)*1.8-.9;
    float flow=phase*(.39+.11*k)+id*3.42;
    float strand=z-k*.84- (.115+.32*age)*sin(flow+age*id*.32);
    float r=43.+18.*k;
    float aa=inversesqrt(1.+sq(footprint*r*.62));
    filaments+= aa*exp(-sq(strand*r*aa))*(.58+.46*sin(id*4.1+flow*.83));
  }
  float f=(line*.53+filaments*.86+mist*.48)*flicker;
  float halo=exp(-sq(z*1.48))*(.118+.146*sin(phase*.75+z*.37));
  f+=halo;
  float energy=.78+.22*sin(phase*.54+v*2.7);
  float occlusion=mix(texture(clouds,uv).a,1.,smoothstep(.59,.664,flight));
  if(approach){
    vec2 p=vec2(uv.x,1.-uv.y)*size;
    float back=box(p,menuBox)+box(p,windowBox)*smoothstep(.33,.63,age);
    occlusion=1.-min(1.,back);
    float pulse=exp(-sq(sin((time*.45+age)*3.14159)*4.));
    f=(line+mist*(.25+.19*pulse)+.42*exp(-sq(z*7.)))*(1.-smoothstep(.79,1.,age));
  }
  if(!approach)f*=1.-smoothstep(.54,.996,age);
  float glow=clamp(f*intensity*occlusion,0.,1.);
  vec3 color=mix(vec3(1.,.704,.413),vec3(1.,.997,.914),min(1.,line+.87*filaments+.18*energy));
  pixels=vec4(color*glow,glow);
}`;

const STEPS = 88;
const STRIDE = 8;

export function createStream(gl, pass) {
  const mesh = new Float32Array((STEPS + 1) * STRIDE);
  const buffer = gl.createBuffer();
  const vao = gl.createVertexArray();
  gl.bindVertexArray(vao);
  gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
  gl.bufferData(gl.ARRAY_BUFFER, mesh.byteLength, gl.DYNAMIC_DRAW);
  gl.enableVertexAttribArray(0);
  gl.vertexAttribPointer(0, 4, gl.FLOAT, false, 0, 0);
  gl.bindVertexArray(null);

  function draw(frame, state) {
    const { progress: p, width: w, height: h, time, menu, preview } = frame;
    const final = p >= 0.735;
    const settle = smooth(0.735, 1, p);
    const intensity = final
      ? smooth(0, 0.09, settle)
      : smooth(0.042, 0.21, p) * (1 - smooth(0.614, 0.718, p));
    if (!intensity) return;

    const nozzle = state.angle - Math.atan(0.743 * state.bank);
    const dx = Math.cos(nozzle),
      dy = Math.sin(nozzle);
    let lastX = state.tip[0],
      lastY = state.tip[1];
    const tail = state.size * 455;
    const step = (Math.max(w, h * 1.16) * 1.42) / STEPS;
    const dropped = smooth(0.17, 0.37, p);
    for (let i = 0; i <= STEPS; i++) {
      const age = i / STEPS;
      let x, y;
      if (final) {
        const pt = approach(settle * (1 - age), state.target, w / h);
        x = w * pt[0];
        y = h * pt[1];
      } else {
        // Advect old exhaust along its release heading. The difference
        // in bearing, integrated along the stream, turns it without folds.
        const ageAtBirth = p - age * 0.32;
        let heading = 3.13 * smooth(0.035, 0.305, ageAtBirth) - 0.63 * smooth(0, 0.064, ageAtBirth);
        const tangent = 2.285 + 0.48 * smooth(0.012, 0.41, age) + 0.116 * Math.sin(5.3 * age);
        heading = mix(heading, tangent, dropped);
        heading = mix(nozzle, heading, smooth(0, 0.092, age));
        x = lastX - (i ? step * Math.cos(heading) : dx * tail);
        y = lastY - (i ? step * Math.sin(heading) : dy * tail);
      }
      const width = final
        ? Math.max(6, w * 0.012)
        : Math.max(1, mix(0.003, 0.047, Math.sqrt(age)) * Math.max(w, h * 0.753));
      const nx = y - lastY,
        ny = lastX - x;
      const r = width / Math.max(Math.hypot(nx, ny), 0.0001);
      const j = i * STRIDE;
      mesh[j] = x + nx * r;
      mesh[j + 1] = y + ny * r;
      mesh[j + 2] = mesh[j + 6] = age;
      mesh[j + 3] = 1;
      mesh[j + 4] = x - nx * r;
      mesh[j + 5] = y - ny * r;
      mesh[j + 7] = -1;
      lastX = x;
      lastY = y;
    }
    gl.useProgram(pass.id);
    gl.bindVertexArray(vao);
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
    gl.bufferSubData(gl.ARRAY_BUFFER, 0, mesh);
    const u = pass.uniforms;
    gl.uniform1i(u.clouds, 0);
    gl.uniform1i(u.approach, final ? 1 : 0);
    gl.uniform2f(u.size, w, h);
    gl.uniform1f(u.time, time);
    gl.uniform1f(u.flight, p);
    gl.uniform1f(u.intensity, intensity);
    if (final && menu && preview) {
      gl.uniform4fv(u.menuBox, menu);
      gl.uniform4fv(u.windowBox, preview);
    }
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 2 * (STEPS + 1));
    gl.bindVertexArray(null);
  }
  return {
    draw,
    dispose() {
      gl.deleteBuffer(buffer);
      gl.deleteVertexArray(vao);
    },
  };
}
