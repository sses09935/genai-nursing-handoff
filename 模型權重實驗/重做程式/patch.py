# 把改動寫進 GGUF 的複本。原檔不動：用 APFS 複製，只改一個張量的型別、位置，新資料接在檔尾。
import sys,os,struct,shutil,subprocess,hashlib,numpy as np
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__))); import phi
def locate(name):
    """回傳這個張量在檔頭裡型別欄與位移欄的位置。"""
    mm=phi.mm; key=name.encode(); p=mm.find(struct.pack('<Q',len(key))+key); assert p>0 and mm.find(struct.pack('<Q',len(key))+key,p+1)<0; p+=8+len(key); nd=struct.unpack_from('<I',mm,p)[0]; p+=4+8*nd; return p,p+4
def write(out_dir,edits):
    """edits：{張量名: 新的完整矩陣 float32}，以 F16 存。"""
    os.makedirs(out_dir,exist_ok=True); dst=out_dir+'/phi4-mini.gguf'; src=phi.G
    if os.path.exists(dst): os.remove(dst)
    subprocess.run(['cp','-c',src,dst],check=True); os.chmod(dst,0o644); tk=out_dir+'/tokenizer.json'
    if not os.path.exists(tk): shutil.copyfile(os.path.dirname(src)+'/tokenizer.json',tk)
    with open(dst,'r+b') as f:
        for name,W in edits.items():
            dims,ty,off=phi.TI[name]; assert W.shape==(dims[1],dims[0]),(W.shape,dims); f.seek(0,2); end=f.tell(); pad=(-(end-phi.BASE))%32; f.write(b'\0'*pad); new=end+pad-phi.BASE; f.write(W.astype('<f2').tobytes()); pt,po=locate(name); f.seek(pt); f.write(struct.pack('<I',1)); f.seek(po); f.write(struct.pack('<Q',new))
    return dst
if __name__=='__main__':
    W=np.load(sys.argv[2]); out=sys.argv[1]; name='blk.31.ffn_down.weight'; base=phi.tensor(name); print('原型別',phi.TI[name][1],'原權重 均方根',float(np.sqrt((base**2).mean())),'改動 均方根',float(np.sqrt((W**2).mean())),'最大',float(np.abs(W).max()),'比例',round(float(np.linalg.norm(W)/np.linalg.norm(base)),4))
    p=write(out,{name:base+W}); print(p,os.path.getsize(p))
