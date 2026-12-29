"""十床漏項比對。用法：ten.py C 或 ten.py B。用交件版教學站起草十床，存下首次原稿，再用程式比對每床九項必要事實。"""
import os,sys,json,re,time; os.environ.setdefault('PORT','18980'); sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from probe import *
import probe
mode=sys.argv[1]; CASES={x['id']:x for x in json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)),'../../../../GenAI護理交接班系統_十個合成評估案例.json'),encoding='utf-8'))['cases']}
_h=call('GET','/admin/login')[1]; _m=re.search(r'data-demo-user="([^"]+)" data-demo-pass="([^"]+)"',_h); A=call('POST','/admin/api/login',{'role':'admin','username':_m[1],'password':html.unescape(_m[2])})[2]; n=lambda s: re.sub(r'\s+','',s); out={}
for i in range(1,11):
    b=f'EVAL-{i:02d}'; c=st()['cases'][b]
    if c['phase']!='prepare' or c.get('draft'): r=call('POST','/admin/api/reset',{'mode':'handoff-and-timer','scope':'bed','id':b,'revisions':{b:st()['revisions'][b]},'confirm':b},A); assert r[0]==200,r
    t=time.time(); r=act(b,{'C':'generate','B':'model'}[mode],confirmed=True); assert r[0] in (200,202),(b,r)
    while True:
        c=st()['cases'][b]
        if c['phase']=='review' and c.get('draft'): break
        if c['phase'] not in ('prepare','generating','review') or time.time()-t>90: print(b,'停在',c['phase'],r); break
        time.sleep(.4)
    d=(c.get('initialGeneratedDraft') or {}).get('text') or c['draft']; k=CASES[b]; miss=[q['fact'] for q in k['required'] if n(q['fact']) not in n(d)]
    out[b]={'bed':k['bed'],'group':k['group'],'draft':d,'missing':miss,'required':len(k['required']),'seconds':round(time.time()-t,1),'engine':{x:v for x,v in (c.get('initialGeneratedDraft') or {}).items() if x!='text'}}; print(b,k['bed'],k['group'],'漏',len(miss),'／',len(k['required']),out[b]['seconds'],'秒',json.dumps(out[b]['engine'],ensure_ascii=False)[:160],flush=True)
json.dump(out,open(f'十床_{mode}.json','w',encoding='utf-8'),ensure_ascii=False,indent=1)
