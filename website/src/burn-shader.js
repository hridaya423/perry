export const burn = `#version 300 es
precision highp float;
in vec2 uv;
out vec4 color;
uniform highp sampler2D before, after, grain;
uniform vec4 view;
uniform float time, beak;
const vec3 ember=vec3(1.,.137,.012);
const vec3 gold=vec3(1.,.43,.094);
const vec3 cream=vec3(1.,.84,.63);
const vec3 blue=vec3(.038,.127,1.);

mat2 rotate(float a){return mat2(cos(a),sin(a),-sin(a),cos(a));}
float pulse(float u){return exp2(-u*u);}
float noise(vec2 p){return textureLod(grain,p/256.,0.).r;}

vec3 plume(float d,float y,float film){
  if(d<0.)return vec3(0.);
  float w=.016+.24*(1.-exp(-d*1.25));
  float twist=.16*sin(d*5.6-time*2.1)*(1.-exp(-d*2.));
  float z=y/w+.12*(noise(vec2(d*2.-time*3.,y*30.))-.5);
  if(abs(z)>3.)return vec3(0.);
  float a=z+twist,b=z-twist,x=d-time*1.9;
  float fine=noise(vec2(x*4.8,a*88.));
  float gas=noise(vec2(x*2.2,b*17.));
  float hair=noise(vec2(x*2.,b*140.));
  float line=noise(vec2(x*1.6,a*150.));
  vec3 c=blue*(pulse((b-.62)/.32)+.5*pulse((b+1.1)/.24))*(.05+gas*gas*1.5+pow(hair,4.)*1.4);
  c+=ember*(pulse((a+.42)/.34)+.8*pulse((b-1.2)/.22))*(.06+gas*1.2+fine*fine);
  c+=gold*pulse(a/.17)*(.2+gas*2.4+pow(line,5.)*2.4);
  c+=cream*(pulse((a+.4)/.03)+pulse((b-.8)/.024))*pow(line,3.)*1.6;
  return c*exp(-d*1.5)*smoothstep(0.,.09,d)*(.4+film*.9);
}

void main(){
  float aspect=view.x/view.y;
  vec2 s=vec2(uv.x,1.-uv.y);
  vec2 p=vec2(s.x*aspect,s.y);
  float size=view.z,k=clamp(aspect/1.5,.36,1.);
  float cy=view.w-.03*sin(beak*2.6)+.007*sin(time*1.9);
  float d=beak-p.x,y=p.y-cy;
  float film=noise(floor(p*view.y)+floor(19.*time)*vec2(17.,101.));
  float ash=noise(vec2(p.x*11.-time*2.,p.y*620.));
  float slab=noise(vec2(p.x*5.-time*.9,p.y*74.));
  float e=d-(.10+.34*abs(y)+.30*ash*slab)*k;
  float burnt=smoothstep(0.,.035,e);
  float cool=exp(-max(e,0.)*2.5/k);
  float near=smoothstep(-.42*k,0.,e);

  vec3 c=vec3(0.);
  float tug=near*near*(.012+.10*ash*slab)*k;
  float old=texture(before,s+vec2(tug/aspect,0.)).r*(1.-burnt);
  c+=old*mix(vec3(.21,.198,.19),mix(ember,gold,ash)*2.1,near*near*near);
  if(e>0.&&e<1.4){
    float shred=textureLod(before,s+vec2((.05+d*.62)*(.4+.6*slab)/aspect,(slab-.5)*.02),1.).r;
    c+=shred*mix(ember,gold,ash)*pow(ash,3.)*exp(-e*3.6/k)*4.;
  }

  float melt=cool*cool*(ash-.5)*.07*k*k;
  float now=texture(after,s+vec2(melt/aspect,0.)).r*burnt;
  vec3 hot=mix(mix(ember,gold,.35+.65*slab)*1.8,cream*5.,smoothstep(.80,1.,cool));
  c+=now*mix(vec3(1.,.97,.92)*5.,hot,smoothstep(.12,.74,cool));
  float bloom=textureLod(after,s,4.).r*.6+textureLod(after,s,6.).r;
  c+=burnt*bloom*(1.-now)*(ember*cool*.62+mix(blue,ember,s.x)*.018);

  c+=plume(d,y,film)*(1.-.55*now);
  float sparks=pow(noise(vec2(p.x*26.-time*34.,p.y*view.y*.55)),40.);
  c+=mix(ember,cream,ash)*sparks*exp(-max(d,0.)*1.9)*step(0.,d)*7.*pulse(y/(.05+.26*min(d,1.)));

  vec2 local=vec2(-d,y)/size*rotate(-.10-.05*sin(time*1.4))+vec2(.46,.041);
  if(max(abs(local.x),abs(local.y))<.66){
    float edge=(textureLod(grain,.5+.75*local,0.).g*255.-128.)/3.;
    float aa=max(.5,129./(size*view.y));
    float face=1.-smoothstep(-aa,aa,edge);
    c+=mix(ember,gold,.6)*(.55*pulse(edge/5.4)+.3*pulse(edge/13.))*(.7+.6*film);
    c=mix(c,cream*(4.+film),face);
  }
  float value=max(c.x,max(c.y,c.z));
  vec3 hue=c/max(value,.0001);
  hue=mix(hue,vec3(1.,.93,.83),.95*smoothstep(1.4,6.5,value));
  color=vec4(max(vec3(0.),sqrt((1.-exp(-value*1.7))*hue+.0036)-.06),1.);
}`;
