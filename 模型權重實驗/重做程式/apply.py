# 把存好的改動套到模型的複本上。用法：apply.py 輸出資料夾。原本的模型檔不會被更動。
import sys,os,hashlib,numpy as np
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import phi,patch
z=np.load(os.path.join(os.path.dirname(os.path.abspath(__file__)),'改動.npz')); W=((z['P']@z['D']).T*float(z['s'])).astype(np.float32); name='blk.31.ffn_down.weight'
p=patch.write(sys.argv[1],{name:phi.tensor(name)+W}); h=hashlib.sha256()
with open(p,'rb') as f:
    while b:=f.read(1<<24): h.update(b)
print(p); print('SHA-256',h.hexdigest(),'和實測用的模型相同' if h.hexdigest()=='82c345fcdd3497ff473be24eecf34125ed369f8cf37e0373198c92ad65ec5b0f' else '和實測用的模型不同，最後一位的捨入可能有差')
