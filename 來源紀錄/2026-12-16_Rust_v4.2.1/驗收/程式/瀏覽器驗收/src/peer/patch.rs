//! 4.2.1 才有的本機進度統計及原生選檔。整個過程只使用合成資料。
use super::*;
use crate::station::digest;
use std::{fs, io::Write};
const OLD: &[u8] = include_bytes!("../../fixtures/governance-4.2.0.json");
const OLD_HASH: &str = "7f8bbd91604f8e881c78516fbbc23eaa95023375d9f87e46ae62bb450cda44ed";
const DESK: &str = "/admin/dashboard#local-work";

pub(crate) fn read_dashboard(s: &mut Session) -> Result<V> {
    s.wait("[data-peer-dashboard]")?;
    s.wait_for("document.querySelector('[data-peer-dashboard] [data-progress=cards]')?.textContent?.includes('／')","管理台已讀取進度")?;
    let result=s.evaluate(r#"(()=>{
        const p=document.querySelector('[data-peer-dashboard]');
        return {counts:['cards','recheck','governance','ticket'].map(k=>p.querySelector('[data-progress='+k+']')?.textContent),
          status:p.querySelector('[data-progress=status]')?.innerText,label:p.innerText};
    })()"#)?;
    let label = result["label"].as_str().ok_or("管理台進度缺少內容")?;
    let old: V = serde_json::from_slice(OLD)?;
    check(
        ![FIRST, SECOND, CHANGED, INITIAL_EVENT, NEXT_EVENT]
            .iter()
            .any(|key| label.contains(key))
            && !old["fields"]
                .as_object()
                .ok_or("缺少治理欄位")?
                .values()
                .filter_map(V::as_str)
                .any(|key| key.chars().count() > 10 && label.contains(key)),
        "進度區不可帶出自填文字",
    )?;
    Ok(json!({"counts":result["counts"],"status":result["status"],"freeText":false}))
}
fn expected_dashboard(data: &V, governance: usize, practice: bool) -> bool {
    let status = if practice {
        "未計為同學實測"
    } else {
        "尚未選擇活動來源"
    };
    data["counts"] == json!(["0／2", "0／4", format!("{governance}／7"), "0／3"])
        && data["status"]
            .as_str()
            .is_some_and(|v| v.contains(status) && v.contains("正式網站進度未核對"))
        && data["freeText"] == false
}
pub(super) fn dashboard(s: &mut Session, governance: usize, practice: bool) -> Result<V> {
    s.go(DESK)?;
    let data = read_dashboard(s)?;
    check(
        expected_dashboard(&data, governance, practice),
        &format!("管理台讀回本機填表進度有誤 {data}"),
    )?;
    Ok(data)
}
fn save(file: &Path, bytes: &[u8]) -> Result<()> {
    fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(file)?
        .write_all(bytes)?;
    check(fs::read(file)? == bytes, "寫出教學輸入檔時內容改變")
}
fn picker(
    s: &mut Session,
    path: &Path,
    source: &str,
    governance: usize,
    accept: bool,
) -> Result<()> {
    s.center("#peer-file")?;
    s.select_peer_file(path)?;
    s.wait("#peer-confirm[open]")?;
    let info = s.evaluate("document.querySelector('#peer-preview').innerText")?;
    let info = info.as_str().ok_or("無進度預覽內容")?;
    check(
        info.contains(&format!("來源版本 {source}"))
            && info.contains(&format!("治理 {governance}／7"))
            && info.contains("互測卡 0／2")
            && info.contains("回測 0／4")
            && info.contains("出場券 0／3"),
        &format!("檔案來源及填寫進度有誤 {info}"),
    )?;
    check(val(s, "#peer-file")?.is_empty(), "讀完檔案後應可重新選取")?;
    confirm(s, accept)
}
pub(super) fn native_roundtrip(s: &mut Session, dir: &Path, changed: &V) -> Result<V> {
    let old: V = serde_json::from_slice(OLD)?;
    let p0 = dir.join("previous.json");
    let p1 = dir.join("current.json");
    let bad = dir.join("unsupported.json");
    save(&p0, OLD)?;
    check(digest(&p0)? == OLD_HASH, "舊版合成治理原件不符")?;
    let current = val(s, "#peer-export")?;
    let current_doc: V = serde_json::from_str(&current)?;
    check(
        current_doc["fields"] == changed["fields"] && current_doc["release"] == "4.2.1",
        "選檔前進度已改變",
    )?;
    save(&p1, current.as_bytes())?;
    let mut invalid = current_doc.clone();
    invalid["release"] = json!("unsupported");
    save(&bad, &serde_json::to_vec(&invalid)?)?;
    let before = dashboard(s, 1, true)?;
    path(s, WORK)?;
    s.wait("#peer-file[type=file]")?;
    check(
        s.evaluate("document.querySelector('#peer-file').accept")? == ".json,application/json",
        "進度限用 JSON",
    )?;
    s.center("#peer-file")?;
    s.select_peer_file(&bad)?;
    s.wait_for(
        "document.querySelector('#peer-message').textContent.includes('版號')",
        "不接受無效的進度版本",
    )?;
    check(s.count("#peer-confirm[open]")? == 0, "錯誤版本不得出現確認")?;
    verify_book(s, changed)?;
    picker(s, &p0, "4.2.0", 6, false)?;
    verify_book(s, changed)?;
    picker(s, &p0, "4.2.0", 6, true)?;
    verify_book(s, &old)?;
    reveal(s, false)?;
    let historic = dashboard(s, 6, false)?;
    path(s, GOV)?;
    verify_book(s, &old)?;
    picker(s, &p1, "4.2.1", 1, true)?;
    verify_book(s, changed)?;
    let after = dashboard(s, 1, true)?;
    Ok(
        json!({"sourceVersions":["4.2.0","4.2.1"],"rejectedUnsupported":true,"sameFileTwice":true,
        "cancelPreserved":true,"fieldsCompared":45,"dashboardBefore":before,"dashboardLegacy":historic,"dashboardAfter":after,
        "oldSha256":OLD_HASH,"currentSha256":digest(&p1)?,"badSha256":digest(&bad)?,"fileSelections":4,"nativeDialog":false}),
    )
}

