import { flowMap } from './vapour';

// Local units follow the 1786 × 516 wingbeat study. The moving medium and
// five pressure fronts are evaluated in the swift's frame of reference.
export const optics = `
float sat(float x){return clamp(x,0.,1.);}
float sq(float x){return x*x;}
float hash(vec2 p){
  vec3 q=fract(p.xyx*vec3(.1031,.103,.0973));
  q+=dot(q,q.yzx+33.33);
  return fract((q.x+q.y)*q.z);
}
float plume(vec2 p){
  vec2 cell=floor(p);
  vec2 f=fract(p);
  f=f*f*(3.-2.*f);
  return mix(mix(hash(cell),hash(cell+vec2(1,0)),f.x),
             mix(hash(cell+vec2(0,1)),hash(cell+1.),f.x),f.y);
}
mat2 spin(float a){float c=cos(a),s=sin(a);return mat2(c,s,-s,c);}
float swift(vec2 p,float beat){
  float x=p.x/390.;
  float aft=1.-sat(x);
  float tilt=sin(beat)*.136;
  // Wings flex about the shoulder, leaving the beak registered with the wake.
  p.y+=18.*sin(beat-.4)*aft*aft;
  float top=185.+60.*pow(sat(x*1.28),2.41) - tilt*90.*aft;
  float beak=245.-4.*sin(3.14159*sat((x-.78)*4.55))+9.*sq(sat((x-.78)*4.55));
  top=mix(top,beak,smoothstep(.75,.817,x));
  float bottom=360.-106.*pow(sat(x),1.67)+tilt*110.*aft;
  float span= p.y<255. ? 70.+tilt*90. : 105.+tilt*110.;
  float gap=221.*(1.-pow(abs(p.y-255.)/span,1.91));
  return max(max(top-p.y,p.y-bottom),max(.4*(gap-p.x),max(-p.x,p.x-390.)));
}
`;

export const wingbeat = `#version 300 es
precision highp float;
uniform vec2 size, anchor;
uniform sampler2D current;
${flowMap}
uniform float units, time, flight, entry, stir;
uniform vec3 impulse;
in vec2 uv;
out vec4 pixels;
${optics}

float wave(vec2 p, float index, float t, float fluff, float dust){
  float k=index*.25;
  float beat=t*6.6-index*.89;
  float x=600.+index*171. + sin(beat)*13. + sin(beat*1.8+1.)*2.;
  float y=255.+k*5.5+sin(beat-.55)*5.7;
  float height=83.+sin(beat+.3)*8.+k*6.5;
  float v=(p.y-y)/height;
  float edge=abs(v);
  float shape=pow(edge,1.37-.34*k);
  float bow=x-(156.-k*47.)*shape;
  float curve=bow-p.x;
  float lengthwise=92.-54.*pow(edge,1.4);
  float erosion=21.*(fluff-.5)+13.*(dust-.5);
  float width=lengthwise+sin(beat)*5.5;
  float a=smoothstep(-15.,23.,curve+erosion);
  float b=1.-smoothstep(width-33.,width+34.,curve+erosion);
  float body=a*b*(1.-smoothstep(.75,1.09,edge+(fluff-.5)*.23));
  float veil=exp(-sq((curve-42.)/77.)-sq(edge*.97));
  return body*(.85+.239*dust)+.137*veil;
}

void main(){
  vec2 screen=vec2(uv.x,1.-uv.y)*size;
  vec2 p=(screen-anchor)/units+vec2(1730.,80.);
  float swept=smoothstep(.01,.258,flight);
  p+=vec2(1540.*swept,570.*swept);
  if(p.x < -95. || p.x>1500. || p.y < -10. || p.y>535.)discard;
  float tail=1.-sat(p.x/1480.);
  vec4 flow=texture(current,cell(p));
  vec2 bend=velocity(flow);
  p.xy-=bend*vec2(.052,.066);
  p.y-=sin(p.x*.006+time*4.1)*tail*9.+stir*tail*tail*38.;
  vec2 gust=(screen-impulse.xy)/units;
  p.y-=impulse.z*gust.y*exp(-dot(gust,gust)/61100.)*.75;
  float beat=time*6.6;
  float shear=p.x + time*(683.+30.*sin(p.y*.04));
  float filament=plume(vec2(shear*.015,p.y*.86));
  float vapor=plume(vec2((p.x+time*357.)*.066,p.y*.31));
  float grain=hash(floor(vec2(p.x+time*410.,p.y)*.89));
  float dust=mix(grain,filament,.43);
  float strength=0.;
  for(int i=0;i<5;i++){
    float id=float(i);
    float dx=abs(p.x-(505.+171.*id));
    if(dx<222.)strength+=wave(p,id,time,vapor,dust);
  }
  vec2 wing=p-vec2(9.*sin(beat*.5),3.8*sin(beat));
  float dist=swift(wing,beat);
  float bird=1.-smoothstep(-.85,.90,dist);
  float glow=.082*exp(-max(0.,dist)*.088);
  float smoke=flow.b*(.148+.17*filament+.105*grain);
  float opacity=sat((.89+grain*.23)*strength+glow+smoke);
  vec3 color=mix(vec3(1.,.737,.47),vec3(1.,.937,.824),sat(opacity*1.3));
  float alpha=max(opacity,bird);
  color=mix(color,vec3(1.,.957,.876),bird);
  alpha*=smoothstep(0.,.16,entry)*(1.-smoothstep(.105,.23,flight));
  pixels=vec4(color*alpha,alpha);
}`;

