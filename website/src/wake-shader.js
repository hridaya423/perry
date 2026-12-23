export const wake = `#version 300 es
precision highp float;
in vec2 uv;
out vec4 color;
uniform highp sampler2D before, after, grain;
uniform vec4 view;
uniform vec2 turn;
uniform float time, phase, signal;
const vec3 ember=vec3(1.,.137,.012);
const vec3 gold=vec3(1.,.43,.094);
const vec3 cream=vec3(1.,.84,.63);
const vec3 blue=vec3(.038,.127,1.);
const float camera=3.36;
const float depth=.104;

mat2 rotate(float a){
  return mat2(cos(a),sin(a),-sin(a),cos(a));
}
float pulse(float u){return exp2(-u*u);}
float noise(vec2 p){return textureLod(grain,p/256.,0.).r;}
float field(vec2 p,float u){
  vec2 q=.5+p*.875;
  float d;
  if(u==1.)d=textureLod(after,q,0.).r;
  else if(u==0.)d=textureLod(before,q,0.).r;
  else d=mix(textureLod(before,q,0.).r,textureLod(after,q,0.).r,u);
  return (d*255.-128.)/1344.;
}
vec2 normalAt(vec2 p,float u) {
  vec2 s=vec2(.005,0.);
  return normalize(vec2(field(p+s,u)-field(p-s,u),field(p+s.yx,u)-field(p-s.yx,u))+vec2(1e-6));
}
float packet(float x){
  return pulse(x/(x<0.?.16:.037));
}
vec3 stream(vec2 p,float reach,float film){
  float d=-p.x;
  float size=view.w<.7?.38:.47;
  float perch=reach*.062+.013*sin(time*1.27);
  if(d<0. || d>reach+size || abs(p.y-perch)>.54) return vec3(0.);

  // The beak is the fixed end of the moving filaments.
  float s=d/(reach-.46*size);
  float u=clamp(s,0.,1.);
  float front=(signal-.22)/.64;
  float arrival=pulse((signal-.876)/.11);
  float center=mix(.0,perch,smoothstep(0.,1.,u));
  center+=sin(3.14159*u)*(.048*sin(u*7.3-time*1.73)+.017*sin(14.5*u-time*2.6));
  float y=p.y-center;
  vec3 c=vec3(0.);
  if(s<1.085 && abs(y)<.38) {
    float x=d-time*1.82;
    float drift=noise(vec2(x*2.,y*10.))-.5;
    float w=(1.-.94*smoothstep(.34,1.,u))*(1.05+.10*sin(u*8.-time*1.78));
    float twist=.050*sin(u*6.8-time*1.9)+.026*cos(u*11.-time*2.4);
    float z=(y+(film-.5)*.004)/w+.012*drift;
    float a=z+twist;
    float b=z-twist;
    float fine=noise(vec2(x*4.8,a*460.));
    float gas=noise(vec2(x*2.2,b*60.));
    float hair=noise(vec2(x*2.,b*427.));
    float line=noise(vec2(x*1.6,a*449.));
    float haze=noise(vec2(x*4.,a*118.));
    float curl=.027*cos(11.*u-time*3.3);
    float hot=packet(s-front);
    float cool=packet(s-front+.105);
    float light=packet(s-front-.034);
    float surge=max(hot,cool);
    float driftGold=packet(s+0.26-1.62*fract(time*.69));
    float driftBlue=packet(s+0.26-1.62*fract(time*.83+.4));
    c=blue*(pulse((b-.062)/.029)+.39*pulse((b+.13)/.023))*(.04+gas*gas*1.4+pow(hair,4.))*(1.+cool*3.);
    c+=ember*(pulse((a+.048)/.036)+pulse((b-.14)/.023)*.88)*(.047+haze*haze*1.56+fine*fine*.74)*(1.+hot*3.5);
    c+=gold*pulse((a+curl)/.016)*(.13+haze*haze*2.55+pow(line,5.)*2.)*(1.+light*4.);
    c+=mix(blue,gold,gas)*(.14+.38*surge)*pulse(z/.15)*pow(film,2.);
    c+=mix(blue,ember,smoothstep(-.04,.15,y))*pulse(z/.19)*pow(hair,6.)*haze*.48;
    c+=cream*(pulse((a+.049)/.0025)+pulse((b-.12)/.002))*pow(line,4.);
    c+=cream*pulse((a+curl)/.006)*(2.+4.*fine)*light+vec3(.25,.39,1.)*pulse((b-.062)/.009)*cool*2.8;
    c+=cream*driftGold*pulse((a+.044)/.004)*(.7+2.7*line);
    c+=vec3(.47,.69,1.)*driftBlue*pulse((b-.051)/.004)*(.5+3.*hair);
    c*=smoothstep(.04,.34,d)*(1.-smoothstep(1.,1.022,s))*(.21+film*.8+.8*pow(film,6.))*(.99+1.2*u*u);
  }

  vec2 tip=vec2(reach-.46*size-d,p.y-perch)/size;
  vec2 local=tip*rotate(-.092-.068*arrival)+vec2(.46,.041);
  float glint=pulse(length(tip*vec2(.91,1.35))/.065);
  c+=gold*glint*(.055+.85*arrival);
  if(max(abs(local.x),abs(local.y))<.66) {
    vec2 pos=.5+.75*local;
    float edge=(textureLod(grain,pos,0.).g*255.-128.)/3.;
    float aa=max(.46,129./(size*view.z));
    float face=1.-smoothstep(-aa,aa,edge);
    float aura=.37*pulse(edge/5.4)+.18*pulse(edge/13.2);
    float catchLight=pulse((signal-.85-(.46-local.x)*.19)/.082);
    c+=mix(ember,gold,.29+.71*catchLight)*aura*(.82+3.65*catchLight)*(.5+.85*film);
    c=mix(c,cream*(3.7+film+3.3*catchLight),face);
  }
  return c;
}
vec3 metal(vec2 p,vec3 c,float u,float shock,float film) {
  float bank=.43+turn.x+.073*sin(time*.77)+.16*pulse((phase-.42)/.15);
  float tilt=.18+turn.y+.058*cos(time*.53);
  vec3 eye=vec3(0.,0.,camera), ray=vec3(p,-camera);
  ray.xy=rotate(.047+.034*sin(time*.48))*ray.xy;
  eye.xz=rotate(bank)*eye.xz;
  ray.xz=rotate(bank)*ray.xz;
  eye.yz=rotate(tilt)*eye.yz;
  ray.yz=rotate(tilt)*ray.yz;
  vec2 slope=ray.xy/ray.z;
  vec2 front=eye.xy+slope*(depth*.5-eye.z);
  float d=field(front,u);
  float px=1.22/view.z;
  float shine=pulse((p.x+.38*p.y-.15*sin(.94*time)-turn.x*.46)/.35);
  float trail=length(slope)*depth;
  vec3 glow=mix(blue,ember,smoothstep(-.29,.07,p.x-.48*p.y));
  if(d>0. && p.x<.13) {
    float streak=noise(vec2(p.x*9.+time*2.7,p.y*390.));
    float lag=.014+.146*streak;
    float wake=field(front+vec2(1.,-.09)*lag,u);
    float powder=pow(film,6.)*(.35+2.4*streak);
    float track=pulse(wake/.016)*(.065*streak+powder);
    vec3 aura=mix(blue,gold,smoothstep(.04,.67,streak));
    c+=aura*track*smoothstep(-.08,.43,-p.x)*(1.-smoothstep(.5,.70,-p.x))*(.6+shock*1.92);
  }
  c+=glow*(.057+.10*shine+shock*.32)*pulse(d/.024)*(.32+1.3*film*film);
  if(d>trail+px) return c;

  // Walk the viewing ray from the front plane to the first side wall.
  float h=0., wall=d;
  vec2 q=front;
  for(int i=0;i<11;i++) {
    if(wall<px*.45 || h>=1.) break;
    h=min(1.,h+max(px*.36,.86*wall)/max(trail,.00001));
    q=front-h*depth*slope;
    wall=field(q,u);
  }
  float aa=1.-smoothstep(-px,px,d);
  float hit=1.-smoothstep(.0,px,wall);
  if(aa+hit==0.)return c;
  vec2 n=normalAt(q,u);
  float glint=dot(n,normalize(vec2(-.63+turn.x,-.84+turn.y)));
  float polish=pulse((glint-.77)/.206)+pulse((glint+.95)/.116)*.36;
  float edge=pulse((d+.0025)/.0037);
  float bevel=pulse((d+.007)/.007);
  float cut=pulse((d+.012)/.002);
  float stria=noise(vec2(q.x*9.+time*.93,q.y*722.));
  float brass=smoothstep(-.28,.36,p.x-.36*p.y);
  float flicker=noise(q*296.+.12*time);
  float sky=p.y+.32*p.x+.16*cos(.94*time)+turn.y+.12*turn.x;
  float sweep=pulse((sky-.12)/.031)+.52*pulse((sky+.29)/.104);
  float reflection=p.x-.47*p.y+.107*sin(p.y*5.+time*.78)-.36*turn.x;
  float flare=pulse((reflection-.18)/.121);
  float dusk=pulse((reflection+.23)/.087);
  float dust=pow(flicker,14.)*(.8+2.2*shine);
  float hair=pulse((d+.0055)/.0018);
  vec3 face=mix(vec3(.54,.041,.005),vec3(1.,.27,.029),brass)*(.32+.65*shine+stria*stria*.72);
  face*=1.-.79*dusk;
  face+=vec3(.03,.11,.74)*(.37*dusk+.32*pulse((sky+.06)/.068));
  face+=(gold*2.76+cream*.51)*flare+cream*(.02+.63*brass)*sweep;
  face*=.13+.8*film+.52*flicker*flicker+.42*stria*stria;
  face+=mix(gold,cream,brass)*dust*3.82;
  face+=mix(gold,cream,brass)*(edge*3.2+bevel*.21+cut*.17)*(.21+1.24*polish+.57*abs(glint));
  face+=gold*pulse((signal-.35)/.12)*smoothstep(.02,.42,-p.x)*pulse(p.y/.24)*(.8+3.*bevel);
  face+=blue*bevel*.68*max(.0,-glint)+cream*hair*polish*1.5;
  vec3 side=mix(vec3(.001,.004,.031),vec3(.087,.005,.001),smoothstep(-.72,.42,glint));
  float back=pulse((h-.96)/.03);
  float lip=pulse((h-.13)/.047);
  side+=mix(blue,ember,smoothstep(-.39,.54,glint))*(.025+.23*polish+.047*flicker+back*1.24+.48*lip);
  side+=cream*polish*(.042+back*.62)+blue*.34*pulse((h-.58)/.16)*sweep;
  vec3 base=mix(c,side,hit);
  return mix(base,face*(1.+shock*.52),aa);
}
void main(){
  vec2 p=(vec2(uv.x,1.-uv.y)-vec2(view.w,.5))*view.xy/view.z;
  float reach=(view.w<.7?.97:1.675)+.023*sin(time*.82);
  float wave=.88-1.76*phase+.16*p.y;
  float film=noise(gl_FragCoord.xy)*.71+noise(gl_FragCoord.xy+floor(19.*time)*vec2(17.,101.))*.29;
  float shock=pulse((p.x-wave)/.17);
  vec3 c=stream(p,reach,film);
  if(abs(p.x)<.72 && abs(p.y)<.68) {
    float v=noise(p*vec2(12.,473.)+time*1.6);
    float u=smoothstep(-.128,.128,p.x-wave+(v-.5)*.166);
    vec2 q=p+shock*vec2(.085*(v-.28),.012*(film-.5));
    c=metal(q,c,u,shock,film);
    float cloud=1.-smoothstep(.26,.651,length(p));
    c+=mix(blue,gold,smoothstep(-.094,.035,p.x-wave))*cloud*shock*(.031+pow(v,6.)*1.46);
  }
  float value=max(c.x,max(c.y,c.z));
  vec3 hue=c/max(value,.0001);
  hue=mix(hue,vec3(1.,.91,.78),.95*smoothstep(1.4,6.5,value));
  vec3 light=max(vec3(0.),sqrt((1.-exp(-value*1.7))*hue+.0036)-.06);
  color=vec4(light,1.);
}`;
