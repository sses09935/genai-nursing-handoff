//! Paired A/B/C review. Native KPI records stay authoritative. This worksheet
//! retains only supplementary observations, assumptions and simulated reviews.
use crate::{
    assessment::Batch, database, eval::EvaluationStore, generation, isbar::escape_html as e,
    reports, workflow::Workflow, CaseId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fmt::Write, path::Path};

mod metrics;
mod plan;
#[cfg(test)]
mod tests;

type Fields = [(String, String)];
type Result<T> = std::result::Result<T, String>;

#[derive(Default, Deserialize, Serialize)]
struct Book {
    selected: String,
    trials: BTreeMap<String, Trial>,
}
#[derive(Default, Deserialize, Serialize)]
struct Trial {
    checks: BTreeMap<String, Reading>,
    assumptions: Option<plan::Costs>,
    decisions: Vec<plan::Decision>,
}
#[derive(Deserialize, Serialize)]
struct Reading {
    // Both assessment revisions and record digests must still match.
    source: String,
    order: String,
    edits: [f64; 3],
    understood: [bool; 3],
    reference: String,
}
impl Reading {
    /// 有沒有做這一種。只比人工和固定範本的床，順序只有兩個字。
    fn has(&self, arm: usize) -> bool {
        self.order.contains(['A', 'B', 'C'][arm])
    }
}

pub(super) fn intact(data: &Value) -> bool {
    decode(data).is_ok()
}
fn decode(data: &Value) -> Result<Book> {
    if data.is_null() {
        return Ok(Book::default());
    }
    serde_json::from_value(data.clone()).map_err(|_| "試行紀錄格式不符，已保留原件。".to_owned())
}

fn get<'a>(form: &'a Fields, k: &str) -> Result<&'a str> {
    let mut values = form
        .iter()
        .filter(|(key, _)| key == k)
        .map(|(_, v)| v.trim());
    let value = values.next().ok_or("缺少必填欄位。")?;
    if value.is_empty() || values.next().is_some() {
        return Err("必填欄位空白或重複。".into());
    }
    Ok(value)
}

fn code(form: &Fields, k: &str) -> Result<String> {
    let s = get(form, k)?;
    if s.len() > 40
        || !s
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
    {
        return Err("僅限 1–40 位英數代碼、句點、底線與連字號。".into());
    }
    Ok(s.into())
}
fn number(form: &Fields, k: &str, min: f64, max: f64) -> Result<f64> {
    let s = get(form, k)?;
    s.parse::<f64>()
        .ok()
        .filter(|x| x.is_finite() && *x >= min && *x <= max)
        .ok_or_else(|| format!("數值須在 {min} 至 {max} 之間。"))
}
fn start(rev: i64, op: &str) -> String {
    format!(
        r#"<form method="post" action="/admin/safety/value">
<input type="hidden" name="revision" value="{rev}"><input type="hidden" name="op" value="{op}">"#
    )
}
fn submit(name: &str) -> String {
    format!(
        r#"<div class="s430-actions"><button type="submit" class="nd-button nd-primary">{name}</button></div></form>"#
    )
}
fn choose(k: &str, label: &str, opts: &[(&str, &str)], current: &str) -> String {
    let mut body = format!(
        r#"<label class="nd-field">{label}<select name="{k}" required><option value="">請選擇</option>"#
    );
    for (key, text) in opts {
        let selected = if current == *key { " selected" } else { "" };
        let _ = write!(
            body,
            r#"<option value="{}"{selected}>{}</option>"#,
            e(key),
            e(text)
        );
    }
    body + "</select></label>"
}
fn reference(k: &str, label: &str, prior: &str) -> String {
    format!(
        r#"<label class="nd-field">{label}<input maxlength="40" name="{k}" required pattern="[A-Za-z0-9._\-]{{1,40}}" placeholder="僅填代碼" value="{}"></label>"#,
        e(prior)
    )
}
fn numeric(k: &str, label: &str, min: f64, max: f64, step: &str, prior: Option<f64>) -> String {
    format!(
        r#"<label class="nd-field">{label}<input type="number" required name="{k}" min="{min}" max="{max}" step="{step}" value="{}"></label>"#,
        prior.map(|n| n.to_string()).unwrap_or_default()
    )
}

