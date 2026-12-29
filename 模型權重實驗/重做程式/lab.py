# 有前段快取的逐層計算，可調整每個注意力頭。系統提示只算一次。
import sys,json,time,numpy as np; sys.path.insert(0,__import__('os').path.dirname(__import__('os').path.abspath(__file__)))
import tok,phi
from phi import tensor,rms,rope,W,DH,FF,LAY
from base import I
PRE=tok.enc(f'<|system|>{I}<|end|><|user|>')
class Lab:
    def __init__(s): s.cache={}; s.w={}
    def T(s,n): return tensor(n)
    def prefix(s):
        if 'pk' in s.cache: return
        x=tensor('token_embd.weight',PRE); m=len(PRE); pos=np.arange(m,dtype=np.float32); pk=[]; pv=[]
        for l in range(LAY):
            n=lambda k:f'blk.{l}.{k}.weight'; z=rms(x,tensor(n('attn_norm')))@tensor(n('attn_qkv')).T
            q=rope(z[:,:W].reshape(m,24,DH).transpose(1,0,2),pos); k=rope(z[:,W:W+1024].reshape(m,8,DH).transpose(1,0,2),pos); v=z[:,W+1024:].reshape(m,8,DH).transpose(1,0,2).copy(); pk.append(k.copy()); pv.append(v)
            a=q@np.repeat(k,3,0).transpose(0,2,1)/np.sqrt(DH); a+=np.triu(np.full((m,m),-np.inf,np.float32),1); a-=a.max(-1,keepdims=True); p=np.exp(a); p/=p.sum(-1,keepdims=True)
            x=x+(p@np.repeat(v,3,0)).transpose(1,0,2).reshape(m,W)@tensor(n('attn_output')).T
            z=rms(x,tensor(n('ffn_norm')))@tensor(n('ffn_up')).T; g=z[:,:FF]; g=g/(1+np.exp(-np.clip(g,-60,60))); x=x+(g*z[:,FF:])@tensor(n('ffn_down')).T
        s.cache['pk'],s.cache['pv']=pk,pv
def setup(sents):
    B=[]
    for t in sents:
        u=tok.enc(t+'<|end|><|assistant|>'); y=tok.enc(t)+[200020]; assert u[:len(y)-1]==y[:-1]; B.append((u+y[:-1],len(u),y))
    return B
class Knob:
    """每頭的倍率：q 是注意力銳利度，o 是寫回的強度。1 代表不改。"""
    def __init__(s): s.q=np.ones((LAY,24),np.float32); s.o=np.ones((LAY,24),np.float32)
def forward(lab,B,knob=None,start=0,x0=None,save=None,stats=None):
    lab.prefix(); pk,pv=lab.cache['pk'],lab.cache['pv']; P=len(PRE); lens=[len(b[0]) for b in B]; cut=np.cumsum([0]+lens)
    if x0 is None:
        flat=[t for b in B for t in b[0]]; uq=sorted(set(flat)); ix={t:i for i,t in enumerate(uq)}; x=tensor('token_embd.weight',uq)[[ix[t] for t in flat]]
    else: x=x0.copy()
    for l in range(start,LAY):
        if save is not None and l in save: save[l]=x.copy()
        n=lambda k:f'blk.{l}.{k}.weight'; q3=rms(x,tensor(n('attn_norm')))@tensor(n('attn_qkv')).T; at=np.empty_like(x); O=tensor(n('attn_output'))
        for i,(ids,ul,y) in enumerate(B):
            a,b=cut[i],cut[i+1]; m=b-a; z=q3[a:b]; pos=np.arange(P,P+m,dtype=np.float32)
            q=rope(z[:,:W].reshape(m,24,DH).transpose(1,0,2),pos); k=np.concatenate([pk[l],rope(z[:,W:W+1024].reshape(m,8,DH).transpose(1,0,2),pos)],1); v=np.concatenate([pv[l],z[:,W+1024:].reshape(m,8,DH).transpose(1,0,2)],1)
            if knob is not None: q=q*knob.q[l][:,None,None]
            s=q@np.repeat(k,3,0).transpose(0,2,1)/np.sqrt(DH); s[:,:,P:]+=np.triu(np.full((m,m),-np.inf,np.float32),1); s-=s.max(-1,keepdims=True); p=np.exp(s); p/=p.sum(-1,keepdims=True); o=p@np.repeat(v,3,0)
            if stats is not None:
                j=np.arange(len(y)); src=P+j; out=ul-1+j; stats[l]+=p[:,out,np.minimum(src,P+ul-2)].sum(1); 
            if knob is not None: o=o*knob.o[l][:,None,None]
            at[a:b]=o.transpose(1,0,2).reshape(m,W)
        x=x+at@O.T; h=rms(x,tensor(n('ffn_norm'))); gu=tensor(n('ffn_up')); dn=tensor(n('ffn_down')); y2=np.empty_like(x)
        for a in range(0,len(x),4096):
            z=h[a:a+4096]@gu.T; g=z[:,:FF]; g=g/(1+np.exp(-np.clip(g,-60,60))); y2[a:a+4096]=(g*z[:,FF:])@dn.T
        x=x+y2
    return x,cut
def score(x,cut,B,verbose=False,sents=None):
    idx=[cut[i]+ul-1+j for i,(ids,ul,y) in enumerate(B) for j in range(len(y))]; L=phi.logits(x[idx]); k=0; bad=0; res=[]; gaps=[]
    for i,(ids,ul,y) in enumerate(B):
        l=L[k:k+len(y)]; k+=len(y); t=np.array(y); c=l[np.arange(len(y)),t]; l2=l.copy(); l2[np.arange(len(y)),t]=-1e9; top=l2.argmax(-1); gap=c-l2.max(-1); gaps.append(gap)
        miss=[(int(j),tok.raw(int(t[j])).hex(),tok.raw(int(top[j])).hex(),round(float(gap[j]),2)) for j in np.where(gap<0)[0]]; res.append(miss); bad+=bool(miss)
        if verbose and miss: print('  ',sents[i] if sents else i,miss[:4])
    g=np.concatenate(gaps); return dict(bad=bad,n=len(B),low=[round(float(v),2) for v in np.sort(g)[:12]],p1=round(float(np.percentile(g,1)),2),miss=res)
