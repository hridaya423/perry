export const screen = `#version 300 es
out vec2 uv;
void main(){
  uv = vec2(gl_VertexID == 1 ? 2. : 0., gl_VertexID == 2 ? 2. : 0.);
  gl_Position = vec4(uv*2.-1.,0.,1.);
}`;

export function program(gl, fragment, vertex = screen) {
  const id = link(gl, fragment, vertex);
  return { id, uniforms: locations(gl, id) };
}

export function link(gl, fragment, vertex) {
  const id = gl.createProgram();
  for (const [type, source] of [
    [gl.VERTEX_SHADER, vertex],
    [gl.FRAGMENT_SHADER, fragment],
  ]) {
    const stage = gl.createShader(type);
    gl.shaderSource(stage, source);
    gl.compileShader(stage);
    gl.attachShader(id, stage);
    gl.deleteShader(stage);
  }
  gl.linkProgram(id);
  return id;
}

export function locations(gl, id) {
  if (!gl.getProgramParameter(id, gl.LINK_STATUS)) {
    const errors = gl.getAttachedShaders(id).map((stage) => gl.getShaderInfoLog(stage));
    throw new Error(errors.join('\n') + gl.getProgramInfoLog(id));
  }
  const uniforms = {};
  for (let i = 0; i < gl.getProgramParameter(id, gl.ACTIVE_UNIFORMS); i++) {
    const name = gl.getActiveUniform(id, i).name;
    uniforms[name.replace(/\[0\]$/, '')] = gl.getUniformLocation(id, name);
  }
  return uniforms;
}

export function surface(gl) {
  const fb = gl.createFramebuffer(),
    color = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, color);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
  gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, color, 0);
  let width = 0,
    height = 0;
  return {
    color,
    bind(w, h) {
      gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
      if (width !== w || height !== h) {
        gl.bindTexture(gl.TEXTURE_2D, color);
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
        if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE)
          throw new Error('Incomplete sky target');
        width = w;
        height = h;
      }
      gl.viewport(0, 0, w, h);
    },
    dispose() {
      gl.deleteTexture(color);
      gl.deleteFramebuffer(fb);
    },
  };
}