// Keep administrator-entered batch names and original notes out of the exported worksheet.
fn key(b: &Batch) -> String {
    format!("{:x}", Sha256::digest(format!("{}:{}", b.name, b.attempt)))
}
fn choices(dir: &Path) -> Result<Vec<Batch>> {
    let mut list = Vec::new();
    for mut b in Batch::list(dir).map_err(|_| "無法讀取現有評分批次。")? {
        b.mode = "model".into();
        if !list.contains(&b) {
            list.push(b);
        }
    }
    // A worksheet can predate the first saved assessment.
    let baseline = Batch::new("第1批", "model", "1").map_err(|_| "無法建立預設批次。")?;
    if !list.contains(&baseline) {
        list.push(baseline);
    }
    Ok(list)
}

struct Review {
    b: EvaluationStore,
    c: EvaluationStore,
    abc: reports::Comparison,
    /// 兩種輔助做法的評分和啟用狀態。表單送出時核對，畫面過期就不收。
    token: String,
    /// 只含固定範本。模型輔助的變動不影響固定範本的決議。
    template: String,
    /// 每一床的評分指紋：固定範本自己的，以及連同模型輔助的。
    sources: Vec<[String; 2]>,
    /// 模型輔助、固定範本目前有沒有啟用。停用的只影響自己那一種。
    active: [bool; 2],
}
impl Review {
    fn read(dir: &Path, batch: &Batch) -> Result<Self> {
        let store = EvaluationStore::new(dir, Workflow::fixtures().cases[3..].to_vec());
        let mut b = store.batch_view(batch).map_err(|_| "模型批次讀取失敗。")?;
        let mut c = store
            .batch_view(&batch.opposite())
            .map_err(|_| "範本批次讀取失敗。")?;
        let abc = reports::paired(&b, &c);
        let db = database::open(dir).map_err(|_| "無法取得版本治理紀錄。")?;
        let policy = [
            ("model", generation::MODEL, generation::PROMPT),
            ("template", generation::TEMPLATE, generation::RULES),
        ]
        .map(|(m, v, p)| database::status(&db, m, v, p).ok());
        let active = [0, 1].map(|i| matches!(&policy[i], Some((_, state)) if state == "active"));
        let (mut hash, mut only) = (Sha256::new(), Sha256::new());
        for h in [&mut hash, &mut only] {
            h.update(key(batch));
        }
        hash.update(format!("{policy:?}"));
        only.update(format!("{:?}", policy[1]));
        let mut sources = Vec::new();
        for id in CaseId::EVAL {
            let mut row = Sha256::new();
            row.update(b.read_json(id.as_str()).map_err(|_| "無法核對模型原件。")?);
            let c = c.read_json(id.as_str()).map_err(|_| "無法核對範本原件。")?;
            row.update(c);
            only.update(c);
            let fingerprint = format!("{:x}", row.finalize());
            hash.update(&fingerprint);
            sources.push([format!("{:x}", Sha256::digest(c)), fingerprint]);
        }
        let [token, template] = [hash, only].map(|h| format!("{:x}", h.finalize()));
        Ok(Self {
            b,
            c,
            abc,
            token,
            template,
            active,
            sources,
        })
    }
    /// 沒做模型輔助的觀察只跟固定範本的評分走，補錄模型的分數不會讓它作廢。
    fn source(&self, idx: usize, model: bool) -> String {
        self.sources[idx][usize::from(model)].clone()
    }
    /// 這一床登錄過、而且評分沒有再改過的補充觀察。
    fn current<'a>(&self, trial: &'a Trial, id: &str) -> Option<&'a Reading> {
        let idx = CaseId::parse(id)?.idx().checked_sub(3)?;
        let reading = trial.checks.get(id)?;
        // 早一點存的觀察一律連模型的評分一起記指紋。那一種也對得上，代表兩邊都沒有改過。
        (reading.source == self.source(idx, reading.has(1)) || reading.source == self.source(idx, true)).then_some(reading)
    }
    /// 人工和固定範本都計完時的床。同一床也做了模型輔助、來源又相同時，一併帶出模型的分鐘。
    fn beds(&self) -> Vec<(&'static str, f64, Option<f64>, f64)> {
        let rows = CaseId::EVAL.iter().zip(&self.c.cached_records).filter(|(_, r)| r.revision > 0);
        rows.filter_map(|(id, r)| {
            let (a, c) = reports::minutes(&r.record)?;
            let b = self.abc.rows.iter().find(|x| x.0 == id.as_str()).map(|x| x.2);
            Some((id.as_str(), a, b, c))
        })
        .collect()
    }
    fn capture(&self, form: &Fields) -> Result<(String, Reading)> {
        let id = get(form, "case")?;
        let idx = CaseId::parse(id)
            .filter(|id| id.is_eval())
            .ok_or("請選擇 11–20 床。")?
            .idx()
            - 3;
        let beds = self.beds();
        let (_, a, b, c) = *beds
            .iter()
            .find(|r| r.0 == id)
            .ok_or("須先完成同床的人工與固定範本工時配對。")?;
        let order = get(form, "order")?;
        if !metrics::orders(b.is_some()).contains(&order) {
            return Err("請確認實際做了哪幾種，以及操作順序。".into());
        }
        let mut edits = [0.0; 3];
        let mut understood = [false; 3];
        for (i, limit) in [Some(a), b, Some(c)].into_iter().enumerate() {
            let Some(limit) = limit else { continue };
            edits[i] = number(form, &format!("edits{i}"), 0.0, limit)?;
            understood[i] = match get(form, &format!("understood{i}"))? {
                "yes" => true,
                "no" => false,
                _ => return Err("請逐組登記接班者複述結果。".into()),
            };
        }
        Ok((
            id.into(),
            Reading {
                source: self.source(idx, order.contains('B')),
                order: order.into(),
                edits,
                understood,
                reference: code(form, "evidence")?,
            },
        ))
    }
}

