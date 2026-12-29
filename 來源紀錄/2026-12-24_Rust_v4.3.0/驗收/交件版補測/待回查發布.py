"""待回查發布：攔錯實測裡列出待回查的 12 份（都是整句漏掉），實際送出發布。
先不寫依據送一次，再寫依據送一次，並用接班者的帳號打開那一床，看不看得到依據。只連本機教學站。
用法：PORT=埠 python3 待回查發布.py。要用空白資料的工作站，跑完會撤回並還原每一份稿。"""
import os,sys,json,re,datetime; os.environ.setdefault('PORT','18980'); sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from probe import *
HERE=os.path.dirname(os.path.abspath(__file__)); CITE=re.compile(r'(［[^］]*］|\[[^\]]*\])'); WHY='這句本班已經口頭交代，下一班不必追蹤'
def missing(base,f,core):
    """照攔錯實測的做法，拿掉那一句。整行沒有其他字時，連同來源代碼一起拿掉。"""
    lines=bodies(base)[f].split('\n'); i=next(i for i,l in enumerate(lines) if core in l); new=lines[i].replace(core,'',1)
    return join(base,{f:'\n'.join(lines[:i]+([new] if CITE.sub('',new).strip() else [])+lines[i+1:])})
def now(bed): c=st()['cases'][bed]; return c['phase'],len(c['versions'])
def main():
    rows=[r for r in json.load(open(os.path.join(HERE,'攔錯實測.json'),encoding='utf-8'))['明細'] if r['結果']=='列出待回查']; out=[]; inc=login('incoming')
    for r in rows:
        bed=r['床']; base,_=ready(bed); t=missing(base,r['欄'],r['原句']); issues,pending=check(bed,t); codes=[re.match(r'[A-Z]\d+',p)[0] for p in pending]
        s,m=act(bed,'edit',text=t); assert s==200,m
        for k in ('medication','allergy','pending','followup'): act(bed,'check',key=k,checked=True)
        before=now(bed); s1,m1=act(bed,'approve',staffId='RN-D01',reviewNote=''); mid=now(bed)
        note='\n'.join(f'{c} {WHY}' for c in codes); s2,m2=act(bed,'approve',staffId='RN-D01',reviewNote=note); after=now(bed)
        seen=WHY in re.sub(r'\s+','',html.unescape(re.sub(r'<[^>]+>',' ',call('GET',f'/case/{bed}',ck=inc)[1]))) if after[0]=='receive' else False
        out.append({'床':bed,'欄':r['欄'],'漏掉的句子':r['原句'],'直接擋下的錯':len(issues),'待回查代號':codes,'沒寫依據':'沒有發布' if s1!=200 and mid==before else '發布了','沒寫依據時的訊息':m1,'寫了依據':'已發布' if s2==200 and after==('receive',before[1]+1) else '沒有發布：'+str(m2),'接班者看得到依據':seen})
        print(bed,r['欄'],codes,'｜沒寫依據',out[-1]['沒寫依據'],'｜寫了依據',out[-1]['寫了依據'],'｜接班者看得到依據',seen)
        if after[0]=='receive': act(bed,'recall',text='測試後還原')
        act(bed,'edit',text=base)
    n=len(out); total={'份數':n,'沒寫依據時沒有發布':sum(x['沒寫依據']=='沒有發布' for x in out),'寫了依據後發布成功':sum(x['寫了依據']=='已發布' for x in out),'接班者看得到依據':sum(x['接班者看得到依據'] for x in out)}
    print(total); json.dump({'日期':datetime.date.today().isoformat(),'版本':'4.3.0（12月29日傍晚重做管理後台，分享包解壓副本）','依據寫法':'代號加一句理由，例如「W01 '+WHY+'」','合計':total,'明細':out},open(os.path.join(HERE,'待回查發布.json'),'w',encoding='utf-8'),ensure_ascii=False,indent=1)
main()
