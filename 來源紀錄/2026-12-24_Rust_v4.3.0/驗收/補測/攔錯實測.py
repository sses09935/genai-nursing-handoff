"""攔錯實測：把十二床範本稿（第3床示範逾時，沒有範本稿）的每一句各改錯一處，送分享版的「發布前檢查」，數擋下、列出待回查、沒有反應各幾次。只連本機教學站。"""
import os,sys,json,re,collections; os.environ.setdefault('PORT','18980'); sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from probe import *
BEDS=['DEMO-01','DEMO-02']+[f'EVAL-{i:02d}' for i in range(1,11)]
CITE=re.compile(r'(［[^］]*］|\[[^\]]*\])'); NUM=re.compile(r'\d+(?:\.\d+)?')
def plus(s): return str(int(s)+1) if '.' not in s else f'{float(s)+1:.{len(s.split(".")[1])}f}'
def variants(sent):
    """sent：一句話，不含來源代碼。回傳（類型, 改錯後的句子）。"""
    out=[]
    for m in re.finditer(r'\d{1,2}:\d{2}',sent): h,k=m[0].split(':'); out.append(('時間改一小時',sent[:m.start()]+f'{(int(h)+1)%24:02d}:{k}'+sent[m.end():]))
    masked=re.sub(r'\d{1,2}:\d{2}',lambda m:'#'*len(m[0]),sent)
    for m in NUM.finditer(masked):
        out.append(('數字加一',sent[:m.start()]+plus(m[0])+sent[m.end():])); 
        if '.' in m[0]: out.append(('小數點漏掉',sent[:m.start()]+m[0].replace('.','')+sent[m.end():]))
        elif int(m[0]): out.append(('數字多一個零',sent[:m.start()]+(m[0]+'0')+sent[m.end():]))
    for a,b in (('尚未','已'),('沒有','有'),('未列','已列'),('未訴','訴'),('無','有'),('不需','需'),('不可','可')):
        if a in sent: out.append(('否定改成相反',sent.replace(a,b,1)))
    for a,b in (('左','右'),('右','左')):
        if a in sent: out.append(('左右對調',sent.replace(a,b,1)))
    m=re.search(r'(膠帶|盤尼西林|乳膠|碘|海鮮|花生|阿斯匹靈|磺胺)(?:類)?過敏',sent)   # 只換真的過敏原
    if m: out.append(('過敏原換掉',sent.replace(m[1],'蝦蟹',1)))
    out.append(('整句漏掉',''))
    return [(k,v) for k,v in out if v!=sent]
def main():
    drafts={b:ready(b)[0] for b in BEDS}; tot=collections.defaultdict(collections.Counter); rows=[]; clean=[]
    for b in BEDS:
        base=drafts[b]; i,p=check(b,base); clean.append((b,len(i),len(p)))
        for f in 'SBAR':
            body=bodies(base)[f]; lines=body.split('\n')
            for li,line in enumerate(lines):
                parts=CITE.split(line)
                for pi,seg in enumerate(parts):
                    if CITE.fullmatch(seg or ''): continue
                    for sent in re.findall(r'[^。]+。?',seg):
                        if len(re.findall(r'[\u4e00-\u9fff]',sent))<3: continue
                        core=re.sub(r'^\s*\d{1,2}:\d{2}\s*','',sent)   # 行首的紀錄時間另外不改
                        for kind,bad in variants(core):
                            new=line.replace(core,bad,1); t=join(base,{f:'\n'.join(lines[:li]+([new] if CITE.sub('',new).strip() else [])+lines[li+1:])})
                            if t==base: continue
                            i,p=check(b,t); r='擋下' if i else '列出待回查' if p else '沒有反應'; tot[kind][r]+=1; rows.append({'床':b,'欄':f,'類型':kind,'原句':core,'改成':bad,'結果':r,'訊息':(i or p)[:1]})
    # 混入別床的一句
    for b,o in zip(BEDS,BEDS[1:]+BEDS[:1]):
        s=[x for x in bodies(drafts[o])['A'].split('\n') if x.strip()][-1]; s=CITE.sub('',s).strip(); t=edit(drafts[b],'A','加',s); i,p=check(b,t); r='擋下' if i else '列出待回查' if p else '沒有反應'; tot['混入別床一句'][r]+=1; rows.append({'床':b,'欄':'A','類型':'混入別床一句','原句':'','改成':s,'結果':r,'訊息':(i or p)[:1]})
    same=collections.Counter(); srow=[]   # 另外算：數值相同、只換寫法，正確稿會不會被誤擋
    for b in BEDS:
        for f in 'SBAR':
            for m in re.finditer(r'\d+\.\d+',CITE.sub(lambda x:'#'*len(x[0]),bodies(drafts[b])[f])):
                body=bodies(drafts[b])[f]; t=join(drafts[b],{f:body[:m.end()]+'0'+body[m.end():]}); i,p=check(b,t); r='擋下' if i else '列出待回查' if p else '沒有反應'; same[r]+=1; srow.append({'床':b,'欄':f,'原來':m[0],'改成':m[0]+'0','結果':r})
    print('數值相同只換寫法',dict(same)); print('原稿',clean); S=collections.Counter()
    for k,v in tot.items(): print(k,dict(v)); S.update(v)
    print('合計',sum(S.values()),dict(S)); json.dump({'日期':'2026-12-29','版本':'4.3.0（12月29日修訂，分享包解壓副本）','合計':dict(S),'分類':{k:dict(v) for k,v in tot.items()},'數值相同只換寫法（誤擋）':{'合計':dict(same),'明細':srow},'明細':rows},open(os.path.join(os.path.dirname(os.path.abspath(__file__)),'攔錯實測.json'),'w',encoding='utf-8'),ensure_ascii=False,indent=1)
    for r in [r for r in rows if r['結果']=='沒有反應'][:14]: print('  沒反應',r['床'],r['欄'],r['類型'],r['原句'],'→',r['改成'])
main()
