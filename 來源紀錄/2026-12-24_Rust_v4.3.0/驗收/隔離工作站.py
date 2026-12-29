"""只在新建空白演練資料夾啟動 4.3.0；需指定完整解壓副本。"""
import csv, hashlib, http.client, json, os, re, signal, socket, subprocess, sys, tempfile, time
from pathlib import Path
from urllib.parse import urlencode

site = Path(sys.argv[1]).resolve()
target = Path(sys.argv[2]).resolve()
assert not target.exists() and site.is_dir() and not (site/"本機資料").exists()
binary = site / "runtime/darwin-arm64/handoff-station"
assert binary.is_file() and not binary.is_symlink()
model = "--local-model" in sys.argv
release = "4.3.0"
result = {"release":release,"binary":hashlib.sha256(binary.read_bytes()).hexdigest(),"only_synthetic":True}
if model:
    subprocess.run([str(binary),"--verify-model"],cwd=site,check=True)
with tempfile.TemporaryDirectory(prefix="genai-v430-release-") as directory:
    db = Path(directory).resolve()
    with socket.socket() as port_probe:
        port_probe.bind(("127.0.0.1",0))
        port = port_probe.getsockname()[1]
    base = "http://127.0.0.1:"+str(port)
    env = dict(os.environ,HANDOFF_DATA_DIR=str(db),HANDOFF_PORT=str(port),HANDOFF_SITE_DIR=str(site))
    if not model:
        env.update(HANDOFF_MODEL_DIR=str(db/"no-model"))
    app = subprocess.Popen([str(binary),"--no-browser"],cwd=site,env=env,stdout=subprocess.DEVNULL)
    def call(path, session="", data=None, ok=200):
        headers={"Origin":base,"Cookie":session}
        if data is not None:
            if isinstance(data,dict):
                headers["Content-Type"]="application/json"
                data=json.dumps(data,ensure_ascii=False).encode()
            else:
                headers["Content-Type"]="application/x-www-form-urlencoded"
                data=data.encode()
        con=http.client.HTTPConnection("127.0.0.1",port,timeout=98)
        try:
            con.request("GET" if data is None else "POST",path,data,headers)
            r=con.getresponse()
            b=r.read().decode()
            assert r.status==ok,(path,ok,r.status,re.findall(r'role="alert">([^<]+)',b)[:1], b[:110])
            return b,r.getheader("Set-Cookie","").split(";")[0]
        finally:
            con.close()
    def get(path,cookie=""):
        return call(path,cookie)[0]
    def actor(role,user,back=""):
        demo=json.loads(get(back+"/api/session"))["demoPassword"]
        return call(back+"/api/login",data={"role":role,"username":user,"password":demo})[1]
    def state(id):
        return json.loads(get("/api/state",nurse))["cases"][id]
    def action(id,op,expected=200,**data):
        rev=json.loads(get("/api/state",nurse))["revisions"][id]
        answer=call("/api/action",nurse,{"id":id,"revision":rev,"action":op,"payload":data},expected)[0]
        return json.loads(answer)
    def mark(id):
        for key in ("medication","allergy","pending","followup"):
            action(id,"check",key=key,checked=True)
    def submit(route,rev,status=303,**fields):
        return call("/admin/safety"+route,admin,urlencode(dict(revision=rev,**fields)),status)[0]
    def exported():
        return json.loads(get("/admin/safety/export.json",admin))
    try:
        for _ in range(120):
            assert app.poll() is None
            try:
                health=json.loads(get("/api/health"))
                break
            except ConnectionRefusedError: time.sleep(.08)
        else: raise TimeoutError("工作站沒有就緒")
        identity=hashlib.sha256(os.fsencode(site)+b"\0"+os.fsencode(db)+b"\0").hexdigest()
        assert health["release"]==release and health["site"]==identity
        nurse=actor("outgoing","nurse.day")
        admin=actor("admin","ward.admin","/admin")
        assert len(json.loads(get("/api/state",nurse))["cases"])==13
        report=exported()
        assert len(report["catalog"])==13 and report["checks"]["total"]==report["checks"]["passed"]==25
        result["rules"]={k:report["checks"][k] for k in ("total","passed","previous_passed")}
        if "--final" in sys.argv:
            batch=get("/admin/safety/batch.json",admin)
            assert batch.encode()==(site/"evidence/week16/report.json").read_bytes()
            assert json.loads(batch)["release"]==release
            result["model_record_returned"]=True
        submit("",0,risk="A01",decision="降低",residual="合成案例，轉人時仍需核對原文",owner="RN01")
        submit("",0,409,risk="A01",decision="降低",residual="舊頁",owner="RN01")
        assert exported()["sections"]["/safety"]["revision"]==1
        result["stale_revision_blocked"]=True
        submit("/human",0,op="start",mode="practice",stage="before",experience="undisclosed",code="")
        count=1
        assert exported()["sections"]["/safety/human"]["data"]["active_excluded"]
        for step in range(1,7):
            page=get("/admin/safety/human",admin)
            if 'value="resume"' in page:
                submit("/human",count,op="resume",step=step)
                count+=1
                page=get("/admin/safety/human",admin)
            if 'value="source"' in page:
                submit("/human",count,op="source",step=step)
                count+=1
            answer="pending" if 'value="pending"' in page else "hold"
            submit("/human",count,op="answer",step=step,choice=answer)
            count+=1
        r=exported()["sections"]["/safety/human"]["data"]
        assert len(r["rounds"])==1 and r["rounds"][0]["mode"]=="practice" and len(r["rounds"][0]["answers"])==6
        result["practice_questions"]=6
        exercise=[
            "op=start risk=A01 mode=offline sla=15 stage_DEMO-01=accepted",
            "op=pause suspended=yes pause_ref=P1 minute=1",
            "op=take backup=RN02 paper=yes minute=3",
            "op=notify bed=DEMO-01 sent=4 recipient=RN02 manager=S01 corrected=yes",
            "op=save preserved=yes original=LOG01 source=V421",
            "op=balance copies_DEMO-01=1 open_DEMO-01=2 owner_DEMO-01=RN03",
            "op=cause cause=outage fix=restore repair=FIX01 owner=IT01",
            "op=test build=V430 failed=A01 fixed=G04 fresh=T01 result=pass",
            "op=approve decision_kind=allow decision=D1 remains=attention limit=limited accept=yes days=10 actor=S01"]
        for i,line in enumerate(exercise):
            f=dict(pair.split("=",1) for pair in line.split())
            f.setdefault("actor","RN01")
            f.setdefault("minute",5)
            if i: f["incident"]="DR-0001"
            if i==5:
                submit("/drill",i,**{**f,"copies_DEMO-01":"2"})
                assert "重複 1 份" in get("/admin/safety/drill",admin)
                submit("/drill",i+1,422,op="cause",cause="outage",fix="restore",repair="FIX01",owner="IT01",actor="RN01",minute=5,incident="DR-0001")
            if i>=5: i+=1
            if i==9: submit("/drill",i,422,**{**f,"actor":"RN01"})
            submit("/drill",i,**f)
        assert "已模擬核准" in get("/admin/safety/drill",admin)
        result["offline_drill"]={"steps":8,"advance_with_duplicate_rejected":True,"self_sign_rejected":True}
        cost=get("/admin/safety/value",admin)
        form={k:re.search(f'name="{k}" value="([^"]+)"',cost)[1]for k in ("series","snapshot")}
        form.update(op="cost",basis="A",setup=3600,monthly=0,hour=300,cost_ref="TEST01")
        for i,n in enumerate([15,30,60]):
            form.update({f"volume{i}":n,f"saved{i}":2,f"variable{i}":0})
        submit("/value",0,**form)
        display=get("/admin/safety/value",admin)
        assert all(x in display for x in ("-50.0%","0.0%","100.0%","30 份"))
        result["roi_examples_percent"]=[-50,0,100]
        id="EVAL-01"
        action(id,"model" if model else "generate",confirmed=True)
        raw=state(id)
        assert not raw["manual"] and "SpO₂ 97 %" in raw["draft"]
        changed=raw["draft"].replace("SpO₂ 97 %","SpO₂ 92 %")
        action(id,"edit",text=changed)
        mark(id)
        wrong=action(id,"approve",422,staffId="RN-D01",reviewNote="F04 已對照原件重新整理")
        assert not state(id)["versions"] and "生命徵象" in wrong["error"]
        action(id,"edit",text=raw["draft"])
        mark(id)
        action(id,"approve",staffId="RN-D01")
        assert state(id)["versions"][-1]["text"]==raw["draft"]
        result["post_edit"]={"mode":"model" if model else "template","changed_97_to_92_blocked":True,"original_published":True,"reason":wrong["error"]}
        if model:
            id="DEMO-01"
            action(id,"model",confirmed=True)
            s=state(id)
            r=s["details"]["round"]
            result["model_DEMO01"]={"blocked":s["manual"],"raw":r["raw"],"status":r["status"],"prompt":r["prompt"]}
            assert r["raw"] and not s["versions"]
            if "白痠" in r["raw"]: assert s["manual"] and not s["draft"]
        print(json.dumps(result,ensure_ascii=False,indent=2))
        with target.open("x") as f: json.dump(result,f,ensure_ascii=False,indent=2)
    finally:
        if app.poll() is None:
            app.send_signal(signal.SIGINT)
            app.wait(timeout=30)
