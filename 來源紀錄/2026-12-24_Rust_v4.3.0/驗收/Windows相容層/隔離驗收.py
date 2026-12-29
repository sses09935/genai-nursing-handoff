"""CrossOver/macOS x64 test for the exact 4.3.0 teaching ZIP.
Pass only the original ZIP path. Writes exclusively in a fresh temporary
workspace (plus the associated private Wine socket). Prints a JSON receipt.
This does not require a logged-in user account or a pre-existing bottle.
"""
from pathlib import Path
from io import StringIO, BytesIO
import csv
import datetime
import hashlib
import html
import http.client
import json
import os
import plistlib
import re
import socket
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.parse
import uuid
import zipfile

if not __debug__:
    raise RuntimeError("This acceptance check requires assertions.")
if len(sys.argv) != 2 or sys.platform != "darwin":
    raise SystemExit("Use python3 -I -B <script.py> <v4.3.0 ZIP> on macOS with CrossOver.")
archive=Path(sys.argv[1])
archive_hash="79ecd1929c60fc8fe24f740292e53873e91a771a24aa5a3a3c22fb917e264a95"
def sha(raw):
    return hashlib.sha256(raw).hexdigest()
assert archive.is_file() and not archive.is_symlink()
archive_bytes=archive.read_bytes()
assert sha(archive_bytes)==archive_hash,"The release is different. Do not execute it with this test."
app_root=Path("/Applications/CrossOver.app/Contents")
cx=app_root/"SharedSupport/CrossOver/bin"
cx_version=plistlib.loads((app_root/"Info.plist").read_bytes())["CFBundleShortVersionString"]
assert cx_version=="26.3","This bottle setup was verified with CrossOver 26.3 only."
setup=cx.parent/"share/crossover/bottle_templates/win10_64/setup"
assert setup.is_file() and (cx/"wine").is_file() and Path("/usr/bin/sandbox-exec").is_file()

# Each invocation owns a new private home, bottle, and scratch directory.
# The CrossOver template only initializes its own registry and virtual drive.
t=Path(tempfile.mkdtemp(dir="/private/tmp",prefix="handoff430-"))
assert t.resolve()==t
for part in ["home","tmp","b","managed"]:
    (t/part).mkdir()
name="W430-"+t.name.split("-")[-1].upper()
b=t/"b"/name
b.mkdir(mode=0o700)
assert b.resolve()==b and b.stat().st_uid==os.getuid() and not any(b.iterdir())
ipc=Path(f"/private/tmp/.wine-{os.getuid()}")
server=ipc/f"server-{b.stat().st_dev:x}-{b.stat().st_ino:x}"
assert not ipc.is_symlink() and not server.is_symlink() and not server.exists()
assert not ipc.exists() or (ipc.stat().st_uid==os.getuid() and ipc.stat().st_mode & 0o077 == 0)
env=dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin",HOME=str(t/"home"),TMPDIR=str(t/"tmp")+"/",
         CX_BOTTLE_PATH=str(t/"b"),CX_MANAGED_BOTTLE_PATH=str(t/"managed"),CX_BOTTLE=name,
         WINEDEBUG="-all",LANG="en_US.UTF-8",LC_ALL="en_US.UTF-8",CFFIXED_USER_HOME=str(t/"home"))
policy=f"""(version 1)(allow default)
(deny network*)
(allow network* (local unix-socket) (remote unix-socket) (local ip "localhost:*") (remote ip "localhost:*"))
(deny file-write*)
(allow file-write* (subpath "{t}") (literal "/dev/null") (literal "/dev/tty"))
(allow file-write-create (literal "{ipc}"))
(allow file-write* (subpath "{server}"))
"""
wrap=["/usr/bin/sandbox-exec","-p",policy]
wine=wrap+[str(cx/"wine"),"--bottle",name,"--scope","private","--no-gui","--wait"]
subprocess.run(wrap+[str(setup),"--create"],env={**env,"CX_ROOT":str(cx.parent),"WINEPREFIX":str(b)},
               cwd=t,stdin=subprocess.DEVNULL,capture_output=True,timeout=110,check=True)