// Each instance is a moving filament. Its launch height, crosswind, shutter
// length and dissipation are independent, so the wake never scrolls as a tile.
export const streakVertex = `#version 300 es
precision highp float;
uniform vec2 size, anchor;
uniform sampler2D current;
${flowMap}
uniform float units, time, flight, entry, stir;
out vec2 edge;
out vec4 tint;
float rand(float n){return fract(sin(n)*43758.547);}
void main(){
  float id=float(gl_InstanceID)+1.;
  float a=rand(id*41.87), b=rand(id*7.97), c=rand(id*3.501), e=rand(id*.955);
  float age=fract(c+time*(.545+.61*b));
  float altitude=a*2.-1.;
  float sweep=smoothstep(.01,.26,flight);
  float reach=max(1875.,anchor.x/units-315.);
  float dx=age*(reach+sweep*500.);
  float x= -104.-dx-111.*abs(altitude) - 780.*sweep;
  float y=179.+altitude*(182.+age*64.) + sin(altitude*14.+time*3.)*5.;
  y+=age*age*(sin(age*5.+time*3.2+altitude*2.)*21.+stir*31.) - 620.*sweep;
  float shutter=(22.+522.*e)*(.68+.38*b)*reach/1875.;
  float side=float(gl_VertexID&1)*2.-1.;
  float along=float(gl_VertexID/2);
  float radius=(1.09+1.14*pow(b,3.));
  vec2 p=vec2(x-shutter*along,y+side*max(radius,.76/units)+along*age*(-1.+1.8*c));
  vec2 curl=velocity(texture(current,cell(p+vec2(1730.,80.))));
  p+=curl*vec2(.042,.061)*smoothstep(.0,.1,age);
  float taper=smoothstep(.0,.13,age)*(1.-smoothstep(.81,1.,abs(altitude)));
  float amp=(.097+.39*pow(e,3.))*taper*(1.-sweep)*smoothstep(0.,.15,entry);
  edge=vec2(along,side);
  tint=vec4(mix(vec3(1.,.739,.512),vec3(1.,.968,.895),b),amp);
  gl_Position=vec4(((anchor+p*units)/size-.5)*vec2(2.,-2.),0.,1.);
}`;

export const streakFragment = `#version 300 es
precision highp float;
in vec2 edge;
in vec4 tint;
out vec4 pixels;
void main(){
  vec2 seed=gl_FragCoord.xy*vec2(.63,1.8)+vec2(edge.x*34.,0.);
  float grit=fract(52.9829*fract(dot(floor(seed),vec2(.06711056,.00583715))));
  float a=tint.a*(.42+1.12*grit)*(1.-abs(edge.y))*smoothstep(0.,.23,edge.x)*(1.-smoothstep(.31,1.,edge.x));
  pixels=vec4(tint.rgb*a,a);
}`;