pub fn update(data: &mut Value, form: &Fields, dir: &Path) -> Result<String> {
    let mut book = decode(data)?;
    let op = get(form, "op")?;
    let list = choices(dir)?;
    let selected = get(form, "series")?;
    let batch = list
        .iter()
        .find(|b| key(b) == selected)
        .ok_or("原批次已變動，請重新載入。")?;
    let message = if op == "select" {
        "已切換試行批次。"
    } else {
        if !book.selected.is_empty()
            && selected != book.selected
            && list.iter().any(|b| key(b) == book.selected)
        {
            return Err("目前批次已切換，請重新核對。".into());
        }
        let review = Review::read(dir, batch)?;
        if get(form, "snapshot")? != review.token {
            return Err("評分或治理狀態已更新，請重新核對本批。".into());
        }
        let trial = book.trials.entry(selected.into()).or_default();
        match op {
            "reading" => {
                let (id, r) = review.capture(form)?;
                trial.checks.insert(id, r);
                "已保存補充觀察。原 KPI 表與配對時間未變動。"
            }
            "cost" => {
                trial.assumptions = Some(plan::Costs::parse(form)?);
                "三種假設已更新，請核對首年成本及損益兩平量。"
            }
            "review" => {
                plan::decide(&review, trial, form)?;
                "已記錄教學試行決議。版本的實際停用與恢復請另至版本治理。"
            }
            _ => return Err("無此試行操作。".into()),
        }
    };
    book.selected = selected.into();
    *data = serde_json::to_value(book).map_err(|_| "無法保存試行紀錄。")?;
    Ok(message.into())
}

fn page(data: &Value, rev: i64, dir: &Path) -> Result<String> {
    let book = decode(data)?;
    let list = choices(dir)?;
    let batch = list
        .iter()
        .find(|b| key(b) == book.selected)
        .unwrap_or(&list[0]);
    let selected = key(batch);
    let empty = Trial::default();
    let trial = book.trials.get(&selected).unwrap_or(&empty);
    let review = Review::read(dir, batch)?;
    let ident = format!(
        r#"<input type="hidden" name="series" value="{selected}"><input type="hidden" name="snapshot" value="{}">"#,
        review.token
    );
    let mut h = String::from(
        r#"<section class="s430-panel"><h2>同床比較與試行決策</h2>
<p>先從同一批次、同一輪的評分表核對危害、漏項與工時，接著檢查接班理解，最後試算資源需求。只用合成資料和代號。</p>"#,
    );
    let opts: Vec<_> = list
        .iter()
        .map(|b| (key(b), format!("{} · 第 {} 輪", b.name, b.attempt)))
        .collect();
    h += &start(rev, "select");
    h += &choose(
        "series",
        "KPI 批次與輪次",
        &opts
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect::<Vec<_>>(),
        &selected,
    );
    h += &submit("載入同批比較");
    let _ = write!(
        h,
        r#"<p><a href="/admin/kpi">建立或補登 KPI 批次</a>　<a href="/admin/evidence?{}">核對原批次與成效</a></p></section>"#,
        e(&batch.params())
    );
    h += &metrics::render(&review, trial, batch, rev, &ident);
    h += &plan::render(&review, trial, rev, &ident);
    Ok(h)
}
pub fn render(data: &Value, _query: &Fields, rev: i64, dir: &Path) -> String {
    page(data, rev, dir)
        .unwrap_or_else(|m| format!(r#"<p class="s430-note" role="alert">{}</p>"#, e(&m)))
}
