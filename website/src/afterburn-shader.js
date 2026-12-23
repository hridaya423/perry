import { link, locations } from './flight/gl';
import { depthAt, outline } from './flight/swift';
import { bird } from './identity';
import { project } from './flight/course';

const ribbon = `#version 300 es
layout(location=0) in vec4 strip;
layout(location=1) in float width;
out vec3 mapping;
void main(){
  gl_Position=vec4(strip.xy,0.,1.);
  mapping=vec3(strip.z,strip.w*width,width);
}`;

const fragment = `#version 300 es
precision highp float;
in vec3 mapping;
out vec4 color;
uniform sampler2D grain;
uniform float time, travel, seconds, lift, narrow, pixel, surge;
uniform vec2 nose;
uniform vec3 hand;
uniform vec3 eddy[5];
uniform vec3 jets[3];

const vec3 hot=vec3(1.,.112,.005);
const vec3 cold=vec3(.006,.061,.86);
const vec3 core=vec3(1.,.386,.076);
const vec3 pearl=vec3(1.,.83,.61);
float sq(float x){return x*x;}
float bell(float x){return exp2(-x*x);}
float band(float q,float center,float width){return bell((q-center)/width);}
float sampleField(vec2 p,float pitch){
  vec2 i=floor(p),f=fract(p);
  return textureLod(grain,(i+.5+f*f*(3.-2.*f))/256., max(0.,log2(pixel/pitch)+.6)).r;
}
float speck(vec2 p){
  return texelFetch(grain,ivec2(p)&255,0).r;
}
float threads(float x,float y,float t) {
  float lane=floor(y/9.);
  float seed=speck(vec2(lane,77.));
  float velocity=2090.+seed*2330.;
  float cell=(x+velocity*t)/614.+seed;
  float age=speck(vec2(floor(cell),lane));
  float v=mod(y,9.)-2.-age*5.;
  float d=(fract(cell)-.37)*614.;
  float blur=velocity*(d<0.?.009:.028);
  float width=max(.72,pixel*.72);
  return bell(d/blur)*bell(v/width)*sq(age)/width;
}

float shutter(vec2 p,vec3 origin,float width){
  float travel=origin.x-p.x;
  float spread=width+max(travel,0.)*.126;
  float v=(p.y-origin.y+travel*origin.z)/spread;
  return (bell(v*3.)+.34*bell(v))*bell(travel/186.)*smoothstep(-7.,8.,travel);
}

// The pressure wave holds the outline while the air moves through it.
vec3 swift(vec2 p,float film,float flare){
  vec2 uv=clamp((p+vec2(210.,128.))/256.,.04,.96);
  float lod=max(0.,log2(pixel)+.18);
  float ink=textureLod(grain,uv,lod).g;
  float glow=textureLod(grain,uv,3.8).g;
  float spine=band(p.y+.025*(p.x+90.),-.7,1.15)*band(p.x,-110.,52.);
  float fringe=textureLod(grain,uv+vec2(.023,-.001),1.74).g;
  vec3 coreLight=mix(core,pearl,smoothstep(-135.,-86.,p.x)*.37+.6);
  return coreLight*(ink*5.8+spine*1.36)*(.76+.42*film)+hot*(glow*.78+fringe*(.59+flare));
}

vec3 openWing(vec2 p,float wind,float ink,float flash){
  vec2 uv=clamp((p+vec2(222.,128.))/256.,.025,.975);
  vec2 drift=vec2(1.,-.085)*(6.+12.*wind)/256.;
  float body=textureLod(grain,uv,1.).b;
  float trail=textureLod(grain,min(uv+drift,.987),2.85).b;
  float air=textureLod(grain,min(uv+2.3*drift,.987),3.6).b;
  float lip=max(0.,body-trail);
  vec3 flame=hot*(trail*.68+air*.24)+core*(body*.64+lip*2.33);
  flame+=pearl*lip*band(p.x,-74.,76.)*.82;
  return flame*(.32+ink)*(.86+.48*flash)*smoothstep(-222.,-129.,p.x)*(1.-smoothstep(-4.,4.,p.x));
}

vec3 bow(vec2 p,float wind,float film,float stream){
  float d=-p.x;
  float h=p.y+2.1*(stream-.5)+1.48*(film-.5);
  float y=h+.272*d;
  float rear=h-.24*d;
  float fold=h-.459*d;
  float rim=band(y,0.,1.1+.004*abs(d));
  float ridge=band(rear,0.,1.15+.018*abs(d));
  float tail=band(fold,0.,1.2+.005*abs(d));
  float light=smoothstep(-7.,14.,d)*(1.-smoothstep(252.,356.,d));
  float cut=204.+.95*abs(h)+.003*h*h;
  float shell=(1.-smoothstep(cut-57.,cut+28.,d+41.*(wind-.5)));
  float sheet=smoothstep(-4.,7.,y)*(1.-smoothstep(-4.,19.,rear))*shell;
  float glass=smoothstep(-3.,7.,rear)*(1.-smoothstep(-2.,4.,fold))*shell;
  float ink=(.38+film*1.24)*(.7+stream*.61);
  vec3 amber=vec3(1.,.323,.138), ice=vec3(.116,.289,.88);
  vec3 col=(amber*.89+pearl*1.03)*rim*2.33;
  col+=(amber*.68+pearl*band(d,25.,112.)*.5)*sheet*(.44+wind*.65);
  col+=mix(ice,pearl,.62)*ridge*1.87+ice*glass*.22;
  col+=pearl*band(d,32.,116.)*sheet*.72+mix(amber,ice,.51)*tail*.49;
  col+=mix(ice,pearl,.57)*band(rear,1.,15.)*band(d,169.,138.)*.17;
  col+=pearl*band(y,1.,.94)*band(d,158.,117.)*(.44+1.3*stream);
  col+=mix(ice,pearl,.24)*band(d,245.,38.)*band(h,67.,38.)*.68;
  col+=core*tail*band(d,314.,28.)*.92;
  col+=pearl*band(rear,-.8,1.72)*band(d,172.,109.)*stream*1.15;
  col+=core*band(y,4.,8.)*band(d,118.,198.)*wind*.65;
  return col*light*ink+pearl*band(d,2.,9.)*band(h,0.,2.7)*2.12;
}

void main(){
  vec2 p=vec2(mapping.x,mapping.y/mapping.z);
  float x=p.x;
  float u=x/1600.;
  float t=time;
  float turn=smoothstep(.034,.22,lift);
  float front=nose.x;
  float falloff=1.-smoothstep(.77,1.,lift);
  float fade=smoothstep(0.,60.,p.y)*(1.-smoothstep(472.,550.,p.y));
  if(x>front+4.||fade*falloff<.0001){color=vec4(0.);return;}

  float reach=0.;
  if(hand.z>.001){
    vec2 delta=p-hand.xy;
    reach=bell(length(delta*vec2(.6,1.))/105.)*hand.z;
    float push=reach*(delta.y*.36+8.*sin(delta.x*.026+5.*t));
    for(int i=0;i<5;i++){
      vec2 v=p-eddy[i].xy;
      float kick=eddy[i].z*bell(v.x/115.)*bell(v.y/71.);
      push+=kick*(.18*v.y+5.*sin(v.x*.031+float(i)));
    }
    p.y+=push;
  }
  float w=.53+.71*u;
  float axis=340.-.081*x;
  float atHead=bell((front-x)/231.);
  float forming=1.-smoothstep(.58,.985,travel);
  float q=(p.y-axis-atHead*forming*(nose.y-(340.-.081*front)))/w;
  float cone=abs(q)*w*1.43*forming;
  float edge=1.-smoothstep(front-90.,front+4.,x+cone);
  if(edge<.001){color=vec4(0.);return;}

  // Wind travels the same distance per second in space. Near streaks cross more screen pixels.
  float X=2700.*log(w/1.24);
  float air=sampleField(vec2((X+t*610.)*.0027,q*.023),44.);
  float grit=speck(gl_FragCoord.xy+floor(t*23.)*vec2(19.,117.));
  float film=.32*grit+.68*speck(gl_FragCoord.xy);
  float spread=(1.-u)*smoothstep(-30.,210.,front-x);
  q+=spread*(12.*(air-.5)+5.*sin(X*.0041+7.3*t));
  float outer=sampleField(vec2((X+1270.*t)/480.+7.,q/21.+33.),21.);
  float mid=sampleField(vec2((X+2780.*t)/372.+3.,q/9.1+11.),9.1);
  float fine=sampleField(vec2((X+4150.*t)/337.+19.,q/2.8+71.),2.8);
  float near=sampleField(vec2((X+5390.*t)/563.+41.,q/6.4+5.),6.4);
  float streak=sampleField(vec2((X+5800.*t)/288.,q/.95+37.),1.88);
  float veil=sampleField(vec2(X*.0019+.47*t,q*.012+11.),84.);
  float vapor=(.12+1.5*sq(outer))*(.29+sq(mid)*1.55)*(.27+sq(fine)*2.3);
  float hair=sq(sq(streak))*(.24+sq(near)*4.7);
  float dust=sq(sq(grit))*sq(sq(fine));
  float wisps=sampleField(vec2((X+3200.*t)/48.,q*.53+19.),2.);
  float ash=(.26+wisps)*sq(sq(film));
  float a=q+(air-.5)*8.+(film-.5)*3.9+(wisps-.5)*2.3;
  float y=axis+a*w;
  float shock=band(x,1500.-max(0.,seconds-.57)*2250.,164.);
  float pulse=band(mod(1900.-x+t*2300.,9280.),1830.,185.);
  float peak=band(x,1161.,154.);
  float cells=peak*1.55+band(x,1001.,64.)*.56+band(x,514.,107.)*.35;
  float burn=.53+cells+1.66*shock+.67*pulse;
  float gap=band(x,778.,204.);
  float tangerine=band(a,-57.,25.)*(.13+peak+.56*band(x,419.,102.))+
                  band(a,2.,11.)*(.1+band(x,438.,151.));
  float base=band(y,447.-.073*x,14.*w)+band(y,461.-.054*x,5.*w)*.77;
  float blue=band(y,218.-.084*x,8.*w)*.48*band(x,866.,317.)+band(y,433.-.161*x,19.*w)*1.19;
  float orange=tangerine+base*smoothstep(129.,762.,x)+band(y,402.-.36*x,15.*w)*band(x,86.,139.);
  float filament=band(a,-52.,5.7)*peak+.69*band(y,451.-.071*x,6.*w)*smoothstep(97.,727.,x);
  blue*=.22+1.61*smoothstep(.08,.88,1.-veil);
  orange*=.18+1.38*smoothstep(.21,.83,veil);
  blue*=.12+1.17*vapor+.48*hair+.21*ash;
  orange*=(.1+.77*vapor+.48*hair+.25*ash)*burn;
  filament*=(.066+.32*sq(near)+.64*hair)*burn;
  float haze=bell(a/141.)*(.01+.049*sq(air)+.017*sq(outer))*vapor;
  float scatter=bell(a/152.)*(.45*dust+.042*ash*outer);
  vec3 col=cold*blue*.65*exp(-4.4*(orange+filament));
  col+=hot*(orange*1.14+filament*.45)+core*filament*.56;
  col+=mix(cold,hot,smoothstep(.18,.8,veil))*(haze+scatter);
  float glint=threads(X,q,t);
  col+=glint*(core*(.12+orange*.8+filament)+vec3(.07,.31,1.)*blue*.91)*bell(q/165.);
  col*=(.37+.81*u)*(1.-.46*gap)*(1.+reach*.8+surge);
  col+=hot*band(y,273.+.034*x,5.)*band(x,140.,79.)*.54;
  col+=core*band(y,405.-.39*x,4.4)*band(x,132.,73.)*.97;
  col+=core*band(y,317.-.019*x,2.7)*band(x,562.,94.)*.33;
  col+=cold*band(y,438.-.17*x,18.*w)*band(x,591.,258.)*(.23+.42*vapor);
  col+=hot*band(y,471.-.069*x,6.*w)*band(x,693.,293.)*(.22+.53*hair);
  col+=core*band(y,471.-.069*x,1.7*w)*band(x,727.,172.)*.26;
  float contact=band(y,182.-.298*(x-1158.),6.5)*band(x,1279.,192.);
  float wash=band(y,187.-.22*(x-1158.),23.)+.88*band(y,380.-.104*(x-1158.),27.);
  col+=(core*contact*1.31+mix(hot,core,.38)*wash*peak*1.27)*(.36+vapor+.65*hair)*(1.-forming)*(1.-turn);
  col+=core*atHead*(band(q,0.,40.)+.25*band(q,0.,88.))*forming*(.38+vapor);
  float exhaust=1.-smoothstep(1381.,1541.,x+max(0.,y-77.)*1.018);
  float wing=band(y,182.-.298*(x-1158.),19.)*band(x,1179.,138.);
  float keel=band(y,404.-.091*(x-1149.),17.)*band(x,1138.,111.);
  col+=mix(hot,core,.47)*(wing+keel)*(1.-turn)*(1.-forming)*(.57+.93*vapor+.69*ash);
  float port=band(y,183.-.136*(x-1158.),11.)*band(x,1154.,75.);
  float wake=band(y,382.-.138*(x-1149.),23.)*band(x,1121.,66.);
  col+=mix(core,pearl,.39)*(port*2.9+wake*1.3)*(1.-turn)*(1.-forming)*(.88+.64*mid);
  col+=hot*band(y,377.-.07*(x-1149.),9.)*band(x,1007.,160.)*(.37+hair+.62*near);
  col*=mix(exhaust,1.-smoothstep(1248.,1435.,x),turn)*(1.-forming)+forming;
  if(seconds<.99){
    float spark=1.-smoothstep(.54,.99,seconds);
    vec2 camera=p+vec2(0.,(wisps+air-1.)*2.);
    float outerGlow=shutter(camera,jets[0],8.)+shutter(camera,jets[2],7.);
    float inner=shutter(camera,jets[1],11.);
    col+=(core*outerGlow*1.23+pearl*inner*.59)*(.6+vapor+.53*hair)*spark;
  }
  col+=core*(.11+.45*shock+.22*pulse)*turn*band(q,2.,44.)*band(x,1119.,147.)*(.6+hair);
  col*=.26+film*1.09+ash*.86;

  float memory=1.-smoothstep(.036,.26,lift);
  if(memory>.001) {
    vec2 pos=p-vec2(0.,(air-.5)*3.3+sin(t*2.3)*1.9);
    float firstX=mix(232.,643.,narrow);
    vec2 first=pos-vec2(firstX,340.-.081*firstX);
    float f0=smoothstep(4.,132.,front-firstX);
    float f1=smoothstep(8.,210.,front-590.);
    float f2=smoothstep(6.,258.,front-990.);
    vec3 echoes=swift(first,film,pulse)*f0;
    vec2 second=pos-vec2(598.,291.);
    float eddy2=band(second.x,-31.-3.2*abs(second.y),49.+.39*abs(second.y));
    float stream=band(second.y,0.,28.)+.65*band(second.y,-44.,5.)+.6*band(second.y,40.,7.);
    if(narrow<.5&&abs(second.x+111.)<136.&&abs(second.y)<98.) {
      vec2 offset=vec2((air-.5)*8.,(wisps+film-1.)*3.);
      echoes+=(openWing(second+offset,mid,film*(.72+vapor+hair),pulse)+
        core*band(second.y,-.7,2.4)*band(second.x,-83.,79.)*.92)*f1;
    }
    echoes+=mix(hot,core,.55)*eddy2*stream*(.66+mid+.48*hair+vapor+glint)*f1*(1.-narrow)*(film+.32);
    echoes+=bow(pos-vec2(988.,261.),air,film,mid)*(1.02+.61*pulse)*f2;
    col+=echoes*memory;
  }
  float vanish=mix(1.,smoothstep(0.,.55,u),smoothstep(.01,.18,lift));
  float pk=max(col.r,max(col.g,col.b));
  vec3 hue=col/max(.0001,pk);
  hue=mix(hue,vec3(1.,.91,.78),smoothstep(1.75,6.55,pk)*.93);
  vec3 radiance=max(vec3(0.),sqrt((1.-exp(-pk*1.49))*hue+.0036)-.06);
  radiance*=edge*fade*falloff*vanish;
  color=vec4(radiance,max(radiance.r,max(radiance.g,radiance.b)));
}`;

