# 收集每個輸出位置在最後一層前饋的輸入活化 a、最後的隱藏狀態 x 與正確詞元。
import sys,json,time,random,numpy as np,os
D=os.path.dirname(os.path.abspath(__file__))+'/'; sys.path.insert(0,D)
import tok,phi,lab
from phi import tensor,rms,rope,W,DH,FF,LAY
def dense(n,seed,size=14):
    ch=[]
    for hi in range(0xA4,0xC7):
        for lo in list(range(0x40,0x7F))+list(range(0xA1,0xFF)):
            try: c=bytes([hi,lo]).decode('big5')
            except Exception: continue
            if '\u4e00'<=c<='\u9fff' and len(tok.enc(c))>1: ch.append(c)
    r=random.Random(seed); return [''.join(r.sample(ch,size))+'。' for _ in range(n)],len(ch)
def fwd(B,keep=(30,31)):
    L=lab.Lab(); L.prefix(); pk,pv=L.cache['pk'],L.cache['pv']; P=len(lab.PRE); lens=[len(b[0]) for b in B]; cut=np.cumsum([0]+lens)
    flat=[t for b in B for t in b[0]]; uq=sorted(set(flat)); ix={t:i for i,t in enumerate(uq)}; x=tensor('token_embd.weight',uq)[[ix[t] for t in flat]]
    idx=np.array([cut[i]+ul-1+j for i,(ids,ul,y) in enumerate(B) for j in range(len(y))]); A={}; t0=time.time()
    for l in range(LAY):
        n=lambda k:f'blk.{l}.{k}.weight'; q3=rms(x,tensor(n('attn_norm')))@tensor(n('attn_qkv')).T; at=np.empty_like(x); O=tensor(n('attn_output'))
        for i,(ids,ul,y) in enumerate(B):
            a,b=cut[i],cut[i+1]; m=b-a; z=q3[a:b]; pos=np.arange(P,P+m,dtype=np.float32)
            q=rope(z[:,:W].reshape(m,24,DH).transpose(1,0,2),pos); k=np.concatenate([pk[l],rope(z[:,W:W+1024].reshape(m,8,DH).transpose(1,0,2),pos)],1); v=np.concatenate([pv[l],z[:,W+1024:].reshape(m,8,DH).transpose(1,0,2)],1)
            s=q@np.repeat(k,3,0).transpose(0,2,1)/np.sqrt(DH); s[:,:,P:]+=np.triu(np.full((m,m),-np.inf,np.float32),1); s-=s.max(-1,keepdims=True); p=np.exp(s); p/=p.sum(-1,keepdims=True); at[a:b]=(p@np.repeat(v,3,0)).transpose(1,0,2).reshape(m,W)
        del q3; x=x+at@O.T; del at; h=rms(x,tensor(n('ffn_norm'))); gu=tensor(n('ffn_up')); dn=tensor(n('ffn_down')); y2=np.empty_like(x)
        if l in keep: A[l]=np.empty((len(idx),FF),np.float16)
        for a in range(0,len(x),4096):
            z=h[a:a+4096]@gu.T; g=z[:,:FF]; g=g/(1+np.exp(-np.clip(g,-60,60))); g=g*z[:,FF:]; y2[a:a+4096]=g@dn.T
            if l in keep:
                w=np.where((idx>=a)&(idx<a+4096))[0]; A[l][w]=g[idx[w]-a]
        x=x+y2; del gu,dn,y2
        if l%8==7: print(' 層',l,round(time.time()-t0),'秒',flush=True)
    return x[idx].astype(np.float32),A,np.concatenate([np.array(b[2]) for b in B]),np.concatenate([[i]*len(b[2]) for i,b in enumerate(B)]),np.concatenate([np.array([-1]+b[2][:-1]) for b in B])
if __name__=='__main__':
    C=json.load(open(D+'corpus.json',encoding='utf-8')); d1,n=dense(160,11); d2,_=dense(20,12); print('被切開的常用字',n)
    dv=json.load(open(D+'dev.json',encoding='utf-8')); dev=[s for v in (dv.values() if isinstance(dv,dict) else [dv]) for s in v]
    sets=dict(train=C['train']+d1,dev=dev,dev2=C['dev2']+d2); only=sys.argv[1:] or list(sets)
    for name in only:
        S=sets[name]; X=[];Y=[];I=[];Q=[];A30=[];A31=[]
        for s0 in range(0,len(S),310):
            part=S[s0:s0+310]; x,A,y,i,q=fwd(lab.setup(part)); X.append(x);Y.append(y);I.append(i+s0);Q.append(q);A30.append(A[30]);A31.append(A[31]); print(name,s0+len(part),flush=True)
        np.savez(D+f'act_{name}.npz',x=np.concatenate(X),y=np.concatenate(Y),i=np.concatenate(I),q=np.concatenate(Q),a30=np.concatenate(A30),a31=np.concatenate(A31)); json.dump(S,open(D+f'act_{name}.json','w',encoding='utf-8'),ensure_ascii=False); print('存',name,len(np.concatenate(Y)),flush=True)