assert (b/"drive_c").is_dir() and (b/"system.reg").is_file()
win_ver=subprocess.run(wine+["cmd.exe","/d","/c","ver"],env=env,cwd=t,stdin=subprocess.DEVNULL,
                       capture_output=True,text=True,errors="replace",timeout=40,check=True).stdout.strip()
assert re.search(r"10\.0\.\d+",win_ver)

def listing(root):
    return {p.relative_to(root).as_posix():sha(p.read_bytes()) for p in root.rglob("*") if p.is_file()}
manifest={}
product="GenAI護理交接班系統"
src=t/product
with zipfile.ZipFile(BytesIO(archive_bytes)) as z:
    for item in z.infolist():
        if item.is_dir():
            continue
        rel=Path(item.filename).relative_to(product)
        assert not rel.is_absolute() and ".." not in rel.parts and rel.as_posix() not in manifest
        assert (item.external_attr>>16)&0o170000 != 0o120000
        raw=z.read(item)
        dest_file=src/rel
        dest_file.parent.mkdir(parents=True,exist_ok=True)
        with dest_file.open("xb") as output:
            output.write(raw)
        manifest[rel.as_posix()]=sha(raw)
assert len(manifest)==197 and listing(src)==manifest
assert 'version = "4.3.0"' in (src/"Cargo.toml").read_text()
assert not any(p.endswith((".sqlite3",".db",".wav",".gguf")) for p in manifest)
assert all(key in manifest for key in ["runtime/win-x64/handoff-station.exe","啟動GenAI護理交接班系統.cmd","station.css","handoff_web_bg.wasm"])
exe=(src/"runtime/win-x64/handoff-station.exe").read_bytes()
off=int.from_bytes(exe[60:64],"little")
assert exe[:2]==b"MZ" and exe[off:off+6]==b"PE\0\0\x64\x86"
suffix=uuid.uuid4().hex[:8]
short="GenAI-430-"+suffix
dest=b/"drive_c"/short
assert not dest.exists() and dest.resolve()==dest and dest.is_relative_to(t)
shutil.copytree(src,dest)
assert listing(dest)==manifest
with socket.socket() as sock:
 sock.bind(("127.0.0.1",0))
 port=sock.getsockname()[1]
drive="C:\\"+short
env.update(HANDOFF_SITE_DIR=drive,HANDOFF_DATA_DIR=drive+r"\QA-Data",HANDOFF_SPEECH_DIR=drive+r"\QA-Speech",HANDOFF_MODEL_DIR=drive+r"\QA-Model",HANDOFF_TEACHING_AUDIO=drive+r"\QA-Audio",HANDOFF_PORT=str(port))
cmd=drive+r"\啟動GenAI護理交接班系統.cmd"
report={"schema":"GENAI-430-compat","at_start":datetime.datetime.now(datetime.timezone.utc).isoformat(),"environment":"macOS CrossOver 26.3 Windows 10 x64 CLI via isolated bottle, local HTTP, no browser","files_compared":len(manifest),"win_exe_sha256":manifest["runtime/win-x64/handoff-station.exe"],"launcher_sha256":manifest["啟動GenAI護理交接班系統.cmd"],"model_invocations":0,"synthetic_only":True}
report.update(archive_sha256=archive_hash, windows_version=win_ver)
log=t/(short+".log")
def call(url,login="",form=None,expected=200,timeout=12):
 assert url.startswith("/") and not url.startswith("//")
 cxn=http.client.HTTPConnection("127.0.0.1",port,timeout=timeout)
 try:
  hdr={"Connection":"close"}
  if login:hdr["Cookie"]=login
  data=None
  if form is not None:
   data=urllib.parse.urlencode(form)
   hdr.update({"Content-Type":"application/x-www-form-urlencoded","Origin":f"http://127.0.0.1:{port}"})
  cxn.request("POST" if form is not None else "GET",url,data,hdr)
  r=cxn.getresponse()
  body=r.read()
  assert r.status==expected,(url,r.status,expected)
  return body,r.headers
 finally:cxn.close()
