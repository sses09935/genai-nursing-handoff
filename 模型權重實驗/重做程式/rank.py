# 沒參與求解的句子裡，抄錯的半字位置，正確答案在讀出結果中排第幾
import sys,os; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from cv import *
e=np.load(D+'extra.npz'); Gx,Rx=e['G'],e['R'][:,ix[cls]]; Y=np.zeros((N,len(cls)),np.float32); Y[f,ci[y[f]]]=(1/c)[f]; bad=np.where((gap<0)&f)[0]; ok=np.where((gap>=0)&f)[0]; rk={}; hit=0
for k in range(5):
    tr=np.where(fo!=k)[0]; G=A[tr].T@A[tr]+Gx; t=np.trace(G)/len(G); G[np.diag_indices(len(G))]+=.003*t; Pm=np.linalg.solve(G,A[tr].T@Y[tr]+Rx); te=np.where((fo==k)&f)[0]; P=A[te]@Pm; own_=P[np.arange(len(te)),ci[y[te]]]; r_=(P>own_[:,None]).sum(1)+1
    for i,v in zip(te,r_): rk[int(i)]=int(v)
print('抄錯的半字位置',len(bad),'排第一',sum(rk[int(i)]==1 for i in bad),'前三',sum(rk[int(i)]<=3 for i in bad),'其餘',sorted(rk[int(i)] for i in bad if rk[int(i)]>1)); print('本來就對的位置',len(ok),'排第一',sum(rk[int(i)]==1 for i in ok))
