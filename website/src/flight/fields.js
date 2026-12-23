import { program } from './gl';

// Periodic value and 4/8/16-cell Worley bands adapted from portfolio1's
// gl/cloud-fields.ts. See THIRD_PARTY_NOTICES.md.
const SIZE = 80;
const fragment = `#version 300 es
precision highp float;
precision highp int;
uniform float layer;
out vec4 color;
float hash(ivec3 c, uint seed) {
  uvec3 u = uvec3(c);
  uint n = (u.x * 374761393u) ^ (u.y * 668265263u) ^ (u.z * 2147483647u) ^ seed;
  n = (n ^ (n >> 13u)) * 1274126177u;
  return float(n ^ (n >> 16u)) / 4294967296.;
}
float worley(vec3 p, int cells) {
  ivec3 i = ivec3(floor(p));
  float d = 3.;
  for (int z = -1; z <= 1; z++) for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++) {
    ivec3 o = i + ivec3(x, y, z);
    ivec3 c = (o + cells) % cells;
    vec3 q = vec3(o) + vec3(hash(c, 71u), hash(c, 239u), hash(c, 997u)) - p;
    d = min(d, dot(q, q));
  }
  return min(1., sqrt(d));
}
float value(vec3 p) {
  ivec3 i = ivec3(floor(p));
  vec3 f = p - vec3(i);
  vec3 s = f * f * f * (f * (f * 6. - 15.) + 10.);
  float result = 0.;
  for (int z = 0; z <= 1; z++) for (int y = 0; y <= 1; y++) for (int x = 0; x <= 1; x++) {
    ivec3 c = (i + ivec3(x, y, z) + 8) % 8;
    vec3 w = mix(1. - s, s, vec3(x, y, z));
    result += hash(c, 427u) * w.x * w.y * w.z;
  }
  return result;
}
void main() {
  vec3 p = vec3(floor(gl_FragCoord.xy), layer) / ${SIZE}.;
  color = vec4(value(p * 8.), worley(p * 4., 4), worley(p * 8., 8), worley(p * 16., 16));
}`;

export function buildFields(gl) {
  const field = gl.createTexture();
  const target = gl.TEXTURE_3D;
  gl.bindTexture(target, field);
  gl.texParameteri(target, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.texParameteri(target, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.texStorage3D(target, 1, gl.RGBA8, SIZE, SIZE, SIZE);
  const fb = gl.createFramebuffer();
  const { id, uniforms } = program(gl, fragment);
  gl.useProgram(id);
  gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
  gl.viewport(0, 0, SIZE, SIZE);
  for (let i = 0; i < SIZE; i++) {
    gl.framebufferTextureLayer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, field, 0, i);
    if (i === 0 && gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE)
      throw new Error('Incomplete noise target');
    gl.uniform1f(uniforms.layer, i);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }
  gl.deleteFramebuffer(fb);
  gl.deleteProgram(id);
  return field;
}