def page(path,login=""):return call(path,login)[0].decode()
def get(path,login=""):return json.loads(page(path,login))
def login(role):
 path="/admin/login" if role in ["admin","system"] else "/login"
 body=page(path+"?role="+role)
 assert "data-fill-demo" in body
 label=lambda k:html.unescape(re.search('data-demo-'+k+'="([^"]+)"',body).group(1))
 user=label("user")
 _,hdr=call(path,form={"username":user,"password":label("pass"),"role":role},expected=303)
 assert hdr["Location"] in ["/admin/dashboard","/overview"]
 return hdr["Set-Cookie"].split(";")[0],user
def local_workshop():
 expected=set()
 for p in [drive,"\\\\?\\"+drive]:
  expected.add(sha((p+"\x00"+p+"\\QA-Data\x00").encode()))
 for _ in range(180):
  if app.poll() is not None:raise RuntimeError("exited before health")
  try: h=get("/api/health")
  except (OSError,http.client.HTTPException):
   time.sleep(.35)
   continue
  assert h["app"]=="handoff-station" and h["release"]=="4.3.0" and h["site"] in expected and h["apiVersion"]==1,("unexpected service",h.get("release"),h.get("site") in expected)
  assert (dest/"QA-Data/handoff-v4.sqlite3").is_file()
  break
 else:raise RuntimeError("health timeout")
 report.update(release=h["release"],site_id_matched=True,fresh_database=True)
 print("health OK",file=sys.stderr,flush=True)
 for fn in ["handoff_web.js","handoff_web_bg.wasm","station.css"]:
  assert sha(call("/"+fn)[0])==manifest[fn]
 report["public_assets"]=3
 admin,user=login("admin")
 staff,_=login("outgoing")
 assert len(get("/api/state",staff)["cases"])==13
 report["beds"]=13
 for zone,label in [("","風險登錄"),("/checks","例外驗證"),("/drill","事故演練"),("/human","人因盲測"),("/value","試行與效益")]:
  assert label in page("/admin/safety"+zone,admin),zone
 report["workshop_pages"]=5
 before=get("/admin/safety/export.json",admin)
 assert before["release"]=="4.3.0"
 assert before["checks"]["passed"]==before["checks"]["total"] and before["checks"]["total"]>0
 report["challenges"]={k:before["checks"][k]for k in ["previous_passed","passed","total"]}
 report["risks"]=len(before["catalog"])
 assert report["risks"]==13
 assert "evidence/week16/report.json" in manifest
 if "evidence/week16/report.json" in manifest:
  raw=call("/admin/safety/batch.json",admin)[0]
  assert sha(raw)==manifest["evidence/week16/report.json"]
  report["embedded_report_verified"]=True
 print("workshop",report["challenges"],file=sys.stderr,flush=True)
 unsafe={"revision":0,"risk":"P01","decision":"接受","owner":"QA-W","residual":"測試版本不明"}
 call("/admin/safety",admin,unsafe,422)
 action={**unsafe,"decision":"降低"}
 call("/admin/safety",admin,action,303)
 call("/admin/safety",admin,action,409)
 section=get("/admin/safety/export.json",admin)["sections"]["/safety"]
 assert section["revision"]==1 and section["data"]["P01"][0]["decision"]=="降低"
 report["risk_saved_and_read_back"]=True
 report["invalid_or_stale_blocked"]=[422,409]
 path="/case/EVAL-01"
 rev=get("/api/state",staff)["revisions"]["EVAL-01"]
 _,hdr=call(path+"/action",staff,{"action":"generate","revision":rev,"confirmed":"true"},303)
 assert "?msg=" in hdr["Location"],hdr["Location"]
 rendered=page(path,staff)
 assert rendered.count("data-isbar-field=")==5
 report["isbar_fields"]=5
 p="/admin/governance"
 def gate(action,seq,ok=True,**k):
  _,hdr=call(p,admin,dict(engine="template",case="EVAL-02",action=action,seq=seq,reason="Windows 合成驗證，已核對原件",**k),303)
  assert ("?msg=" if ok else "?err=") in hdr["Location"], (action,urllib.parse.unquote(hdr["Location"]))
 gate("pause",0)
 assert get("/admin/api/engines",admin)["template"]=="paused"
 gate("retest",1,tester="QA-X")
 assert "W16-N1" in page(p,admin)
 assert get("/admin/api/engines",admin)["template"]=="tested"
 accept=dict(accepted="yes",residualRisk="範本仍需逐床核對，交班者重核",fixedEvidence="固定對照已覆核",freshEvidence="W16-N1 獨立題已核對",signed="yes",confirm=user)
 gate("resume",2,False,reviewer="qa-x",**accept)
 assert get("/admin/api/engines",admin)["template"]=="tested"
 gate("resume",2,reviewer="QA-Y",**accept)
 assert get("/admin/api/engines",admin)["template"]=="active"
 report["template_gate"]=["paused","tested","same_reviewer_blocked","active"]
 print("governance OK",file=sys.stderr,flush=True)
 assert all(sha((dest/p).read_bytes())==s for p,s in manifest.items())
 report["unchanged_distribution"]=True
