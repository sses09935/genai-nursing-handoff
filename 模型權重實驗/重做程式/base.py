# 用實際部署的推論程式跑保留句，判定規則照 src/generation.rs
import json,subprocess,sys,re,time,os
from concurrent.futures import ThreadPoolExecutor
D=os.path.dirname(os.path.abspath(__file__))+'/'
BIN=os.environ.get('WBIN',os.path.normpath(D+'../../runtime/darwin-arm64/handoff-inference'))
M=os.environ.get('WMODEL',os.path.expanduser('~/Library/Application Support/GenAI-Handoff/models/phi4-mini'))
I='逐字引用校對。原句已有標點時，請逐字原樣輸出。只允許補標點或空白。保留口語、第一人稱、助詞、否定詞、每個數字及原書寫方式。不改寫、不做數字轉換。保留原來的繁體字，禁止繁簡轉換。只輸出原來這一行，不加引號或評語。'
strip=lambda s:''.join(c for c in s if not c.isspace() and c not in '，。；、')
def layout(a,b):
    a,b=a.strip().replace('；','。'),b.strip().replace('；','。')
    if a==b: return True
    for m in re.finditer('，',b):
        p,t=b[:m.start()],b[m.end():]
        if a.startswith(p) and (p in('今天','現在','昨天','本班','上午','下午') or p.endswith('的時候')) and a[len(p):].lstrip()==t.lstrip() and t.lstrip()[:1].isalpha(): return True
    return False
def one(x):
    kind,s=x; t=time.time()
    r=subprocess.run([BIN,M],input=f'<|system|>{I}<|end|><|user|>{s}<|end|><|assistant|>',capture_output=True,text=True,timeout=300)
    if r.returncode: return dict(kind=kind,src=s,err=r.stderr[-200:])
    o=json.loads(r.stdout); out=o['text'].strip()
    v='通過' if strip(s)==strip(out) and layout(s,out) else ('只差標點，仍擋下' if strip(s)==strip(out) else '改字')
    return dict(kind=kind,src=s,out=out,verdict=v,sec=round(time.time()-t,1),tokens=[o['input_tokens'],o['output_tokens']])
if __name__=='__main__':
    data=json.load(open(D+sys.argv[1],encoding='utf-8')); items=[(k,s) for k,v in data.items() for s in v]
    out=open(D+sys.argv[2],'w',encoding='utf-8')
    with ThreadPoolExecutor(2) as ex:
        for r in ex.map(one,items): out.write(json.dumps(r,ensure_ascii=False)+'\n'); out.flush()
