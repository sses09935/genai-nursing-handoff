# 封閉解權重改寫。只動最後一層前饋的輸出矩陣，用嶺迴歸求低秩改動，並保護其他位置。
# 最後一層之後只剩正規化與輸出層。正規化是乘上同一個正數，不影響哪個詞元最高，所以改動對選字的影響是線性的。
import sys,os,json,time,numpy as np
D=os.path.dirname(os.path.abspath(__file__))+'/'; sys.path.insert(0,D); import tok,phi
V=200064; raw=[tok.raw(t) for t in range(V)]
def whole(b):
    try: b.decode('utf-8'); return True
    except UnicodeDecodeError: return False
FR=np.array([t for t in range(V) if raw[t] and not whole(raw[t])])  # 不能單獨解碼的詞元：半個字
G=phi.tensor('output_norm.weight')
def load(n):
    z=np.load(D+f'act_{n}.npz'); return dict(x=z['x'],y=z['y'],i=z['i'],q=z['q'],a=z['a31'].astype(np.float32))
def headroom(d):
    L=phi.logits(d['x']); r=np.arange(len(d['y'])); c=L[r,d['y']]; L[r,d['y']]=-1e9; t=L.argmax(-1); return c-L[r,t],t
def scale(x): return 1/np.sqrt((x*x).mean(-1)+phi.EPS)
