# 用 numpy 重現 Phi-4-mini（Q4_K_M）逐層計算。只讀官方檔案，權重逐層解開，不必整份載入記憶體。
import numpy as np,struct,os,mmap,time
G=os.environ.get('PHI_GGUF') or os.path.expanduser('~/Library/Application Support/GenAI-Handoff/models/phi4-mini/phi4-mini.gguf')
f=open(G,'rb'); mm=mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ)
def parse():
    p=0
    def u(fmt):
        nonlocal p; v=struct.unpack_from('<'+fmt,mm,p)[0]; p+=struct.calcsize('<'+fmt); return v
    def st():
        nonlocal p; n=u('Q'); s=mm[p:p+n]; p+=n; return s.decode('utf-8','replace')
    T={0:'B',1:'b',2:'H',3:'h',4:'I',5:'i',6:'f',7:'?',10:'Q',11:'q',12:'d'}
    def val(t):
        if t==8: return st()
        if t==9:
            et=u('I'); n=u('Q'); return [val(et) for _ in range(n)]
        return u(T[t])
    assert mm[:4]==b'GGUF'; p=4; u('I'); nt=u('Q'); nk=u('Q'); md={}
    for _ in range(nk): k=st(); t=u('I'); md[k]=val(t)
    ti={}
    for _ in range(nt):
        n=st(); nd=u('I'); dims=[u('Q') for _ in range(nd)]; ty=u('I'); off=u('Q'); ti[n]=(dims,ty,off)
    al=md.get('general.alignment',32); base=(p+al-1)//al*al
    return md,ti,base
MD,TI,BASE=parse()
SZ={0:(1,4),1:(1,2),12:(256,144),13:(256,176),14:(256,210)}
def deq(raw,ty,n):
    if ty==0: return np.frombuffer(raw,np.float32).copy()
    if ty==12:
        b=np.frombuffer(raw,np.uint8).reshape(-1,144); d=b[:,0:2].copy().view(np.float16).astype(np.float32); m=b[:,2:4].copy().view(np.float16).astype(np.float32); s=b[:,4:16]; q=b[:,16:].reshape(-1,4,32)
        sc=np.empty((len(b),8),np.float32); mi=np.empty((len(b),8),np.float32)
        sc[:,:4]=s[:,:4]&63; mi[:,:4]=s[:,4:8]&63; sc[:,4:]=(s[:,8:]&15)|((s[:,:4]>>6)<<4); mi[:,4:]=(s[:,8:]>>4)|((s[:,4:8]>>6)<<4)
        sc*=d; mi*=m; y=np.empty((len(b),4,2,32),np.float32); y[:,:,0]=q&15; y[:,:,1]=q>>4
        y=y.reshape(-1,8,32); y*=sc[:,:,None]; y-=mi[:,:,None]; return y.reshape(-1)
    if ty==13:
        b=np.frombuffer(raw,np.uint8).reshape(-1,176); d=b[:,0:2].copy().view(np.float16).astype(np.float32); m=b[:,2:4].copy().view(np.float16).astype(np.float32); s=b[:,4:16]; qh=b[:,16:48]; q=b[:,48:].reshape(-1,4,32)
        sc=np.empty((len(b),8),np.float32); mi=np.empty((len(b),8),np.float32)
        sc[:,:4]=s[:,:4]&63; mi[:,:4]=s[:,4:8]&63; sc[:,4:]=(s[:,8:]&15)|((s[:,:4]>>6)<<4); mi[:,4:]=(s[:,8:]>>4)|((s[:,4:8]>>6)<<4)
        sc*=d; mi*=m; y=np.empty((len(b),4,2,32),np.float32)
        for j in range(4): y[:,j,0]=(q[:,j]&15)+(((qh>>(2*j))&1)<<4); y[:,j,1]=(q[:,j]>>4)+(((qh>>(2*j+1))&1)<<4)
        y=y.reshape(-1,8,32); y*=sc[:,:,None]; y-=mi[:,:,None]; return y.reshape(-1)
    if ty==14:
        b=np.frombuffer(raw,np.uint8).reshape(-1,210); ql=b[:,:128].reshape(-1,2,2,32); qh=b[:,128:192].reshape(-1,2,32); sc=b[:,192:208].view(np.int8).astype(np.float32).reshape(-1,2,4,2); d=b[:,208:210].copy().view(np.float16).astype(np.float32)
        y=np.empty((len(b),2,4,32),np.float32)
        y[:,:,0]=(ql[:,:,0]&15)|((qh&3)<<4); y[:,:,1]=(ql[:,:,1]&15)|(((qh>>2)&3)<<4); y[:,:,2]=(ql[:,:,0]>>4)|(((qh>>4)&3)<<4); y[:,:,3]=(ql[:,:,1]>>4)|(((qh>>6)&3)<<4)
        y-=32; y=y.reshape(-1,2,4,2,16); y*=sc[:,:,:,:,None]; y*=d[:,:,None,None,None]; return y.reshape(-1)
    raise ValueError(ty)
