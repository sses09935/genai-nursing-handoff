"""Use the sealed 4.2.1 ZIP, a new test DB and an isolated 4.3.0 copy."""
from pathlib import Path
import hashlib,json,os,signal,socket,tempfile,time,http.client,subprocess,sys
from urllib.parse import urlencode

def sha(b):
    return hashlib.sha256(b).hexdigest()

old,new,out=map(lambda p:Path(p).resolve(),sys.argv[1:])
assert sha(old.read_bytes())=="aa0587a24125a20de3de5a83bcea3e16a9a9abd5a1a937b900cdbfbf53cc4d3a"
assert not out.exists() and not (new/"本機資料").exists()
with tempfile.TemporaryDirectory(prefix="handoff43-upgrade-") as d:
    tmp=Path(d).resolve()
    db=tmp/"synthetic"
    db.mkdir()
    subprocess.run(["/usr/bin/ditto","-x","-k",str(old),str(tmp)],check=True)
    before=None
    summary={}
    for root,version in [(tmp/"GenAI護理交接班系統","4.2.1"),(new,"4.3.0")]:
        with socket.socket() as s:
            s.bind(("127.0.0.1",0))
            port=s.getsockname()[1]
        settings=dict(os.environ,HANDOFF_SITE_DIR=str(root),HANDOFF_DATA_DIR=str(db),HANDOFF_MODEL_DIR=str(tmp/"empty"),HANDOFF_PORT=str(port))
        proc=subprocess.Popen([str(root/"runtime/darwin-arm64/handoff-station"),"--no-browser"],cwd=root,env=settings,stdout=subprocess.DEVNULL)
        def api(url,cookie="",payload=None):
            conn=http.client.HTTPConnection("127.0.0.1",port,timeout=15)
            try:
                headers={"Origin":"http://127.0.0.1:"+str(port),"Cookie":cookie,"Content-Type":"application/json"}
                conn.request("POST" if payload else "GET",url,body=json.dumps(payload).encode() if payload else None,headers=headers)
                resp=conn.getresponse()
                data=resp.read()
                assert resp.status==200,(url,resp.status)
                return data,resp.getheader("Set-Cookie","").split(";")[0]
            finally: conn.close()
        def role(name,user,prefix=""):
            secret=json.loads(api(prefix+"/api/session")[0])["demoPassword"]
            return api(prefix+"/api/login",payload=dict(role=name,username=user,password=secret))[1]
        try:
            for _ in range(150):
                assert proc.poll() is None
                try:
                    health=json.loads(api("/api/health")[0])
                    break
                except ConnectionRefusedError:time.sleep(.08)
            else: raise TimeoutError("找不到隔離工作站")
            assert health["site"]==sha(os.fsencode(root)+b"\0"+os.fsencode(db)+b"\0") and health["release"]==version
            admin=role("admin","ward.admin","/admin")
            # The ten synthetic evaluation beds and the 3 demo beds have no personal records.
            sender=role("outgoing","nurse.day")
            def load():return json.loads(api("/api/state",sender)[0])
            def act(op,**kwargs):
                payload=dict(id="EVAL-01",revision=load()["revisions"]["EVAL-01"],action=op,payload=kwargs)
                return json.loads(api("/api/action",sender,payload)[0])
            if before is None:
                act("generate",confirmed=True)
                for k in ["medication","pending","followup","allergy"]:act("check",key=k,checked=True)
                act("approve",staffId="RN-D01")
                before=load()
                assert len(before["cases"]["EVAL-01"]["versions"])==1
            else:
                current=load()
                assert before["revisions"]==current["revisions"] and before["cases"]==current["cases"]
                summary["same_beds"]=len(current["cases"])
                summary["preserved_versions"]=len(current["cases"]["EVAL-01"]["versions"])
            dash=api("/admin/dashboard",admin)[0].decode()
            # 12 月 29 日修訂後，課堂用的入口都在「驗收結果」。
            desk=api("/admin/class",admin)[0].decode() if version=="4.3.0" else dash
            assert "/admin/golden/peer" in desk and "/admin/triage" in dash
            if version=="4.3.0":
                assert "/admin/safety" in dash and "/admin/audit" in dash
            (out.parent/("dashboard-"+version+".html")).write_text(dash)
            summary[version]=sha((root/"runtime/darwin-arm64/handoff-station").read_bytes())
        finally:
            if proc.poll() is None:
                proc.send_signal(signal.SIGINT)
                proc.wait(timeout=20)
    with out.open("x") as fp:json.dump(summary,fp,ensure_ascii=False,indent=2)
    print(summary)
