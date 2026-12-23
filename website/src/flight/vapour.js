import { program, surface } from './gl';

// Ping-pong flow maps. RG stores signed velocity in the swift's frame, B
// carries condensate and A distinguishes open sky from initialized cells.
export const flowMap = `
vec2 cell(vec2 p){return (p+vec2(592.,64.))/vec2(2240.,640.);}
vec2 velocity(vec4 v){return (v.rg*255.-128.)*2.6*v.a;}
`;

const advect = `#version 300 es
precision highp float;
uniform sampler2D previous;
uniform float time, dt;
uniform vec3 gust;
in vec2 uv;
out vec4 next;
${flowMap}
float sq(float v){return v*v;}

void main(){
  vec2 p=uv*vec2(2240.,640.)-vec2(592.,64.);
  float height=p.y-257.;
  float side=sign(height);
  float airspeed=715.+.63*abs(height)+53.*sin(.039*height+time);
  vec2 here=velocity(texture(previous,uv));
  vec2 at=p-dt*(here-vec2(airspeed,0.));
  vec4 old=texture(previous,cell(at));
  vec2 drift=velocity(old)*exp(-2.9*dt);
  float vapor=old.b*exp(-7.7*dt);
  float band=clamp(round((p.x-502.)/171.),0.,4.);
  float phase=time*6.6-band*.89;
  float dy=(height-band*1.375-5.7*sin(phase-.55))/(83.+8.*sin(phase+.3)+band*1.62);
  float head=600.+171.*band+13.*sin(phase)-(156.-band*11.75)*pow(abs(dy),1.37-.085*band);
  float pressure=exp(-sq((p.x-head+44.)*.019)-sq(dy*.84));
  float wing=exp(-sq((p.x-92.)*.0053)-sq((abs(height)-78.)*.059));
  float eddy=sin((p.x+time*645.)*.039+abs(height)*.053);
  vec2 radius=p-gust.xy;
  vec2 push=gust.z*radius*exp(-dot(radius,radius)*.000028);
  drift+=dt*(vec2(-56.,side*(198.+810.*eddy))*pressure+push*36.);
  drift+=dt*wing*vec2(173.*eddy,side*(484.*eddy-94.));
  vapor+=dt*(6.72*pressure+2.36*wing)*(1.+eddy*.21);
  float edge=(1.-smoothstep(1482.,1611.,p.x))*(1.-smoothstep(224.,307.,abs(height)));
  next=vec4((clamp(drift*edge/2.6,-127.,127.)+128.)/255.,vapor*edge,1.);
}`;

export function createVapour(gl) {
  const { id, uniforms: u } = program(gl, advect);
  const buffers = [surface(gl), surface(gl)];
  for (const map of buffers) map.bind(616, 176);
  let read = 0,
    last = -1;
  return {
    step(time, impulse, state) {
      if (last === time) return buffers[read].color;
      const dt = last >= 0 && time > last ? Math.min(0.047, time - last) : 1 / 60;
      last = time;
      const write = buffers[1 - read];
      write.bind(616, 176);
      gl.useProgram(id);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, buffers[read].color);
      gl.uniform1i(u.previous, 0);
      gl.uniform1f(u.dt, dt);
      gl.uniform1f(u.time, time);
      gl.uniform3f(
        u.gust,
        (impulse[0] - state.origin[0]) / state.scale + 1730,
        (impulse[1] - state.origin[1]) / state.scale + 80,
        impulse[2],
      );
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      read = 1 - read;
      return write.color;
    },
    dispose() {
      for (const buffer of buffers) buffer.dispose();
      gl.deleteProgram(id);
    },
  };
}