def tensor(n,rows=None):
    dims,ty,off=TI[n]; bs,bz=SZ[ty]; w=dims[0]; h=dims[1] if len(dims)>1 else 1; rb=w//bs*bz; o=BASE+off
    if rows is None: return deq(mm[o:o+rb*h],ty,w*h).reshape((h,w) if len(dims)>1 else (w,))
    return np.stack([deq(mm[o+r*rb:o+(r+1)*rb],ty,w) for r in rows])
W,KV,DH,ROT,FF,LAY=3072,8,128,96,8192,32
FAC=float(MD['phi3.rope.scaling.attn_factor']); EPS=float(MD['phi3.attention.layer_norm_rms_epsilon'])
def rms(x,g): return x/np.sqrt((x*x).mean(-1,keepdims=True)+EPS)*g
def rope(x,pos):
    th=1/10000**(np.arange(0,ROT,2,dtype=np.float32)/ROT); a=pos[:,None]*th; c,s=(np.cos(a)*FAC).astype(np.float32),(np.sin(a)*FAC).astype(np.float32); p=x[...,:ROT]; h=ROT//2; x1,x2=p[...,:h],p[...,h:]
    return np.concatenate([x1*c-x2*s,x1*s+x2*c,x[...,ROT:]],-1)
def run(seqs,hook=None,upto=LAY,log=False):
    """seqs：詞元編號串列。hook(layer,名稱,值) 可讀可改。傳回每個位置最後一層的隱藏狀態。"""
    lens=[len(s) for s in seqs]; cut=np.cumsum([0]+lens); flat=[t for s in seqs for t in s]; uq=sorted(set(flat)); E=tensor('token_embd.weight',uq); ix={t:i for i,t in enumerate(uq)}
    x=E[[ix[t] for t in flat]]; t0=time.time()
    for l in range(upto):
        n=lambda k:f'blk.{l}.{k}.weight'
        h=rms(x,tensor(n('attn_norm'))); q3=h@tensor(n('attn_qkv')).T; at=np.empty_like(x)
        for i in range(len(seqs)):
            a,b=cut[i],cut[i+1]; m=b-a; z=q3[a:b]; pos=np.arange(m,dtype=np.float32)
            q=rope(z[:,:W].reshape(m,24,DH).transpose(1,0,2),pos); k=rope(z[:,W:W+1024].reshape(m,8,DH).transpose(1,0,2),pos); v=z[:,W+1024:].reshape(m,8,DH).transpose(1,0,2)
            k=np.repeat(k,3,0); v=np.repeat(v,3,0); s=q@k.transpose(0,2,1)/np.sqrt(DH); s+=np.triu(np.full((m,m),-np.inf,np.float32),1); s-=s.max(-1,keepdims=True); p=np.exp(s); p/=p.sum(-1,keepdims=True)
            o=p@v
            if hook: r=hook(l,'attn',(i,p,o)); o=o if r is None else r
            at[a:b]=o.transpose(1,0,2).reshape(m,W)
        x=x+at@tensor(n('attn_output')).T; del q3,at
        h=rms(x,tensor(n('ffn_norm')));
        if hook: hook(l,'ffn_in',h)
        gu=tensor(n('ffn_up')); dn=tensor(n('ffn_down')); y=np.empty_like(x)
        for a in range(0,len(x),4096):
            z=h[a:a+4096]@gu.T; g=z[:,:FF]; g=g/(1+np.exp(-np.clip(g,-60,60))); y[a:a+4096]=(g*z[:,FF:])@dn.T
        if hook: r=hook(l,'ffn_out',y); y=y if r is None else r
        x=x+y; del gu,dn
        if hook: r=hook(l,'resid',x); x=x if r is None else r
        if log: print(l,round(time.time()-t0,1),flush=True)
    return x,cut
def logits(x,cols=None):
    h=rms(x,tensor('output_norm.weight'))
    if cols is not None: return h@tensor('token_embd.weight',cols).T
    dims,ty,off=TI['token_embd.weight']; out=[]
    for a in range(0,200064,16384):
        out.append(h@tensor('token_embd.weight',range(a,min(a+16384,200064))).T if False else h@_emb(a,min(a+16384,200064)).T)
    return np.concatenate(out,-1)
def _emb(a,b):
    dims,ty,off=TI['token_embd.weight']; bs,bz=SZ[ty]; rb=W//bs*bz; o=BASE+off; return deq(mm[o+a*rb:o+b*rb],ty,(b-a)*W).reshape(b-a,W)
