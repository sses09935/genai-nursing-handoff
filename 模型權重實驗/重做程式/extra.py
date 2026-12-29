# 追加語料：ICD-10 中文病名造句與隨機字列，邊算邊累積，不存整份活化值。保留句與開發句的片段一律排除。
import sys,os; D0=os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0,D0)
import csv,json,random,re,time,numpy as np
from pathlib import Path
import collect,lab
from solve import *
DATA=Path(os.environ['ICD10_DIR'])  # 放健保署 ICD-10-CM 2023 年版中文檔 cm2023.csv 的資料夾
rows=list(csv.reader((DATA/'cm2023.csv').open(encoding='utf-8-sig',newline=''))); names=set()
for r in rows[1:]:
    for x in r:
        if re.search(r'[\u4e00-\u9fff]{3,}',x):
            for part in re.split(r'[，,（）()、；;：: ]',x):
                if 3<=len(part)<=11 and re.fullmatch(r'[\u4e00-\u9fff]+',part): names.add(part)
held=[s for v in json.load(open(D+'heldout.json',encoding='utf-8')).values() for s in v]; dv=json.load(open(D+'dev.json',encoding='utf-8')); dev=[s for v in (dv.values() if isinstance(dv,dict) else [dv]) for s in v]
h2=[s for v in json.load(open(D+'heldout2.json',encoding='utf-8')).values() for s in v]
core=lambda s:re.sub(r'[^\u4e00-\u9fff]','',s); ban=set()
for s in held+dev+h2:
    c=core(s); ban|={c[i:i+5] for i in range(max(1,len(c)-4))}
names=sorted(n for n in names if not any(n[i:i+5] in ban for i in range(max(1,len(n)-4)))); rng=random.Random(515); print('病名片段',len(names))
F=['過去有{a}，本班未再發作。','病人自述曾因{a}住院。','{a}處已換藥，無{b}。','家屬詢問{a}與{b}的差別。','今早{a}較昨日改善，仍有{b}。','目前追蹤{a}，沒有新的不適。','入院時{a}，現已緩解。','活動後{a}加重，休息後好轉。','{a}，{b}，已告知下一班。','夜間因{a}醒來一次。','口腔與{a}照護已完成，病人可配合。','與病人說明{a}，表示了解。']
sent=[rng.choice(F).format(a=rng.choice(names),b=rng.choice(names)) for _ in range(1300)]; sent=[s for s in dict.fromkeys(sent) if not any(core(s)[i:i+5] in ban for i in range(max(1,len(core(s))-4)))]
dense,_=collect.dense(700,99,12); ALL=sent+dense; rng.shuffle(ALL); print('造句',len(sent),'字列',len(dense),sent[:4],flush=True)
if '--count' in sys.argv: sys.exit()
Dual=np.load(D+'dual.npy'); ix=np.full(V,-1); ix[FR]=np.arange(len(FR)); G0=np.zeros((FF:=8192,FF),np.float32); R0=np.zeros((FF,len(FR)),np.float32); n=nf=0; t0=time.time()
for s0 in range(0,len(ALL),240):
    x,A,y,i,q=collect.fwd(lab.setup(ALL[s0:s0+240]),keep=(31,)); a=A[31].astype(np.float32); f=np.isin(y,FR); c=scale(x); G0+=a.T@a; Y=np.zeros((len(y),len(FR)),np.float32); Y[np.where(f)[0],ix[y[f]]]=1/c[f]; R0+=a.T@Y; n+=len(y); nf+=int(f.sum()); print('追加',s0+240,n,nf,round(time.time()-t0),'秒',flush=True); np.savez(D+'extra.npz',G=G0,R=R0,n=n,nf=nf)
print('完成',n,nf)
