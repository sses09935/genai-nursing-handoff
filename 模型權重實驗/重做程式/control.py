# 對照組：同樣大小、方向錯的改動有沒有效果。五折交叉驗證，設定和凍結版相同。
import sys,os; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from cv import *
e=np.load(D+'extra.npz'); Gx,Rx=e['G'],e['R'][:,ix[cls]]; rng=np.random.default_rng(20261228); kinds=['正式','打亂方向','隨機矩陣']; out={k:np.full(N,np.nan) for k in kinds}; perm=rng.permutation(len(cls)); perm=np.where(perm==np.arange(len(cls)),np.roll(perm,1),perm)
for k in range(5):
    tr,te=np.where(fo!=k)[0],np.where(fo==k)[0]; Y=np.zeros((len(tr),len(cls)),np.float32); ff=f[tr]; Y[ff,ci[y[tr][ff]]]=(1/c[tr])[ff]
    G=A[tr].T@A[tr]+Gx; G[np.diag_indices(len(G))]+=.003*np.trace(G)/len(G); Pm=np.linalg.solve(G,A[tr].T@Y+Rx)*10; ct=c[te][:,None]
    out['正式'][te]=evaluate((A[te]@Pm)*ct,te)
    # 每一個後半段都推向另一個後半段，大小完全相同
    out['打亂方向'][te]=evaluate(((A[te]@Pm)*ct)[:,perm],te)
    # 輸入端換成同樣長度的隨機向量
    R=rng.standard_normal(Pm.shape).astype(np.float32); R*=np.linalg.norm(Pm,axis=0)/np.linalg.norm(R,axis=0); out['隨機矩陣'][te]=evaluate((A[te]@R)*ct,te); say('折',k)
for n,g in out.items():
    b0=set(ids[(gap<0)&~pn].tolist()); b1=set(ids[(g<0)&~pn].tolist()); print(f"{n}：句 {len(b0)}→{len(b1)}（修{len(b0-b1)} 壞{len(b1-b0)}）半字 {int(((gap<0)&f).sum())}→{int(((g<0)&f).sum())} 其他字 {int(((gap<0)&~f&~pn).sum())}→{int(((g<0)&~f&~pn).sum())}",flush=True)
