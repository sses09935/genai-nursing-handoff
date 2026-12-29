# 加上追加語料後再做五折交叉驗證。追加語料只參與求解，不參與評估。
import sys,os; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import cv; from cv import *
e=np.load(D+'extra.npz'); Gx,Rx=e['G'],e['R']; Rx=Rx[:,ix[cls]] if Rx.shape[1]==len(FR) else Rx; say('追加位置',int(e['n']),'半字',int(e['nf']))
Dual2=np.load(D+'dual.npy')
def run2(tag,lam,scales,mix=1.0):
    G2={s:np.full(N,np.nan) for s in scales}; Y=np.zeros((N,len(cls)),np.float32); Y[f,ci[y[f]]]=(1/c)[f]
    for k in range(5):
        tr,te=np.where(fo!=k)[0],np.where(fo==k)[0]; Aw=A[tr]; G=Aw.T@Aw+mix*Gx; t=np.trace(G)/len(G); G[np.diag_indices(len(G))]+=lam*t; R=Aw.T@Y[tr]+mix*Rx; Pm=np.linalg.solve(G,R); P=(A[te]@Pm)*c[te][:,None]
        for s in scales: G2[s][te]=evaluate(P*s,te)
        del Aw,G,R
    for s in scales:
        g=G2[s]; b0=set(ids[(gap<0)&~pn].tolist()); b1=set(ids[(g<0)&~pn].tolist()); say(f"{tag} ×{s}：句 {len(b0)}→{len(b1)}（修{len(b0-b1)} 壞{len(b1-b0)}）半字位置 {int(((gap<0)&f).sum())}→{int(((g<0)&f).sum())} 其他字 {int(((gap<0)&~f&~pn).sum())}→{int(((g<0)&~f&~pn).sum())} 標點新錯 {int(((gap>=0)&(g<0)&pn).sum())}")
    return G2
if __name__=='__main__':
    for lam in (.03,.01,.003): run2(f'加料 λ{lam}',lam,(4,6,8,10,14))
