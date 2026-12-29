"""去掉標點的測試：系統實際會送進模型的 23 句，拿掉 ，。；、 後交給分享版的推論程式，看模型補回多少、有沒有改字、分享版的規則收不收。"""
import sys,json,os,re,importlib.util
D=os.path.dirname(os.path.abspath(__file__))+'/'; S=D+'../../../../模型權重實驗/重做程式/'
os.environ['WBIN']=D+'../../../../runtime/darwin-arm64/handoff-inference'
spec=importlib.util.spec_from_file_location('base',S+'base.py'); base=importlib.util.module_from_spec(spec); sys.dont_write_bytecode=True; spec.loader.exec_module(base)
cut=lambda s:''.join(c for c in s if c not in '，。；、'); mid=lambda s:sum(c in '，。；、' for c in s.strip().rstrip('。'))
out=open('去標點實測.jsonl','w',encoding='utf-8'); R=[]
for kind,v in json.load(open(S+'system.json',encoding='utf-8')).items():
    for s in v:
        r=base.one((kind,cut(s))); r['original']=s; r['句中標點_原句']=mid(s); r['句中標點_模型補的']=mid(r.get('out','')); R.append(r); out.write(json.dumps(r,ensure_ascii=False)+'\n'); out.flush(); print(r['verdict'],r['sec'],s,'→',r['out'],flush=True)
