# 測一段稿件會被怎麼處理。只連本機測試站，不改任何程式或正式資料。PORT 環境變數指定測試站的埠。
#   probe.py 床號 --稿                          印出範本稿五欄與本床來源
#   probe.py 床號 欄位 --加 '一行字'             加在該欄最後一行
#   probe.py 床號 欄位 --換 '原字' '新字'        換掉該欄的字
#   probe.py 床號 --批 檔.json                  一次測很多筆，檔案是 [[欄位,"加","字"],[欄位,"換","原","新"],…]
# 後面加 --發布 '說明欄的字' 會真的按發布，印出結果和接班者看到的差異清單，然後撤回並還原範本稿。
import http.client,json,re,sys,html,os
PORT=int(os.environ.get('PORT','18980')); LAB='ISBAR'
def call(m,p,b=None,ck=''):
    c=http.client.HTTPConnection('127.0.0.1',PORT,timeout=60); c.request(m,p,None if b is None else json.dumps(b),{'Origin':f'http://127.0.0.1:{PORT}','Cookie':ck,'Content-Type':'application/json'}); r=c.getresponse(); d=r.read().decode('utf-8','replace'); s=(r.getheader('Set-Cookie') or '').split(';')[0]; c.close(); return r.status,d,s
def login(role):
    h=call('GET',f'/login?role={role}')[1]; u,p=re.search(r'data-demo-user="([^"]+)" data-demo-pass="([^"]+)"',h).groups(); return call('POST','/api/login',{'role':role,'username':u,'password':html.unescape(p)})[2]
O=login('outgoing')
def st(): return json.loads(call('GET','/api/state',ck=O)[1])
def act(bed,op,ck=None,**kw):
    s,b,_=call('POST','/api/action',{'id':bed,'revision':st()['revisions'][bed],'action':op,'payload':kw},ck or O); d=json.loads(b); return s,(d.get('error') or d).get('message') if isinstance(d.get('error') or d,dict) else str(d)[:200]
def ready(bed):
    c=st()['cases'][bed]
    if c['phase']=='receive': act(bed,'recall',text='測試後還原')
    if c['phase']=='prepare':
        if not c.get('resolved',True): act(bed,'resolve')
        act(bed,'generate',confirmed=True)
    c=st()['cases'][bed]; assert c['phase']=='review',(bed,c['phase']); base=(c.get('initialGeneratedDraft') or {}).get('text') or c['draft']; return base,c
def split(t):
    out={}; cur=None
    for l in t.split('\n'):
        m=re.match(r'([ISBAR])｜(.*)$',l)
        if m: cur=m[1]; out[cur]=[m[2]]
        elif cur: out[cur].append(l)
    return {k:'\n'.join(v).rstrip('\n') for k,v in out.items()}
def join(t,f): # 沿用原稿的標題格式
    out=[]; p=re.split(r'(?m)^(?=[ISBAR]｜)',t); 
    for seg in p:
        m=re.match(r'([ISBAR])｜([^\n]*)\n?',seg)
        if not m: out.append(seg); continue
        body=seg[m.end():].rstrip('\n'); new=f.get(m[1]); out.append(f'{m[1]}｜{m[2]}\n'+(new if new is not None else body)+'\n\n')
    return ''.join(out).rstrip('\n')
def bodies(t):
    return {m[1]:m[2].rstrip('\n') for m in re.finditer(r'(?ms)^([ISBAR])｜[^\n]*\n(.*?)(?=^[ISBAR]｜|\Z)',t)}
def edit(base,field,how,*w):
    b=bodies(base)[field]
    if how=='加': new=b+'\n'+w[0]
    else: assert w[0] in b,('該欄沒有這段字',w[0]); new=b.replace(w[0],w[1],1)
    return join(base,{field:new})
def check(bed,text):
    s,b,_=call('POST','/api/check-draft',{'id':bed,'text':text},O); d=json.loads(b); return d.get('issues',d),d.get('pending',[])
def show(bed,base,field,how,*w):
    try: t=edit(base,field,how,*w)
    except AssertionError as e: print('×',e); return None
    i,p=check(bed,t); print(f'[{field} {how} {" → ".join(w)}]'); print('   擋下：'+(' '.join(i) if i else '沒有')); print('   代號：'+(' ／ '.join(p) if p else '沒有')); return t
if __name__=='__main__':
    a=sys.argv[1:]; note=None
    if '--發布' in a: k=a.index('--發布'); note=a[k+1]; a=a[:k]
    bed=a[0]; base,c=ready(bed)
    if a[1]=='--稿':
        print(base); print('\n來源'); [print(f"{s['id']} {s['time']} {s['title']}：{s['text']}") for s in c['sources']]; sys.exit()
    if a[1]=='--批':
        for r in json.load(open(a[2],encoding='utf-8')): show(bed,base,r[0],r[1],*r[2:])
        sys.exit()
    t=show(bed,base,a[1],a[2].lstrip('-'),*a[3:])
    if t and note is not None:
        print('存稿',act(bed,'edit',text=t)); [act(bed,'check',key=k,checked=True) for k in('medication','allergy','pending','followup')]; s,m=act(bed,'approve',staffId='RN-D01',reviewNote=note); print('按發布',s,m if s!=200 else '已發布')
        if s==200:
            h=call('GET',f'/case/{bed}',ck=login('incoming'))[1].split('已發布版本')[0]; m=re.search(r'這一版和來源不同的地方.*?</details>',h,re.S); print('接班者看到：',re.sub(r'\s+',' ',re.sub(r'<[^>]+>',' ',html.unescape(m[0]))) if m else '沒有差異清單'); print('撤回',act(bed,'recall',text='測試後還原'))
        act(bed,'edit',text=base)
