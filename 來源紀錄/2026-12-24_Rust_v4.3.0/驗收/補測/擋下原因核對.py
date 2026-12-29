"""擋下原因核對：把改錯的稿真的按發布，再讀稽核紀錄，看「使用情形」的原因分類有沒有分對。
兩批：攔錯實測裡擋下的 443 份，和另外出的 8 種錯法。每一份只錯一種，應該分在哪一類先寫好。
用法：PORT=埠 HANDOFF_DATA_DIR=那個工作站的資料夾 python3 擋下原因核對.py。要用空白資料的工作站，只連本機。"""
import os,sys,json,re,collections,datetime,sqlite3,urllib.parse; os.environ.setdefault('PORT','18980'); sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from probe import *
HERE=os.path.dirname(os.path.abspath(__file__)); CITE=re.compile(r'(［[^］]*］|\[[^\]]*\])'); BEDS=['DEMO-01','DEMO-02']+[f'EVAL-{i:02d}' for i in range(1,11)]
NUM,NEG,LOST,EXTRA,DIFF,CITED,ALLERGY,WHOLE='數值或時間','左右或否定','漏了來源內容','寫了來源沒有的內容','內容和來源不同','引用不對','過敏','未完成核對'
WANT={'數字加一':NUM,'數字多一個零':NUM,'小數點漏掉':NUM,'時間改一小時':NUM,'否定改成相反':NEG,'左右對調':NEG,'過敏原換掉':ALLERGY,'混入別床一句':EXTRA}
DB='file:'+urllib.parse.quote(os.path.join(os.environ['HANDOFF_DATA_DIR'],'handoff-v4.sqlite3'))+'?mode=ro'
def last():
    c=sqlite3.connect(DB,uri=True)
    try: return c.execute("select seq,detail from audit where action='發布未通過檢查' order by seq desc limit 1").fetchone() or (0,'')
    finally: c.close()
def swap(base,f,old,new):
    """把那一句換掉。整行沒有其他字時，連同來源代碼一起拿掉。回傳改後的稿，以及那一欄是不是空了。"""
    lines=bodies(base)[f].split('\n'); i=next(i for i,l in enumerate(lines) if old in l); line=lines[i].replace(old,new,1)
    kept=lines[:i]+([line] if CITE.sub('',line).strip() else [])+lines[i+1:]; return join(base,{f:'\n'.join(kept)}),not ''.join(kept).strip()
def first(base):
    """攔錯實測擋下的那 443 份。"""
    for r in ROWS:
        if r['床']!=BED[0] or r['結果']!='擋下': continue
        if r['類型']=='混入別床一句': yield r['類型'],r['欄'],edit(base,'A','加',r['改成']),EXTRA; continue
        t,empty=swap(base,r['欄'],r['原句'],r['改成']); yield r['類型'],r['欄'],t,WANT.get(r['類型']) or (WHOLE if empty else ALLERGY if '過敏' in r['原句'] else LOST)
def second(base):
    """另外出的 8 種。"""
    for f in 'SBAR':
        for line in bodies(base)[f].split('\n'):
            body=CITE.sub(lambda m:'\0'*len(m[0]),line); made=[]
            for m in list(re.finditer(r'(?<![\d:.])\d{2,3}(?![\d:.])',body))[:2]: made.append(('數字減三',line[:m.start()]+str(int(m[0])-3)+line[m.end():],NUM))
            for m in list(re.finditer(r'(?<!^)(\d{1,2}):(\d{2})',body))[:1]: made.append(('分鐘改掉',line[:m.start()]+f'{m[1]}:{(int(m[2])+7)%60:02d}'+line[m.end():],NUM))
            for a,b in (('尚未','已經'),('沒有','出現'),('可自行','無法自行'),('未','已')):
                if a in body and '過敏' not in body: made.append(('肯定否定互換',line.replace(a,b,1),NEG)); break
            m=re.search(r'，([一-鿿]{5,}[^，。\0]*)(?=[。\0])',body)
            if m and '過敏' not in m[0]: made.append(('拿掉後半句',line[:m.start()]+line[m.end():],LOST))
            for a,b in (('咳嗽','噁心'),('胸痛','腹痛'),('家人','朋友'),('手杖','助行器')):
                if a in body: made.append(('換掉一個詞',line.replace(a,b,1),DIFF)); break
            c=CITE.search(line)
            if c: made.append(('拿掉代碼',line[:c.start()]+line[c.end():],CITED))
            if '過敏' in body: made.append(('拿掉過敏',re.sub(r'[^。\n]*過敏[^。\n]*。?','',line,count=1),ALLERGY))
            for kind,new,want in made:
                if new!=line: yield kind,f,swap(base,f,line,new)[0],want
        if f in 'SA': yield '加一句沒有的',f,edit(base,f,'加','病人自述昨晚服用止痛藥 500 毫克後緩解。'),EXTRA
ROWS=json.load(open(os.path.join(HERE,'攔錯實測.json'),encoding='utf-8'))['明細']; BED=['']
def main():
    out=[]; skipped=0
    for name,make in (('攔錯實測',first),('另外出的',second)):
        for b in BEDS:
            BED[0]=b; base,_=ready(b)
            for kind,f,text,want in make(base):
                if not check(b,text)[0]: skipped+=1; continue   # 只列待回查的，不是被擋下
                s,m=act(b,'edit',text=text); assert s==200,m
                for k in ('medication','allergy','pending','followup'): act(b,'check',key=k,checked=True)
                was=last()[0]; s,_=act(b,'approve',staffId='RN-D01',reviewNote=''); seq,got=last(); assert s!=200 and seq>was,(b,kind,s)
                out.append({'批':name,'床':b,'欄':f,'錯法':kind,'應該':want,'稽核紀錄寫的':got})
            act(b,'edit',text=base)
    # 一份稿可能同時有兩個原因，例如混進來的句子也和本床來源相反。應該的那一類有列出就算對，多列的另外數。
    hit=lambda x:x['應該'] in x['稽核紀錄寫的'].split('、')
    total={n:{'份數':sum(x['批']==n for x in out),'列出正確的一類':sum(x['批']==n and hit(x) for x in out),'同時列了別類':sum(x['批']==n and hit(x) and x['稽核紀錄寫的']!=x['應該'] for x in out)} for n in ('攔錯實測','另外出的')}
    print(total,'只列待回查、沒有擋下的',skipped); [print('  不同',x) for x in out if x['稽核紀錄寫的']!=x['應該']][:20]
    json.dump({'日期':datetime.date.today().isoformat(),'版本':'4.3.0（12月29日傍晚重做管理後台，分享包解壓副本）','合計':total,'明細':out},open(os.path.join(HERE,'擋下原因核對.json'),'w',encoding='utf-8'),ensure_ascii=False,indent=1)
main()
