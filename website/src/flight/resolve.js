export const resolve = `#version 300 es
precision highp float;
uniform sampler2D clouds;
uniform vec2 pixel, sunUV;
uniform float flight, velocity, night, aspect;
in vec2 uv;
out vec4 pixels;
float grain(vec2 p){
  vec3 q=fract(p.xyx*vec3(.1031,.103,.0973));
  q+=dot(q,q.yzx+33.33);
  return fract((q.x+q.y)*q.z);
}

// Filter integration noise at the cloud boundary without blurring the sky.
vec3 sampleSky(vec2 p,float seed,float dive){
  vec3 base=texture(clouds,p).rgb;
  if(flight < .03 && p.y>.36) return base;
  float speed=(1.-smoothstep(.0,.27,flight))*(1.-night);
  float edge=(1.-smoothstep(.015,.22,p.y))*(1.-smoothstep(-.03,.42,p.x));
  if(speed*edge>.061){
    vec3 film=vec3(0.);
    for(int j=0;j<12;j++){
      float t=(float(j)+seed)/12.;
      vec2 sweep=vec2(1.,-.29*aspect)*.114*edge*speed;
      film+=texture(clouds,p+sweep*(t-.33)).rgb;
    }
    vec3 filtered=(texture(clouds,p+pixel*.74).rgb+texture(clouds,p-pixel*.74).rgb+base)*.33333;
    return mix(filtered,film/12.,smoothstep(.06,.45,edge*speed));
  }
  vec2 off=pixel*.69;
  vec3 near=texture(clouds,p+off).rgb+texture(clouds,p-off).rgb+
    texture(clouds,p+vec2(-off.x,off.y)).rgb+texture(clouds,p+vec2(off.x,-off.y)).rgb;
  vec3 sky=base*.31+near*.1725;
  vec2 radial=p-vec2(.47,.43);
  float blur=(.013+.042*velocity)*dive*smoothstep(.33,.68,length(radial));
  if(blur>.001){
    for(int j=0;j<7;j++)sky+=texture(clouds,p-radial*blur*(float(j)+seed)*.32).rgb;
    sky*=.125;
  }
  return sky;
}

void main(){
  float seed=grain(gl_FragCoord.xy);
  float dive=smoothstep(.13,.39,flight)*(1.-smoothstep(.58,.74,flight));
  float under=smoothstep(.622,.827,flight);
  float approach=smoothstep(.18,.49,flight);
  vec3 sky=sampleSky(uv,seed,dive);
  float bright=smoothstep(.51,.995,sky.r);
  sky+=vec3(.06,-.014,-.073)*bright;
  sky=mix(sky,vec3(.0,.159,.31)+sky*vec3(.28,.56,.61),.62*dive*(1.-bright));

  // Integrate the lit cloud rims towards the solar vanishing point.
  vec2 solar=(sunUV-uv)*vec2(aspect,1.);
  float d=length(solar);
  if(approach>.001 && d<1.75) {
    float rays=0., weight=0., breaks=0.;
    for(int i=0;i<22;i++){
      float t=(float(i)+seed)*.043;
      vec2 pos=mix(uv,sunUV,t);
      float edge=texture(clouds,pos).r;
      float w=1.-t;
      breaks+=smoothstep(.51,.896,edge)*smoothstep(.0,.23,t)*(1.-smoothstep(.62,.94,t));
      rays+=w*smoothstep(.42,.98,edge);
      weight+=w;
    }
    float beams=rays/weight;
    float scatter = (1.14*beams*beams+.035)*exp(-d*1.66);
    float flare = .31*exp(-d*5.6)+.56*exp(-d*17.);
    float shafts=smoothstep(.084,.92,breaks/11.)*(1.-bright);
    scatter+=shafts*(.53+under*.69)*exp(-d*1.9);
    sky+=approach*(scatter+flare)*vec3(1.,.726,.399);
  }
  float fog=smoothstep(.566,.678,flight)*(1.-smoothstep(.697,.813,flight));
  sky=mix(sky,vec3(.93,.957,.997),fog*(.28+.47*(1.-sky.r)));
  vec3 below=mix(sky*vec3(.97,1.,1.04)+vec3(.069,.082,.152),vec3(1.,.976,.952),.168);
  sky=mix(sky,below,under);
  float top=aspect<1.?.117:.087*smoothstep(1.813,2.62,aspect);
  float alpha=1.-under*(1.-smoothstep(.633+top,.921+top*.43,uv.y+.088*(sky.r-.5)));
  sky+=(seed-.5)*.011;
  pixels=vec4(clamp(sky,0.,1.)*alpha,alpha);
}`;
