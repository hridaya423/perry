"""Zoom in on each point real/synthetic-deepseek-1214.json gave and ask the model if it is the right control.

confirm_bench.py FOLDER KEYFILE, where FOLDER holds real/safe and testset with their manifests.
"""
import json,base64,http.client,io,time,statistics as st,re,sys
from pathlib import Path
from PIL import Image,ImageDraw
K=open(sys.argv[2]).read().strip(); M='accounts/fireworks/routers/deepseek-v4p1-flash-1214-ultrafast'
S=Path(sys.argv[1]); link=http.client.HTTPSConnection('eu.api.fireworks.ai',timeout=30); T=[]
res={}
for d,f in((S/'real/safe','real'),(S/'testset','synthetic')):
    m={(c['image'],c['request']):c for c in json.loads((d/'manifest.json').read_text())}
    for r in json.load(open(Path(__file__).parent/'results'/f'{f}-deepseek-1214.json'))['rows']:
        xy=re.search(r'"x":\s*([\d.]+)\D+?([\d.]+)',r['answer'])
        if not xy: continue
        c=m[r['image'],r['request']]; im=Image.open(d/r['image']).convert('RGB'); w,h=im.size; x,y=float(xy[1])*w/1000,float(xy[2])*h/1000
        k=h/768; R=110*k; box=(int(x-R),int(y-R),int(x+R),int(y+R)); cr=im.crop(box).resize((660,660),Image.LANCZOS)
        ImageDraw.Draw(cr).ellipse((300,300,360,360),outline=(255,0,255),width=4)
        b=io.BytesIO(); cr.save(b,'JPEG',quality=88)
        q=f'The pink circle marks one control in this zoomed-in part of a Mac screen. Someone asked for: "{r["request"]}". First name what is inside the circle in a few words, then say MATCH if it is exactly what they asked for, or NO if it is something else or empty space. Format: name | MATCH or name | NO'
        t=time.perf_counter(); link.request('POST','/inference/v1/chat/completions',json.dumps({'model':M,'temperature':0,'max_tokens':40,'reasoning_effort':'none','messages':[{'role':'user','content':[{'type':'image_url','image_url':{'url':'data:image/jpeg;base64,'+base64.b64encode(b.getvalue()).decode()}},{'type':'text','text':q}]}]}),{'Authorization':'Bearer '+K,'Content-Type':'application/json','User-Agent':'bench'})
        a=json.loads(link.getresponse().read())['choices'][0]['message']['content'].strip(); T.append((time.perf_counter()-t)*1000)
        yes=a.upper().endswith('MATCH'); res.setdefault((r['verdict'],yes),[]).append((r['request'],a))
for k,v in res.items(): print(k,len(v), v if k[0]!='hit' or not k[1] else '')
print('ms',round(st.median(T)))
