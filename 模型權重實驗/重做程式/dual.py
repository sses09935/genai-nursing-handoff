# 每個「後半段」各找一個方向：往這個方向推，自己的分數升，其他後半段不升。存成 dual.npy。
import sys,os; sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from solve import *
U=emb(FR); Uc=U-U.mean(0); K=Uc@Uc.T; mu=.05*np.trace(K)/len(K); Dual=(np.linalg.inv((K+mu*np.eye(len(K))).astype(np.float64))@Uc).astype(np.float32); q=Dual@Uc.T; off=np.abs(q)-np.diag(np.abs(np.diag(q)))
out=sys.argv[1] if len(sys.argv)>1 else D+'dual.npy'; np.save(out,Dual); print('方向',Dual.shape,'推自己',round(float(np.diag(q).mean()),2),'推到別人最多',round(float(off.max()),2))
