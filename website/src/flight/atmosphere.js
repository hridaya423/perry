// Coordinates are kilometres, y up. The air column remains in world space as
// the camera goes over the lip, banks through the opening and clears the base.
export const atmosphere = `#version 300 es
precision highp float;
precision highp sampler3D;
uniform sampler3D field;
uniform vec3 eye, sun;
uniform mat3 camera;
uniform vec2 lens;
uniform float time, night, flight, focus, quality;
in vec2 uv;
out vec4 pixels;

const float TOP = 1.21;
const float BASE = -.79;
const float RANGE = 39.;
float saturate(float v) { return clamp(v, 0., 1.); }
float square(float v) { return v*v; }
float cloud(vec3 point, bool fine) {
  if (point.y > TOP || point.y < BASE) return 0.;
  vec3 p = point - vec3(.017, .0, .003)*time;
  vec4 weather = texture(field, p*.063 + vec3(.84,.25,.4));
  vec3 drift = weather.rgb - .5;
  vec3 q = p + .19*drift;
  float canyon = 1.-smoothstep(1.1,2.8,length(point.xz-vec2(.0,3.9)));
  vec4 mass = texture(field,q*.198);
  float ceiling =  .218 + 1.12*drift.r + .67*(.48 - weather.g);
  ceiling += .12*exp(-.2*square(point.z-3.9));
  vec2 towers = (p.xz - vec2(-.23,6.45))*vec2(.88,.8);
  towers.x = abs(towers.x)-2.24;
  ceiling += .8*exp(-1.68*dot(towers,towers));
  float upper = p.y - ceiling;
  float lower = -.489 - p.y + .46*drift.b +.24*drift.r;
  float edge = max(upper, lower);
  vec2 aperture = point.xz-vec2(.0,3.9);
  float radius = length(mat2(.83,.56,-.56,.83)*aperture * vec2(.69, 1.17));
  float well = .439 + .194*point.y - radius;
  well += .18*(mass.r-.5);
  edge = max(edge, well);
  edge += (dot(mass.gba-vec3(.46), vec3(.76,.22,.081)) + (mass.r-.5)*.091)*(1.-.48*canyon);
  if(edge > .32) return -edge;
  q+=canyon*vec3(.02,.21,-.01);
  vec4 clump=texture(field,q*.544+vec3(.65,.36,.69));
  edge+=(clump.g-.455)*(.101+.263*canyon);
  if(fine) {
    vec3 billow = q + (mass.rgb-.5)*.076 - vec3(.0,.004, .002)*time;
    vec4 detail = texture(field, billow*1.38 + vec3(.36,.15,.89));
    edge += dot(detail.gba - .43, vec3(.215,.068,.026));
    vec4 fringe = texture(field, billow*5.84+detail.rgb*.047);
    edge += dot(fringe.gba-.43,vec3(.057,.021,.012));
    edge += (texture(field,billow*18.53).g-.43)*.014;
  }
  if(edge>.099) return -edge;
  edge=max(edge,.138-radius+.095*drift.g);
  float core = 1.-smoothstep(-.051,.009,edge);
  float vapor = 1.-smoothstep(-.03,.108,edge);
  return (core*(.85+.36*weather.r) + .034*vapor) *
    smoothstep(BASE, BASE+.17,p.y)*(1.-smoothstep(TOP-.2,TOP,p.y));
}

float shadow(vec3 p, float footprint) {
  float span = max(.0095,footprint*.22);
  float offset = span*.72;
  float depth = 0.;
  for(int j=0;j<6;j++){
    if(j==5 && quality<.7) break;
    depth += max(0.,cloud(p+sun*offset, j<2)) * span;
    offset += span;
    span *= 2.42;
    if(offset > 2.5 || depth > 1.35) break;
  }
  return depth;
}

vec3 background(float elevation, float facing) {
  float high = smoothstep(-.015,.77,elevation);
  float haze = exp(-abs(elevation+.079)*9.8);
  vec3 blue = mix(vec3(.0,.366,.694),vec3(.0,.134,.331),pow(high,.753));
  blue += vec3(.665,.491,.134)*haze;
  float diver = smoothstep(.15,.91,-elevation);
  blue = mix(blue,vec3(.016,.239,.416),diver);
  float halo = pow(facing,11.)*.066+pow(facing,220.)*mix(.38,.078,night)+pow(facing,2680.)*.43+pow(facing,16620.)*1.05;
  float dawn = exp(-abs(elevation-.021)*8.);
  vec3 dusk = mix(vec3(.057,.26,.51),vec3(.002,.056,.139),pow(high,.44));
  dusk += vec3(.73,.323,.098)*dawn + vec3(.362,.163,.031)*pow(facing,16.);
  vec3 sky=mix(blue,dusk,night);
  sky += halo * vec3(1.,.73,.46);
  return sky;
}

vec3 lighting(vec3 p,float optical,float density,float facing) {
  float h = saturate(.46+p.y*.68);
  float direct = exp(-28.*optical);
  float bounce = exp(-8.1*optical);
  float deep = exp(-1.16*optical);
  float flank=1.-max(0.,cloud(p+vec3(.026,.071,.017),true));
  float up=clamp(flank,0.,1.);
  float wrap=exp(-.8*max(0.,cloud(p+vec3(.071,.163,-.05),false)));
  float phase = pow(facing,8.) + 2.*pow(facing,68.);
  vec3 ambient = mix(vec3(.002,.024,.074),vec3(.009,.114,.276),h);
  ambient*= (.11+.38*deep+.31*up*wrap) * (1.-night*.59);
  vec3 warm = mix(vec3(1.,.44,.157),vec3(1.,.302,.073),night);
  float powder = 1.-exp(-density*4.1);
  vec3 scatter = warm * (3.23*direct + .294*bounce)*(1.+.7*phase)*(.59+.76*powder);
  scatter += vec3(.025,.088,.16) * deep * (.32+.64*h) * (1.-night*.46);
  vec3 bounced = vec3(.145,.213,.31)*(.025+.5*deep)*(.15+.91*up)*wrap;
  return ambient+scatter+bounced*(1.-.68*night);
}

float ridge(vec3 p) {
  vec4 billow=texture(field,p*.156);
  vec4 clump=texture(field,p*.68+billow.rgb*.071);
  vec3 fine=texture(field,p*2.64+clump.gba*.056).gba;
  return dot(billow.rgb,vec3(.48,-.71,-.27)) + dot(clump.gba,vec3(-.23,-.096,-.065))
    + dot(fine,vec3(-.069,-.03,-.012)) + .54;
}

// A second, lower bank remains visible through the opening in the cloud bank.
vec3 lowerDeck(vec3 ray,vec3 clear,float jitter){
  float dist=(-4.51-eye.y)/ray.y;
  vec3 q=eye+ray*dist-vec3(-.032*time,0.,2.4);
  float left=1.;
  vec3 haze=vec3(0.);
  for(int i=0;i<15;i++){
    float h=.54-(float(i)+jitter)*.062;
    vec3 p=q+ray*(h/ray.y);
    float fog=ridge(p)-h;
    if(fog<-.025)continue;
    float light=smoothstep(-.115,.061,h+.026-ridge(p+.09*sun));
    float w=smoothstep(-.032,.083,fog)*left;
    vec3 grey=mix(vec3(.016,.133,.32),vec3(.038,.37,.611),.5+h);
    haze+=w*(grey+light*mix(vec3(.081,.122,.145),vec3(.61,.477,.328),smoothstep(.011,.39,h)));
    left-=w;
    if(left<.022)break;
  }
  return mix(clear,haze+left*clear,.75*smoothstep(.38,.88,-ray.y));
}

void main(){
  vec2 xy = (uv-.5)*lens;
  vec3 ray = normalize(camera*vec3(xy,1.));
  float facing = max(0.,dot(ray,sun));
  vec3 sky = background(ray.y, facing);
  float invY = 1./(abs(ray.y) < .0001 ? .0001 : ray.y);
  vec2 hits = (vec2(BASE,TOP)-eye.y)*invY;
  float start = max(.045,min(hits.x,hits.y));
  float end = min(RANGE,max(hits.x,hits.y));
  sky+=vec3(1.,.74,.42)*pow(facing,9.)*.084;
  if(end<=start) { pixels=vec4(sky,1.); return; }

  float jitter = .08+.84*fract(52.9829189*fract(dot(gl_FragCoord.xy,vec2(.06711056,.00583715))));
  float stride=0.;
  float t=start, transmittance=1., frontT=1., light=0.;
  float depth=0., lastLit=-1., radianceAge=0.;
  vec3 sum=vec3(0.);
  for(int i=0;i<128;i++){
    if(t>=end || transmittance<.007) break;
    float span = (.009 + .0031*t) * mix(3.3,.94,quality);
    float d = t+span*jitter;
    vec3 p = eye + d*ray;
    float rho = cloud(p,true);
    if(rho < .002){
      stride = max(span*1.35, min(.27,-rho*.34));
      t += stride;
      lastLit=-1.;
      continue;
    }
    if (stride>span*1.55) { t-=stride*.82; stride=0.; continue; }
    stride=0.;
    if(lastLit<0. || radianceAge>span*mix(2.8,1.3,quality)){
      light=shadow(p,span);
      lastLit=t;
      radianceAge=0.;
    }
    float absorb = 1.-exp(-rho*span*35.);
    float weight = transmittance*absorb;
    sum += weight*lighting(p,light,rho,facing);
    depth += weight*d;
    transmittance *= (1.-absorb);
    if(d<focus) frontT=transmittance;
    t+=span;
    radianceAge+=span;
  }
  float amount = 1.-transmittance;
  float distanceToCloud = depth/max(amount,.0001);
  vec3 cloudColor=sqrt(1.-exp(-1.24*sum/max(amount,.0001)));
  float under=smoothstep(.681,.798,flight);
  float mist=1.-exp(-distanceToCloud*(.017+.128*under));
  cloudColor = mix(cloudColor,sky, mist*.93);
  if(transmittance>.02 && ray.y<-.38 && flight>.12)sky=lowerDeck(ray,sky,jitter);
  vec3 result=mix(sky,cloudColor,amount);
  float blanket=under*(1.-exp(-distanceToCloud*.21));
  result=mix(result,vec3(.81,.851,.935),blanket);

  pixels=vec4(result,frontT);
}`;

