# 封閉解：每個「半個字」的位置要往正確詞元推一段，其他位置要保持不動，再加上改動越小越好。
import sys,os,json,time,numpy as np
D=os.path.dirname(os.path.abspath(__file__))+'/'; sys.path.insert(0,D); from fit import *
def emb(cols): return phi.tensor('token_embd.weight',[int(c) for c in cols])*G
class Data:
    def __init__(s,n):
        d=load(n); s.name=n; s.__dict__.update(d); s.f=np.isin(s.y,FR); s.gap,s.top=headroom(d); s.c=scale(s.x); s.S=json.load(open(D+f'act_{n}.json',encoding='utf-8'))
        s.punct=np.array([raw[int(t)].decode('utf-8','replace').strip() in ('','，','。','；','、','<|end|>') or int(t)==200020 for t in s.y])
def after(d,W):
    x=d.x+d.a@W.T; out=[]; r=len(d.y); g=np.empty(r); t=np.empty(r,int)
    for k in range(0,r,1500):
        L=phi.logits(x[k:k+1500]); m=np.arange(len(L)); c=L[m,d.y[k:k+1500]]; L[m,d.y[k:k+1500]]=-1e9; tt=L.argmax(-1); g[k:k+1500]=c-L[m,tt]; t[k:k+1500]=tt
    return g,t
def report(d,g):
    bad=lambda q:set(d.i[(q<0)&~d.punct].tolist()); b0,b1=bad(d.gap),bad(g)
    return dict(名=d.name,句=len(d.S),原錯=len(b0),後錯=len(b1),修好=len(b0-b1),弄壞=len(b1-b0),半字原錯=int(((d.gap<0)&d.f).sum()),半字後錯=int(((g<0)&d.f).sum()),其他原錯=int(((d.gap<0)&~d.f&~d.punct).sum()),其他後錯=int(((g<0)&~d.f&~d.punct).sum()),標點翻轉=int(((d.gap>=0)&(g<0)&d.punct).sum()),最低1=round(float(np.percentile(g[~d.punct],1)),2),原最低1=round(float(np.percentile(d.gap[~d.punct],1)),2))