export function afterburn(canvas) {
  const gl = canvas.getContext('webgl2', {
    alpha: true,
    antialias: false,
    depth: false,
    powerPreference: 'low-power',
  });
  if (!gl) return null;
  const parallel = gl.getExtension('KHR_parallel_shader_compile');
  const id = link(gl, fragment, ribbon);
  gl.flush();
  let uniforms, narrow;
  const steps = 224;
  const strip = new Float32Array((steps + 1) * 10);
  const buffer = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
  gl.bufferData(gl.ARRAY_BUFFER, strip.byteLength, gl.DYNAMIC_DRAW);
  for (const [location, count, start] of [
    [0, 4, 0],
    [1, 1, 16],
  ]) {
    gl.enableVertexAttribArray(location);
    gl.vertexAttribPointer(location, count, gl.FLOAT, false, 20, start);
  }
  const texture = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, texture);
  // The shutter exposes two poses. Pack both masks and the noise in one mip chain.
  const plate = document.createElement('canvas');
  plate.width = 256;
  plate.height = 512;
  const ctx = plate.getContext('2d', { willReadFrequently: true });
  ctx.translate(210 - 158, 128 - 55);
  ctx.fill(new Path2D(bird), 'evenodd');
  ctx.setTransform(0.86, 0, 0, 0.74, 222, 384);
  ctx.fill(new Path2D(outline(0.48, 0)));
  const mask = ctx.getImageData(0, 0, 256, 512).data;
  const field = new Uint8Array(256 * 256 * 3);
  let seed = 29173;
  for (let i = 0, a = 3; i < field.length; i += 3, a += 4) {
    seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
    field[i] = seed >>> 24;
    field[i + 1] = mask[a];
    field[i + 2] = mask[a + 256 * 256 * 4];
  }
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGB8, 256, 256, 0, gl.RGB, gl.UNSIGNED_BYTE, field);
  gl.generateMipmap(gl.TEXTURE_2D);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  const eddies = new Float32Array(15),
    jets = new Float32Array(9);
  let last = 0,
    snapshot = -1;
  return {
    ready() {
      if (uniforms) return true;
      if (parallel && !gl.getProgramParameter(id, parallel.COMPLETION_STATUS_KHR)) return false;
      uniforms = locations(gl, id);
      gl.useProgram(id);
      return true;
    },
    resize(portrait) {
      const width = Math.min(2304, Math.round(canvas.clientWidth * Math.min(devicePixelRatio, 2)));
      if (canvas.width !== width) {
        canvas.width = width;
        canvas.height = Math.round((width * 550) / 1600);
        gl.viewport(0, 0, width, canvas.height);
      }
      narrow = portrait ? 1 : 0;
    },
    bend(p, size, zoom, path) {
      project(canvas, strip, p, size, zoom, path, 48);
      gl.bufferSubData(gl.ARRAY_BUFFER, 0, strip);
      gl.uniform1f(uniforms.narrow, narrow);
      gl.uniform1f(
        uniforms.pixel,
        Math.max(1600 / canvas.width, 1 / (size * 2)) / Math.sqrt(depthAt(p, zoom)),
      );
    },
    paint(t, travel, age, p, nose, hand, surge, tips) {
      const dt = Math.max(0, t - last);
      last = t;
      if (hand[2] > 0.001) {
        if (snapshot < 0) eddies.fill(0);
        const drag = Math.exp(-dt * 4.2);
        for (let i = 0; i < eddies.length; i += 3) {
          eddies[i] -= 590 * dt;
          eddies[i + 2] *= drag;
        }
        if (t - snapshot > 0.064) {
          eddies.copyWithin(3, 0, 12);
          eddies.set(hand);
          snapshot = t;
        }
        gl.uniform3fv(uniforms.eddy, eddies);
      } else {
        snapshot = -1;
      }
      if (age < 0.99) {
        for (let i = 0, j = 0; i < 6; i += 2, j += 3) {
          const x = nose[0] + tips[i],
            y = nose[1] + tips[i + 1];
          const dx = x - jets[j],
            dy = y - jets[j + 1];
          const speed = dx / Math.max(0.001, dt);
          const slope = speed > 160 && speed < 8000 ? Math.max(-0.7, Math.min(0.7, dy / dx)) : -0.08;
          jets[j] = x;
          jets[j + 1] = y;
          jets[j + 2] = age < 0.05 ? -0.08 : jets[j + 2] + (slope - jets[j + 2]) * (1 - Math.exp(-dt * 47));
        }
        gl.uniform3fv(uniforms.jets, jets);
      }
      gl.uniform3fv(uniforms.hand, hand);
      gl.uniform1f(uniforms.time, t);
      gl.uniform1f(uniforms.travel, travel);
      gl.uniform1f(uniforms.seconds, age);
      gl.uniform1f(uniforms.lift, p);
      gl.uniform1f(uniforms.surge, surge);
      gl.uniform2fv(uniforms.nose, nose);
      gl.clear(gl.COLOR_BUFFER_BIT);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, strip.length / 5);
    },
    dispose() {
      gl.deleteBuffer(buffer);
      gl.deleteTexture(texture);
      gl.deleteProgram(id);
    },
  };
}
