# 把改動存成兩個小矩陣，之後不必重算就能套用。
import sys,os; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from solve import *
lam,s,out=float(sys.argv[1]),float(sys.argv[2]),sys.argv[3]; z=np.load(D+'act_train.npz'); y=z['y']; f=np.isin(y,FR); c=scale(z['x']); ix=np.full(V,-1); ix[FR]=np.arange(len(FR)); A=z['a31'].astype(np.float32); e=np.load(D+'extra.npz')
Y=np.zeros((len(y),len(FR)),np.float32); Y[np.where(f)[0],ix[y[f]]]=1/c[f]; G=(A.T@A).astype(np.float64)+e['G']; R=(A.T@Y).astype(np.float64)+e['R']; used=np.abs(R).sum(0)>0; M=G+lam*np.trace(G)/len(G)*np.eye(len(G)); Pm=np.linalg.solve(M,R[:,used]).astype(np.float32); Du=np.load(D+'dual.npy')[used]
W=((Pm@Du).T*s).astype(np.float32); np.savez_compressed(out,P=Pm,D=Du,s=np.float32(s)); print('大小',Pm.shape,Du.shape,'和原本的改動相同',np.array_equal(W,np.load(D+'W_edit.npy')) if os.path.exists(D+'W_edit.npy') else '沒有可比')
