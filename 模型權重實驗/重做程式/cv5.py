import sys,os; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from cv4 import *
S=json.load(open(D+'act_train.json',encoding='utf-8')); nat=json.load(open(D+'corpus.json',encoding='utf-8'))['train']; import corpus_kind as ck
kind=np.array([ck.kind(s,i,len(nat)) for i,s in enumerate(S)])
def show(tag,g,detail=False):
    for k in ('文件','病況','字列'):
        b0={int(i) for i in ids[(gap<0)&~pn] if kind[i]==k}; b1={int(i) for i in ids[(g<0)&~pn] if kind[i]==k}; print('  ',tag,k,'句數',int((kind==k).sum()),'錯',len(b0),'→',len(b1),'修',len(b0-b1),'壞',len(b1-b0))
        if detail:
            for i in sorted(b1-b0):
                p=np.where((ids==i)&(g<0)&~pn)[0][0]; pre=raw[int(z['q'][p])] if z['q'][p]>=0 else b''; print('      壞',round(float(gap[p]),2),'→',round(float(g[p]),2),(pre+raw[int(y[p])]).decode('utf-8','replace')[-3:],'半字' if f[p] else '整字','｜',S[i][:34])
for lam,ss in ((.01,(10,14,18,24)),(.003,(8,12,16))):
    R=run2(f'加料 λ{lam}',lam,ss)
    for s in ss: show(f'λ{lam}×{s}',R[s],s in(14,12))
