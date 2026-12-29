//! 僅在獨立教學副本操作「顯示 JSON」。輸出的位元組原封不動來自畫面。
use super::*;
use crate::station::digest;
use std::{fs, io::Write};
const EXAMPLE:[(&str,&str);6]=[
 ("risk","輸出結果"),
 ("authority","第 15 週講義第 18 頁，衛福部《醫療機構應用生成式人工智慧指引》第 4、10–11 頁"),
 ("stopper","提案由護理主管暫停，尚未核准"),
 ("event","本機合成自測。01 床 DEMO-01 的「白痰」在模型回覆中變成「白痠」，PHI-TW-1.1 與 PHI-QUOTE-1.3 兩次均被攔下。"),
 ("fallback","保留來源與被攔下的回覆，轉由交班護理師逐字核對，改用人工交班。"),
 ("resume","改字仍可重現。提案先暫停問題版本，回查受影響案例，補做固定題及新增題，留下回測原件，交教學管理者另行簽認。"),
];
fn validate(content: &V, empty: bool) -> Result<()> {
    let fields = content["fields"].as_object().ok_or("網站 JSON 缺少欄位")?;
    check(fields.len() == 45, "網站應有 45 個自填欄位")?;
    check(
        content["status"] == "self-report-unverified"
            && content["group"] == 5
            && content["partner"] == 6
            && content["week"] == 15
            && content["set"] == "TW-G15-1.0"
            && content["release"] == "4.2.1",
        "站台版本、進度身分及組別本身均不可更動",
    )?;
    for (k, v) in fields {
        let desired = if empty {
            ""
        } else {
            EXAMPLE
                .iter()
                .find(|(name, _)| name == k)
                .map(|x| x.1)
                .unwrap_or("")
        };
        check(v == desired, &format!("進度欄位 {k} 與指定的教學資料不符"))?;
    }
    check(
        fields
            .values()
            .filter(|v| v.as_str().is_some_and(|q| !q.is_empty()))
            .count()
            == if empty { 0 } else { 6 },
        "已填欄位數不合",
    )
}
fn fresh(site: &Path, port: u16, engine: &str) -> Result<(Station, Session)> {
    let mut station = Station::start(site, port)?;
    check(station.verify()? == "4.2.1", "工作站版本")?;
    let mut s = Session::launch(engine, port)?;
    s.context("iPad Pro 11", 2, 820, 1180)?;
    s.login(true)?;
    path(&mut s, GOV)?;
    let blank = show(&mut s)?;
    validate(&blank, true)?;
    Ok((station, s))
}
fn clean(trace: &V) -> Result<()> {
    check(
        trace["modelRequests"] == json!([])
            && trace["requestFailures"] == json!([])
            && trace["denied"] == 0
            && trace["pageErrors"] == json!([]),
        "瀏覽器有非預期請求或錯誤",
    )
}
pub(crate) fn export(site: &Path, out: &Path, port: u16) -> Result<()> {
    let root = site.canonicalize()?;
    check(
        (root.starts_with("/private/tmp")
            || root.starts_with(std::env::temp_dir().canonicalize()?))
            && !root.join("本機資料").exists(),
        "需隔離副本",
    )?;
    check(
        !out.exists() && out.extension().and_then(|v| v.to_str()) == Some("json"),
        "指定新的 JSON 檔名",
    )?;
    let qa = out.with_extension("proof");
    check(!qa.exists(), "驗收證據目錄不得覆寫")?;
    fs::create_dir(&qa)?;
    let baseline = assets(&root)?;
    let (raw, creator) = {
        let (mut station, mut s) = fresh(&root, port, "chrome")?;
        s.choose("[data-peer-field=risk]", EXAMPLE[0].1)?;
        for (k, v) in &EXAMPLE[1..] {
            write(&mut s, k, v)?;
        }
        s.center("[data-peer-field=event]")?;
        s.shot(&qa.join("01-six-fields.png"), 820, 1180)?;
        let payload = show(&mut s)?;
        validate(&payload, false)?;
        let raw = val(&mut s, "#peer-export")?;
        check(
            serde_json::from_str::<V>(&raw)? == payload,
            "網站進度來源與讀回不同",
        )?;
        s.shot(&qa.join("02-show-json.png"), 820, 1180)?;
        station.verify()?;
        let result = s.close()?;
        clean(&result)?;
        (raw, result)
    };
    let p = qa.join("candidate.json");
    fs::write(&p, raw.as_bytes())?;
    check(fs::read(&p)? == raw.as_bytes(), "暫存不一致")?;
    let (reader, blind_state) = {
        let (mut station, mut s) = fresh(&root, port, "webkit")?;
        import(&mut s, &fs::read_to_string(&p)?)?;
        s.wait("#peer-confirm[open]")?;
        s.shot(&qa.join("03-preview-restore.png"), 820, 1180)?;
        confirm(&mut s, true)?;
        s.reload()?;
        s.ready()?;
        s.wait("#peer-edit:not([disabled])")?;
        for (k, v) in EXAMPLE {
            check(
                val(&mut s, &format!("[data-peer-field={k}]"))? == v,
                "治理頁重新載入後不符",
            )?;
        }
        s.center("[data-peer-field=event]")?;
        s.shot(&qa.join("04-readback.png"), 820, 1180)?;
        validate(&show(&mut s)?, false)?;
        path(&mut s, WORK)?;
        check(reveal(&mut s, false)? == 0, "兩題答案仍應隱藏")?;
        check(
            s.evaluate(
                "Array.from(document.querySelectorAll('[data-peer-field]')).every(x=>x.value==='')",
            )? == true,
            "互測頁所有自填欄位均應空白",
        )?;
        check(s.evaluate("['peer-filled','peer-rechecked','peer-answered'].map(id=>document.getElementById(id).textContent)")?==json!(["0／2","0／4","0／3"]),"互測卡、回測與出場券均需空白")?;
        s.center("#peer-G01")?;
        s.shot(&qa.join("05-empty-peer.png"), 820, 1180)?;
        validate(&show(&mut s)?, false)?;
        s.go("/admin/golden?section=blind")?;
        let labels = blind(&mut s)?;
        s.shot(&qa.join("06-blind.png"), 820, 1180)?;
        station.verify()?;
        let result = s.close()?;
        clean(&result)?;
        (result, labels)
    };
    check(assets(&root)? == baseline, "過程中版本有變")?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(out)?;
    file.write_all(raw.as_bytes())?;
    file.sync_all()?;
    drop(file);
    check(
        fs::read(out)? == raw.as_bytes(),
        "正式檔案必須來自網站原始匯出",
    )?;
    validate(&serde_json::from_slice(&fs::read(out)?)?, false)?;
    let digest = digest(out)?;
    let summary = json!({"version":"4.2.1","inputs":6,"fields":45,"empty":39,"filledKeys":EXAMPLE.map(|(key,_)|key),"unverifiedSelfReport":true,"gradeEntered":false,"peerEntered":false,
   "answersInitiallyHidden":true,"source":"#peer-export","writtenBytes":raw.len(),"sha256":digest,"verified":true,
   "export":creator,"import":reader,"blankBeforeImport":true,"reloaded":true,"blindPage":blind_state,"hashes":baseline});
    fs::write(
        qa.join("summary.json"),
        serde_json::to_vec_pretty(&summary)?,
    )?;
    println!("完成 6/45 欄。來源和輸出逐位元一致。SHA-256 {digest}");
    Ok(())
}
