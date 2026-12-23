import { optics } from './wingbeat';

export const arrow = `#version 300 es
precision highp float;
uniform vec2 size, tip;
uniform float units, time, angle, bank, fold, land, flight, echo;
uniform sampler2D clouds;
in vec2 uv;
out vec4 pixels;
${optics}

// Shared corners keep the beak, wingtips, and the notch between the wings
// attached as the swift folds into the arrow and then the desktop pointer.
void segment(vec2 p, vec2 a, vec2 b, inout float d, inout float s){
  vec2 e=b-a, w=p-a;
  vec2 n=w-e*clamp(dot(w,e)/dot(e,e),0.,1.);
  d=min(d,dot(n,n));
  bvec3 side=bvec3(p.y>=a.y,p.y<b.y,e.x*w.y>e.y*w.x);
  if(all(side)||all(not(side)))s=-s;
}
float pointer(vec2 p){
  vec2 v[7];
  v[0]=vec2(0.);
  v[1]=mix(vec2(-484.,127.),vec2(-491.,88.),land);
  v[2]=mix(vec2(-343.,182.),vec2(-340.,216.),land);
  v[3]=mix(vec2(-498.,333.),vec2(-508.,343.),land);
  v[4]=mix(vec2(-463.,380.),vec2(-444.,442.),land);
  v[5]=mix(vec2(-244.,251.),vec2(-274.,318.),land);
  v[6]=mix(vec2(-183.,331.),vec2(-237.,538.),land);
  float d=dot(p,p), s=1.;
  if(fold<1.){
    float flap=sin(time*6.6)*18.;
    vec2 bird[7]=vec2[7](vec2(0.),vec2(-390.,-69.-flap),
      vec2(-169.,1.),vec2(-390.,106.+flap),vec2(-350.,102.+flap),
      vec2(-222.,81.),vec2(-111.,49.));
    vec2 joints[4]=vec2[4](vec2(-208.,-83.-flap),vec2(-172.,-42.),
      vec2(-167.,55.),vec2(-371.,105.+flap));
    vec2 a=v[0];
    for(int j=0;j<7;j++){
      int k=(j+1)%7;
      int parts=j<3?9:1;
      for(int i=1;i<=9;i++){
        if(i>parts)break;
        float t=float(i)/float(parts);
        vec2 wing=bird[k];
        if(j<3){
          wing=mix(mix(bird[j],joints[j],t),mix(joints[j],bird[k],t),t);
          if(j==0)wing.y+=10.*exp(-sq((t-.22)*12.));
        }
        vec2 b=mix(wing,mix(v[j],v[k],t),fold);
        segment(p,a,b,d,s);
        a=b;
      }
    }
  }else{
    for(int i=0,j=6;i<7;j=i,i++)segment(p,v[i],v[j],d,s);
  }
  return s*sqrt(d);
}
void main(){
  vec2 pos=vec2(uv.x,1.-uv.y)*size-tip;
  vec2 p=spin(-angle)*pos/units;
  p.y/=bank;
  if(p.x>96.||p.x< -620.||p.y< -139.||p.y>625.)discard;
  float aa=max(.65/units,.7);
  float d=pointer(p);
  float shutter=smoothstep(416.,515.,-p.x)*smoothstep(202.,295.,p.y)*(1.-land);
  float tailNoise = plume(vec2((p.x+time*790.)*.021,p.y*.65));
  float feather=aa+echo*21.+shutter*(17.+10.*tailNoise);
  float surface=1.-smoothstep(-feather,feather,d);
  surface*=1.-shutter*(.52+.26*tailNoise);
  float stroke=land*21.;
  float ink=(1.-smoothstep(stroke-aa,stroke+aa,d))*land;
  float shade=exp(-max(d,0.)*.089);
  float glint=exp(-sq((p.x+125.+105.*sin(time*3.6))*.009))*fold;
  float warmth=exp(-abs(d)*.095);
  float shine=fold*exp(-abs(p.y+p.x*.262)*.27)*glint;
  float fleck=hash(floor(p*.83+time*2.));
  vec3 face=mix(vec3(1.,.931,.831),vec3(1.,.985,.925),sat(.76+p.x*.001+p.y*-.001));
  face+=(.4*shine+.023*warmth+(.5-fleck)*.019);
  vec3 rim=mix(vec3(1.,.649,.34),vec3(1.,.896,.71),warmth);
  float spread=(1.-smoothstep(1.,63.,p.x))*sat(shade*(.083+.39*glint)+shine*.77 + .24*exp(-length(p)*.022))*(1.-land);
  vec4 halo=vec4(rim*spread,spread);
  float shadow=mix(.14,.28,land)*(1.-smoothstep(4.,60.,d));
  vec4 color = vec4(vec3(.05,.075,.108)*shadow,shadow);
  color=mix(color,vec4(.027,.048,.066,1.),ink);
  color=halo+(1.-halo.a)*color;
  color=mix(color,vec4(face,1.),surface);
  if(echo>0.)color*=echo;
  float transmittance=texture(clouds,uv).a;
  float occlusion=smoothstep(.22,.35,flight)*(1.-smoothstep(.60,.664,flight));
  pixels = color*mix(1.,transmittance,occlusion);
}`;
