# 實驗用推論程式：正式程式的複本，只把模型檔的核對雜湊換成改過的那一份。正式檔不動。
import sys,hashlib,subprocess,os,shutil
SRC=os.path.normpath(os.path.dirname(os.path.abspath(__file__))+'/../../runtime/darwin-arm64/handoff-inference'); OLD=b'88c00229914083cd112853aab84ed51b87bdf6b9ce42f532d8c85c7c63b1730a'
model,out=sys.argv[1:3]; h=hashlib.sha256()
with open(model+'/phi4-mini.gguf','rb') as f:
    while b:=f.read(1<<24): h.update(b)
new=h.hexdigest().encode(); b=open(SRC,'rb').read(); assert b.count(OLD)==1,b.count(OLD); open(out,'wb').write(b.replace(OLD,new)); os.chmod(out,0o755); subprocess.run(['codesign','-f','-s','-',out],check=True,capture_output=True); print('新雜湊',new.decode()); print('和正式程式不同的位元組',sum(x!=y for x,y in zip(b,open(out,'rb').read())))