def local_pids():
 proc=subprocess.run(wine+["tasklist.exe","/FO","CSV","/NH"],cwd=dest,env=env,stdin=subprocess.DEVNULL,capture_output=True,timeout=25,check=True)
 rows=csv.reader(StringIO(proc.stdout.decode("utf-8",errors="replace")))
 commands={}
 for row in rows:
  if len(row)>=2 and row[0].lower() in ["cmd.exe","handoff-station.exe"]:
   commands.setdefault(row[0].lower(),[]).append(int(row[1]))
 return commands
def shutdown():
 def stop_single(command,pids):
  assert len(pids)==1 and pids[0]>1
  marker=cmd if command=="cmd.exe" else drive+r"\runtime\win-x64\handoff-station.exe"
  ps=subprocess.check_output(["/bin/ps","-Ao","command="],text=True,errors="replace").splitlines()
  assert any(marker.lower() in line.lower() and "--no-browser" in line for line in ps), "No verified launcher or binary path"
  subprocess.run(wine+["taskkill.exe","/PID",str(pids[0]),"/F"],env=env,cwd=dest,stdin=subprocess.DEVNULL,capture_output=True,check=True,timeout=30)
 if app.poll() is None:
  ids=local_pids()
  if ids.get("handoff-station.exe"): stop_single("handoff-station.exe",ids["handoff-station.exe"])
  try: app.wait(timeout=3)
  except subprocess.TimeoutExpired:
   again=local_pids()
   assert not again.get("handoff-station.exe") and again.get("cmd.exe")==ids.get("cmd.exe")
   if again.get("cmd.exe"): stop_single("cmd.exe",again["cmd.exe"])
   app.wait(timeout=15)
 with socket.socket()as sock:
  sock.settimeout(.5)
  assert sock.connect_ex(("127.0.0.1",port))!=0
 report["trial_station_closed"]=True
with log.open("xb") as out:
 app=subprocess.Popen(wine+["cmd.exe","/d","/c",cmd,"--no-browser"],env=env,cwd=dest,stdin=subprocess.DEVNULL,stdout=out,stderr=subprocess.STDOUT)
 print("isolated station started",file=sys.stderr,flush=True)
 try:
  local_workshop()

 finally:
  shutdown()
assert report["trial_station_closed"]
report["passed"]=True
print(json.dumps(report,ensure_ascii=False,indent=2))
