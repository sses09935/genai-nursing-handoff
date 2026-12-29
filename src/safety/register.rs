//! Predefined scenarios are prompts. Decisions and evidence are never prefilled.
use super::{field, Fields};
use crate::{isbar::escape_html as e, ISO8601};
use serde_json::{json, Value};
use std::fmt::Write;
type Row = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);
const RISKS: &[Row] = &[
    (
        "L01",
        "模型",
        "病況原詞或否定被改動",
        "白痰改為白痠，或調整句讀後改變原意",
        "逐字與語意邊界檢查，失敗保留原件轉人工",
        "原稿改字、漏攔與重做工時",
    ),
    (
        "L02",
        "模型",
        "模型只看到部分來源",
        "過敏移到後一句，另設缺欄及衝突版",
        "比對模型實收片段、規則組稿與原件",
        "必留事實命中及實際轉人",
    ),
    (
        "A01",
        "程式",
        "關鍵事實遭改寫",
        "數值 97 改為 92、漏列責任人、等義改寫",
        "數值與來源核對，按項留下改寫理由",
        "錯誤放行與正確內容誤擋",
    ),
    (
        "A02",
        "程式",
        "跨班待辦漏列",
        "新來源到達後重開已承接稿件",
        "保留未結工作，確認期限、代理及接手人",
        "各步驟漏列、重複、逾期件數",
    ),
    (
        "A03",
        "程式",
        "答非所問或誤認未答",
        "比較『昨天頭暈』與『不會了』",
        "先以時間、角色及上下文初篩，再由人確認",
        "漏轉與多轉件數分列",
    ),
    (
        "H01",
        "人為",
        "過度採信草稿",
        "混入流暢且數字有誤的稿件",
        "先核對原件並記錄決定",
        "採信者人數及漏攔筆數",
    ),
    (
        "H02",
        "人為",
        "警示疲勞",
        "一般提醒後出現重要差異",
        "分級提示，重點逐項確認",
        "重要提醒忽略率",
    ),
    (
        "H03",
        "人為",
        "工作中斷後漏核",
        "切換床位後返回原題",
        "回到原床重核資料版本與待辦",
        "中斷後漏核率",
    ),
    (
        "H04",
        "人為",
        "選擇性採信",
        "預期結果與正式狀態不一致",
        "查閱原文，保留未確定事項",
        "原件回查與正確判讀",
    ),
    (
        "H05",
        "人為",
        "依賴工具而失去獨立判斷",
        "停用模型，依來源獨立整理",
        "演練純人工判讀與交接",
        "獨立完成及判讀正確率",
    ),
    (
        "H06",
        "人為",
        "異常未通報",
        "提供需要升級的錯誤",
        "辨認、通報並由代理人接手",
        "應報、已報與逾時件數",
    ),
    (
        "P01",
        "政策",
        "重大事件未對應版本",
        "遺漏版號、誤填提示、正確版本對照",
        "查執行編號，無法歸屬先暫停相關模式",
        "事後仍可起草或發布件數",
    ),
    (
        "P02",
        "政策",
        "事故未結即恢復",
        "已承接後才發現錯稿，另測整站停機",
        "逐床通知、復機對帳、回測及獨立覆核",
        "未通知、漏補登、重複與未核准恢復件數",
    ),
];
pub(super) fn catalog() -> Value {
    Value::Array(RISKS.iter().map(|&(id,layer,risk,scenario,control,metric)|json!({ "id":id,"layer":layer,"risk":risk,"scenario":scenario,"control":control,"monitor":metric })).collect())
}
const FIELDS: [(&str, &str); 10] = [
    ("severity", "控制前的可能性與影響"),
    ("expected", "預期反應及可接受門檻"),
    ("test", "驗證方式與測試版本"),
    ("evidence", "執行編號、演練編號或原件位置"),
    ("result", "實際結果、分母與限制"),
    ("residual", "控制後仍有的風險與影響"),
    ("owner", "負責角色或代號"),
    ("monitor", "監測週期、指標與停止條件"),
    ("next", "下次複評日期"),
    ("reviewer", "決定者代號"),
];
const CHOICES: [&str; 5] = ["待驗證", "降低", "避免", "移轉", "接受"];
/// 每一項風險的歷程都要是一串看得懂的判斷，壞掉的話舊判斷會不見，也不能再往下填。
pub(super) fn intact(data: &Value) -> bool {
    let row = |r: &Value| r["decision"].is_string() && r["at"].is_string();
    data.is_null() || data.as_object().is_some_and(|all| all.iter().all(|(id, past)| RISKS.iter().any(|r| r.0 == id) && past.as_array().is_some_and(|rows| rows.iter().all(row))))
}
fn rows<'a>(data: &'a Value, id: &str) -> &'a [Value] {
    data[id].as_array().map(Vec::as_slice).unwrap_or(&[])
}
pub(super) fn update(data: &mut Value, f: &Fields) -> Result<String, String> {
    let id = field(f, "risk");
    let decision = field(f, "decision");
    if !RISKS.iter().any(|r| r.0 == id) || !CHOICES.contains(&decision) {
        return Err("請選擇風險及處置。".into());
    }
    let mut row =
        json!({"decision":decision,"at":ISO8601::now(),"release":env!("CARGO_PKG_VERSION")});
    for (k, name) in FIELDS {
        let text = crate::clinical::visible(field(f, k));
        let s = text.trim();
        if s.chars().count() > 360
            || (decision == "接受" && s.is_empty())
            || (matches!(k, "owner" | "residual") && s.is_empty())
        {
            return Err(format!(
                "請核對「{name}」。接受風險時需填齊各項證據，每欄最多 360 字。"
            ));
        }
        if k == "next"
            && !s.is_empty()
            && (s.len() != 10 || ISO8601::parse_any_ms(&format!("{s}T00:00:00Z")).is_none())
        {
            return Err("請提供有效複評日期。".into());
        }
        row[k] = json!(s);
    }
    if decision == "接受"
        && (field(f, "ack") != "yes"
            || row["owner"].as_str().unwrap_or_default().eq_ignore_ascii_case(row["reviewer"].as_str().unwrap_or_default())
            || row["evidence"].as_str().unwrap_or_default().chars().count() < 5)
    {
        return Err("接受風險須由另一代號覆核，確認驗證依據及限制，並附可查的證據位置。".into());
    }
    if data.is_null() {
        *data = json!({});
    }
    if data[id].is_null() {
        data[id] = json!([]);
    }
    data[id]
        .as_array_mut()
        .ok_or("找不到此風險的歷程。")?
        .push(row);
    Ok(format!("已儲存 {id} 的教學判斷，先前版本保留。"))
}
pub(super) fn render(data: &Value, q: &Fields, rev: i64) -> String {
    let picked = field(q, "risk");
    let mut body = String::new();
    if let Some(&(id, layer, risk, scenario, control, metric)) =
        RISKS.iter().find(|r| r.0 == picked)
    {
        let history = rows(data, id);
        let last = history.last().unwrap_or(&Value::Null);
        let link = match layer {
            "人為" => "/admin/safety/human",
            "政策" => "/admin/governance",
            _ => "/admin/safety/checks",
        };
        let _ = write!(
            body,
            r#"<section class="s430-panel"><a href="/admin/safety">← 全部風險</a>
        <h2>{id}　{risk}</h2><dl class="s430-spec"><dt>例外情境</dt><dd>{scenario}</dd><dt>控制做法</dt><dd>{control}</dd><dt>建議追蹤</dt><dd>{metric}</dd></dl>
        <div class="s430-actions"><a href="{link}">核對相關功能</a><a href="/admin/safety/drill?risk={id}">用此情境演練</a><a href="/admin/triage">查受影響床位</a></div></section>
        <section class="s430-panel"><h2>新增評估紀錄</h2><p>可先記下剩餘風險及負責人。選擇接受時須填齊證據和獨立覆核代號。此處不變更實際停用狀態。</p>
        <form method="post" action="/admin/safety"><input type="hidden" name="revision" value="{rev}"><input type="hidden" name="risk" value="{id}"><div class="s430-grid">"#
        );
        for (k, name) in FIELDS {
            let v = if matches!(k, "reviewer" | "next" | "result" | "evidence") {
                String::new()
            } else {
                e(last[k].as_str().unwrap_or_default())
            };
            let req = if matches!(k, "owner" | "residual") {
                " required"
            } else {
                ""
            };
            let _ = write!(body, r#"<label>{name}"#);
            if matches!(k, "owner" | "reviewer" | "next") {
                let t = if k == "next" { "date" } else { "text" };
                let _ = write!(
                    body,
                    r#"<input name="{k}" type="{t}" value="{v}" maxlength="48"{req}>"#
                );
            } else {
                let _ = write!(
                    body,
                    r#"<textarea name="{k}" rows="2" maxlength="360"{req}>{v}</textarea>"#
                );
            }
            body.push_str("</label>");
        }
        body.push_str(r#"</div><label>本次處置<select name="decision">"#);
        for s in CHOICES {
            let _ = write!(body, "<option>{s}</option>");
        }
        body.push_str(r#"</select></label><label><input type="checkbox" name="ack" value="yes"> 覆核者已核對原件，願意接受所列範圍內的殘餘風險</label>
        <button type="submit" class="nd-button nd-primary">保存評估</button></form></section>"#);
        for r in history.iter().rev() {
            let _ = write!(
                body,
                r#"<details class="s430-panel"><summary>{}　{} · v{}</summary><dl class="s430-spec">"#,
                crate::render::fmt_time(r["at"].as_str().unwrap_or_default()),
                e(r["decision"].as_str().unwrap_or_default()),
                e(r["release"].as_str().unwrap_or_default())
            );
            for (key, label) in FIELDS {
                let _ = write!(
                    body,
                    "<dt>{label}</dt><dd>{}</dd>",
                    e(r[key].as_str().filter(|t| !t.is_empty()).unwrap_or("未填"))
                );
            }
            body.push_str("</dl></details>");
        }
    } else {
        let count = RISKS.iter().filter(|r| !rows(data, r.0).is_empty()).count();
        let _ = write!(
            body,
            r#"<section class="s430-panel"><h2>四層殘餘風險</h2><p>已有 {count} / {} 項留下評估。選取問題，對照演練證據，記下仍可能發生什麼事及誰負責處理。</p>
        <p>重大事件請先到<a href="/admin/governance">版本治理</a>停用相關功能並改回人工。這裡的處置紀錄僅供教學，不代表院方授權。</p></section><div class="s430-grid">"#,
            RISKS.len()
        );
        for layer in ["模型", "程式", "人為", "政策"] {
            let _ = write!(body, r#"<section class="s430-panel"><h2>{layer}</h2>"#);
            for &(id, _, title, _, _, _) in RISKS.iter().filter(|r| r.1 == layer) {
                let status = rows(data, id)
                    .last()
                    .and_then(|r| r["decision"].as_str())
                    .unwrap_or("未評估");
                let _ = write!(
                    body,
                    r#"<a class="s430-row" href="/admin/safety?risk={id}"><strong>{id}</strong><span>{title}</span><span class="s430-badge">{}</span></a>"#,
                    e(status)
                );
            }
            body.push_str("</section>");
        }
        body.push_str("</div>");
    }
    body
}
