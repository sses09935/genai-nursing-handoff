# 五折交叉驗證：每一折的句子都沒有參與求解。先存候選分數，之後每組設定只要幾秒。
import sys,os; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from solve import *
t0=time.time(); say=lambda *a:print(*a,f'[{time.time()-t0:.0f}s]',flush=True)
z=np.load(D+'act_train.npz'); y,ids=z['y'],z['i']; f=np.isin(y,FR); c=scale(z['x']); N=len(y); K=16
pn=np.array([raw[int(t)].decode('utf-8','replace').strip() in ('','，','。','；','、') or int(t)==200020 for t in y])
C=D+'cand_train.npz'; ix=np.full(V,-1); ix[FR]=np.arange(len(FR))
if not os.path.exists(C):
    x=z['x']; Fs=np.empty((N,len(FR)),np.float32); tk=np.empty((N,K),int); ts=np.empty((N,K),np.float32); own=np.empty(N,np.float32)
    for k in range(0,N,1200):
        L=phi.logits(x[k:k+1200]); m=np.arange(len(L)); Fs[k:k+1200]=L[:,FR]; own[k:k+1200]=L[m,y[k:k+1200]]; L[:,FR]=-1e9; L[m,y[k:k+1200]]=-1e9; p=np.argpartition(-L,K,1)[:,:K]; tk[k:k+1200]=p; ts[k:k+1200]=np.take_along_axis(L,p,1)
    np.savez(C,Fs=Fs,tk=tk,ts=ts,own=own)
q=np.load(C); Fs,tk,ts,own=q['Fs'],q['tk'],q['ts'],q['own']; Fo=Fs.copy(); r=np.arange(N); Fo[f,ix[y[f]]]=-1e9; gap=own-np.maximum(Fo.max(1),ts.max(1)); say('候選完成 原錯位置',int((gap<0).sum()),'半字',int(((gap<0)&f).sum()))
A=z['a31'].astype(np.float32); Dual=np.load(D+'dual.npy'); cls=np.array(sorted(set(y[f].tolist()))); ci=np.full(V,-1); ci[cls]=np.arange(len(cls)); Dc=Dual[ix[cls]]
uq=np.unique(np.concatenate([tk.ravel(),y[~f]])); ui=np.full(V,-1); ui[uq]=np.arange(len(uq)); Eu=np.concatenate([emb(uq[k:k+8000]) for k in range(0,len(uq),8000)]); UF=emb(FR); BF=(Dc@UF.T).astype(np.float32); BU=(Dc@Eu.T).astype(np.float32); say('詞元',len(cls),len(uq))
fold=np.random.default_rng(7).permutation(ids.max()+1)%5; fo=fold[ids]
def evaluate(P,idx):   # P：位置×類別的推力（已乘 1/c 的尺度後再乘 c）
    S=P@BF; o=np.empty(len(idx)); ff=f[idx]; o[ff]=S[np.where(ff)[0],ix[y[idx][ff]]]; w=np.where(~ff)[0]; o[w]=np.einsum('ij,ij->i',P[w],BU[:,ui[y[idx][w]]].T)
    T=np.stack([np.einsum('ij,ij->i',P,BU[:,ui[tk[idx][:,j]]].T) for j in range(K)],1); own2=own[idx]+o; F2=Fs[idx]+S; F2[ff,ix[y[idx][ff]]]=-1e9; return own2-np.maximum(F2.max(1),(ts[idx]+T).max(1))
def run(tag,need,wf,wo,lam,scales=(1,)):
    # need：每個半字位置想要的推力（正規化分數），wf／wo：份量
    G2={s:np.full(N,np.nan) for s in scales}; Y=np.zeros((N,len(cls)),np.float32); Y[f,ci[y[f]]]=(need/c)[f]; w=np.where(f,wf,wo).astype(np.float32)
    for k in range(5):
        tr,te=np.where(fo!=k)[0],np.where(fo==k)[0]; Aw=A[tr]*np.sqrt(w[tr])[:,None]; G=Aw.T@Aw; t=np.trace(G)/len(G); G[np.diag_indices(len(G))]+=lam*t; R=Aw.T@(Y[tr]*np.sqrt(w[tr])[:,None]); Pm=np.linalg.solve(G,R); P=(A[te]@Pm)*c[te][:,None]
        for s in scales: G2[s][te]=evaluate(P*s,te)
        del Aw,G,R
    for s in scales:
        g=G2[s]; b0=set(ids[(gap<0)&~pn].tolist()); b1=set(ids[(g<0)&~pn].tolist()); say(f"{tag} ×{s}：句 {len(b0)}→{len(b1)}（修{len(b0-b1)} 壞{len(b1-b0)}）半字位置 {int(((gap<0)&f).sum())}→{int(((g<0)&f).sum())} 其他字 {int(((gap<0)&~f&~pn).sum())}→{int(((g<0)&~f&~pn).sum())} 標點新錯 {int(((gap>=0)&(g<0)&pn).sum())}")
    return G2
if __name__=='__main__':
    one=np.ones(N); low=lambda m,k:1+k*np.clip((m-gap)/m,0,1.5)**2
    run('均等 λ.3',one,one,one,.3,(16,32,48))
    run('均等 λ.03',one,one,one,.03,(8,16,32))
    M=6; run('補差額 λ.1',np.clip(M-gap,0,12),low(6,20),low(4,20),.1,(1,2,4))
    run('補差額 λ.03',np.clip(M-gap,0,12),low(6,20),low(4,20),.03,(1,2,3))