export function cameraAt(progress, aspect, time, night, lookX = 0, lookY = 0) {
  const step = (a, b) => {
    const t = Math.min(1, Math.max(0, (progress - a) / (b - a)));
    return t * t * (3 - 2 * t);
  };
  const drop = step(0.06, 0.68),
    bank = step(0.16, 0.66),
    lift = step(0.499, 0.777);
  const dive = step(0.082, 0.519) * (1 - lift);
  const startPitch = night ? 0.293 : 0.207;
  const pitch = startPitch - dive * 1.58 - lift * (startPitch + 0.092) + 0.012 * lookY;
  const yaw = -2.08 * bank + 0.016 * lookX;
  const roll = 0.21 * Math.sin(drop * Math.PI * 2) + 0.058 * dive;
  const [s, c, sy, cy, sr, cr] = [
    Math.sin(pitch),
    Math.cos(pitch),
    Math.sin(yaw),
    Math.cos(yaw),
    Math.sin(roll),
    Math.cos(roll),
  ];
  const matrix = [
    cy * cr - s * sy * sr,
    c * sr,
    -sy * cr - s * cy * sr,
    -cy * sr - s * sy * cr,
    c * cr,
    sy * sr - s * cy * cr,
    c * sy,
    s,
    c * cy,
  ];
  const sunYaw = -1.07 * (1 - night) - 0.52 * night;
  const angle = (0.195 - 0.217 * step(0.68, 0.842)) * (1 - night) - 0.031 * night;
  const sun = [Math.sin(sunYaw) * Math.cos(angle), Math.sin(angle), Math.cos(sunYaw) * Math.cos(angle)];
  const eye = [
    0.035 * Math.sin(drop * 4.3) - 0.015 * lift + 0.062 * lookX,
    1.504 - 2.51 * step(0.464, 0.801) + 0.026 * lookY,
    3.93 * step(-0.14, 0.5) + 0.18 * lift + 0.08 * Math.sin(time * 0.09) * (1 - drop) + 13.6 * night,
  ];
  const fov = 1 + 0.26 * dive;
  return { matrix, eye, sun, lens: [aspect * fov, fov], focus: 0.23 + 0.76 * dive + 0.65 * step(0.51, 0.68) };
}