pub(crate) fn verify_files(root: &Path, row: &V, steps: &[V]) -> Result<()> {
    let first = &steps[0]["observed"];
    check(
        expected_dashboard(&first["emptyDashboard"], 0, false),
        "初始管理台統計有誤",
    )?;
    let response = &first["reportResponse"];
    check(
        response["status"] == 200
            && response["release"] == "4.2.0"
            && response["trials"] == 42
            && response["denominator"] == 36
            && response["attachment"] == true,
        "凍結版試跑報表或分母有誤",
    )?;
    let data = &steps[17]["observed"]["nativeFiles"];
    check(
        data["sourceVersions"] == json!(["4.2.0", "4.2.1"])
            && data["cancelPreserved"] == true
            && data["rejectedUnsupported"] == true
            && data["sameFileTwice"] == true
            && data["fileSelections"] == 4
            && data["fieldsCompared"] == 45
            && data["nativeDialog"] == false,
        "原生選檔驗收不足",
    )?;
    check(
        expected_dashboard(&data["dashboardBefore"], 1, true)
            && expected_dashboard(&data["dashboardLegacy"], 6, false)
            && expected_dashboard(&data["dashboardAfter"], 1, true),
        "清空或選檔後進度不符",
    )?;
    let folder = root.join("peer-files").join(format!(
        "{}-{}",
        row["engine"].as_str().ok_or("缺引擎")?,
        row["profile"].as_str().ok_or("缺尺寸")?
    ));
    check(
        folder.canonicalize()? == folder && folder.parent().and_then(Path::parent) == Some(root),
        "選檔原件目錄不符",
    )?;
    for (name, key, release) in [
        ("previous.json", "oldSha256", "4.2.0"),
        ("current.json", "currentSha256", "4.2.1"),
        ("unsupported.json", "badSha256", "unsupported"),
    ] {
        let f = folder.join(name);
        check(
            f.canonicalize()? == f && digest(&f)? == data[key] && data["oldSha256"] == OLD_HASH,
            "本機原件或匯入檔雜湊不符",
        )?;
        let v: V = serde_json::from_slice(&fs::read(&f)?)?;
        check(
            v["release"] == release && v["fields"].as_object().is_some_and(|all| all.len() == 45),
            "進度版本或欄位數錯誤",
        )?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_teaching_only() {
        let doc: V = serde_json::from_slice(OLD).unwrap();
        let fields = doc["fields"].as_object().unwrap();
        assert_eq!(doc["release"], "4.2.0");
        assert_eq!(fields.len(), 45);
        assert_eq!(fields.values().filter(|v| **v != "").count(), 6);
        assert_eq!(doc["fields"]["activity"], "");
        assert_eq!(doc["fields"]["g09_actual"], "");
    }
    #[test]
    fn desk_excludes_actual_peer() {
        let mut v = json!({"counts":["0／2","0／4","6／7","0／3"],"status":"尚未選擇活動來源。正式網站進度未核對。","freeText":false});
        assert!(expected_dashboard(&v, 6, false));
        v["status"] = json!("已核對");
        assert!(!expected_dashboard(&v, 6, false));
    }
}
