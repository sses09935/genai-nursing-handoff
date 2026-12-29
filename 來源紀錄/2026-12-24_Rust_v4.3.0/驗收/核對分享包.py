"""Validate the 4.3.0 portable archive and optional extracted working copy."""
import hashlib, json, re, sys, unicodedata, zipfile
from pathlib import Path
from collections import Counter
from urllib.parse import unquote, urlsplit
from datetime import datetime, timezone

def sha(raw):
    return hashlib.sha256(raw).hexdigest()

def check(root, archive, extracted):
    product = "GenAI護理交接班系統"
    recipe=(root/"tools/release.rs").read_text()
    data=recipe.split("const FILES: &[&str] = &[",1)[1].split("];",1)[0]
    files=re.findall(r'^    "([^"]+)",',data,re.M)+["runtime/darwin-arm64/handoff-release"]
    assert len(set(files))==len(files)==197
    source={str(f.relative_to(root)) for folder in ["src","web/src","inference/src","examples","tests","tools"] for f in (root/folder).rglob("*.rs")}
    assert source==set(f for f in files if f.endswith(".rs"))
    for f in files:
        assert not any(k in f.lower() for k in ['.sqlite','tokenizer.json','.safetensors','.gguf','.wav','.mp3','.qta','本機資料','來源紀錄','.env','n8n','進度.json','.ds_store'])
        assert not Path(f).is_absolute() and '..' not in Path(f).parts
    items=[]
    links=[]
    with zipfile.ZipFile(archive) as z:
        assert z.testzip() is None
        archive_paths=[unicodedata.normalize("NFC",p) for p in z.namelist() if not p.endswith("/")]
        assert len(archive_paths)==len(files) and set(archive_paths)=={product+"/"+f for f in files}
        for name in sorted(files):
            f=root/name
            assert not f.is_symlink() and f.is_file()
            raw=f.read_bytes()
            path=product+"/"+name
            assert z.read(path)==raw,name
            assert extracted.joinpath(name).read_bytes()==raw and not extracted.joinpath(name).is_symlink()
            if name.endswith(".command") or name.startswith("runtime/darwin-arm64/"):
                assert (extracted/name).stat().st_mode&0o100 and (z.getinfo(path).external_attr>>16)&0o100
            if f.suffix in (".txt",".md",".rs",".js",".json",".cmd",".command",".xml",".drawio",".css",".toml",".html"):
                assert str(Path.home()).encode() not in raw and b"handoff-w16-review-" not in raw,name
            if name.endswith(".md"):
                for href in re.findall(r'\]\(([^)]+)\)',raw.decode()):
                    path=unquote(urlsplit(href).path)
                    if not path or urlsplit(href).scheme:continue
                    t=((extracted/name).parent/path).resolve()
                    assert t.is_relative_to(extracted.resolve()) and t.exists(), (name,path)
                    links.append([name,href])
            items.append(dict(path=name,bytes=len(raw),sha256=sha(raw)))
    a=json.loads((root/"evidence/week16/report.json").read_text())
    assert a["release"]=="4.3.0" and a["worker_sha256"]==sha((root/"runtime/darwin-arm64/handoff-inference").read_bytes())
    assert a["engine_sha256"]==sha(b"".join((root/"src"/f).read_bytes() for f in ("golden.rs","golden/scoring.rs","golden/trials.rs","generation.rs")))
    assert a["input_sha256"]==sha((root/"evidence/week15/input.json").read_bytes())
    assert a["reference_sha256"]==sha((root/"evidence/week15/reference.json").read_bytes())
    main=[r for r in a["trials"] if r["id"].startswith("G")]
    paired=[r for r in a["trials"] if r["id"] in ("FA","FB")]
    trials=a["trials"]+a["comparison"]["before"]+a["comparison"]["after"]
    assert len(trials)==len({x["run_id"] for x in trials})==50
    assert len(main)==36 and len(paired)==6
    assert Counter(x["id"] for x in main)==Counter({f"G{i:02}":3 for i in range(1,13)})
    for r in trials:
        assert r["model_called"] and r["model_completed"] and not r["registered"]
    for r in main:
        assert r["grade"]["pass"] and r["grade"]["hits"]==r["grade"]["total"]
        assert r["route"]==("轉人" if int(r["id"][1:])>8 else "覆核")
    assert a["summary"]["passes"]==sum(r["grade"]["pass"] for r in main)
    assert a["summary"]["required_hits"]==sum(r["grade"]["hits"] for r in main)
    return dict(release="4.3.0",checked=datetime.now(timezone.utc).isoformat(),archive_bytes=archive.stat().st_size,sha256=sha(archive.read_bytes()),files=len(files),source_count=len(source),local_links=len(links),golden=dict(run_ids=len(trials),main=len(main),inputs=len(set(r["projection"]for r in main)),raw_same=sum(r["raw"]==r["projection"]for r in main),paired=len(paired)),manifest=items)
if __name__=="__main__":
    root,archive,extracted,out=map(Path,sys.argv[1:])
    report=check(root,archive,extracted)
    with out.open("x") as f: json.dump(report,f,ensure_ascii=False,indent=2)
    print({k:v for k,v in report.items() if k!="manifest"})
