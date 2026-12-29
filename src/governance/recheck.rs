//! Teaching release review. The mutable work list lives in settings so it is
//! included in the existing backup. The dated decision log stays append-only.
use super::*;
use crate::{isbar, json::JsonWriter, CaseState};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const RELEASE: &str = env!("CARGO_PKG_VERSION");
fn hash(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
fn review_error() -> AppError {
    clinical::invalid("回測依據不完整或版本不合，請維持停用並重新執行回測。")
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Review {
    pub seq: i64,
    release: String,
    engine: String,
    model: String,
    prompt: String,
    pub originals: Vec<Original>,
    pub passed: Vec<Trial>,
    pub fixed: Option<Trial>,
    pub fresh: Option<Trial>,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Original {
    pub case: String,
    pub supplemental: bool,
    pub source: String,
    pub reference: String,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Trial {
    pub case: String,
    pub tester: String,
    pub source: String,
    pub execution: String,
    output: String,
}
impl Trial {
    fn new(case: &str, tester: &str, source: String, run: String, draft: &str) -> Self {
        Self {
            case: case.into(),
            tester: tester.into(),
            source,
            execution: run,
            output: hash(draft.as_bytes()),
        }
    }
    pub fn summary(&self) -> String {
        format!(
            "{} · 代號 {} · 執行 {}\n來源 {}\n結果 {}",
            self.case, self.tester, self.execution, self.source, self.output
        )
    }
}

pub(super) fn operator(id: &str) -> Result<String> {
    if (2..=24).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && id.bytes().any(|b| b.is_ascii_alphabetic())
    {
        return Ok(id.to_ascii_uppercase());
    }
    Err(clinical::invalid(
        "請用 2 至 24 個英數字或連字號填寫演練代號，至少含一個英文字母。",
    ))
}

fn replay_state(id: CaseId, supplemental: bool) -> CaseState {
    let mut cs = Workflow::initial_state()[id.idx()].clone();
    if supplemental {
        let pre = Workflow::fixtures().pre(id);
        let latest = &pre.by_id[&pre.sup_id];
        cs.sources.to_mut().push(latest.clone());
        cs.updated = true;
        cs.cutoff = latest.time.clone();
    }
    cs
}
fn snapshot(cs: &CaseState) -> String {
    let mut w = JsonWriter::with_capacity(4096);
    w.array(&cs.sources, |w, s| w.write_source(s));
    hash(&w.buf)
}
impl Review {
    pub fn load(db: &Connection, mode: &str, seq: i64) -> Result<Self> {
        let key = format!("release-review-430:{mode}");
        let (model, prompt) = version(mode)?;
        let mut review = match database::setting(db, &key)? {
            Some(raw) => serde_json::from_str::<Self>(&raw).map_err(|_| review_error())?,
            None => Self::default(),
        };
        if review.seq != seq
            || review.release != RELEASE
            || review.engine != mode
            || review.model != model
            || review.prompt != prompt
        {
            review.reset();
        }
        review.seq = seq;
        review.engine = mode.into();
        review.model = model.into();
        review.prompt = prompt.into();
        review.release = RELEASE.into();
        Ok(review)
    }
    pub fn save(&mut self, db: &Connection, seq: i64) -> Result<()> {
        self.seq = seq;
        let key = format!("release-review-430:{}", self.engine);
        database::save_setting(
            db,
            &key,
            &serde_json::to_string(self).map_err(|_| review_error())?,
        )
    }
    pub(super) fn reset(&mut self) {
        self.passed.clear();
        self.fixed = None;
        self.fresh = None;
    }
    pub fn add(&mut self, id: CaseId, supplemental: bool, reference: String) {
        self.reset();
        self.originals.push(Original {
            case: id.as_str().into(),
            supplemental,
            source: snapshot(&replay_state(id, supplemental)),
            reference,
        });
    }
    pub fn cases(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for item in &self.originals {
            if !ids.contains(&item.case) {
                ids.push(item.case.clone());
            }
        }
        ids
    }
    pub fn summary(&self) -> String {
        self.originals
            .iter()
            .map(|o| format!("{} · {}\n{}", o.case, o.reference, o.source))
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub fn validate(&self, reviewer: &str) -> Result<()> {
        let fixed = self.fixed.as_ref().ok_or_else(review_error)?;
        let fresh = self.fresh.as_ref().ok_or_else(review_error)?;
        if self.originals.is_empty()
            || self.passed.is_empty()
            || fixed.source == fresh.source
            || fixed.execution == fresh.execution
            || self.originals.iter().any(|o| {
                !self
                    .passed
                    .iter()
                    .any(|t| t.case == o.case && t.source == o.source)
            })
        {
            return Err(review_error());
        }
        for t in self.passed.iter().chain([fixed, fresh]) {
            if t.tester == reviewer {
                return Err(clinical::invalid(
                    "獨立覆核代號不可與本輪任何回測人員相同。",
                ));
            }
            if t.execution.is_empty() || t.output.is_empty() {
                return Err(review_error());
            }
        }
        Ok(())
    }
    pub fn retest(
        &mut self,
        site: &Path,
        id: CaseId,
        tester: &str,
        last: bool,
        detail: &mut String,
    ) -> Result<bool> {
        let mut tested = Vec::new();
        for extra in [false, true] {
            let Some(item) = self
                .originals
                .iter()
                .find(|item| item.case == id.as_str() && item.supplemental == extra)
            else {
                continue;
            };
            let cs = replay_state(id, extra);
            if item.source != snapshot(&cs) {
                return Err(review_error());
            }
            let Some(t) = run_case(site, &self.engine, id, cs, tester, detail)? else {
                return Ok(false);
            };
            tested.push(t);
        }
        if tested.is_empty() {
            return Err(review_error());
        }
        if last {
            let other = CaseId::EVAL
                .into_iter()
                .find(|c| !self.originals.iter().any(|o| o.case == c.as_str()))
                .unwrap_or(if id == CaseId::Eval01 {
                    CaseId::Eval02
                } else {
                    CaseId::Eval01
                });
            detail.push_str("\n\n固定對照題");
            let Some(fixed) = run_case(
                site,
                &self.engine,
                other,
                replay_state(other, false),
                tester,
                detail,
            )?
            else {
                return Ok(false);
            };
            detail.push_str("\n\n新增獨立合成題 W16-N1");
            let Some(fresh) = fresh_trial(site, &self.engine, tester, detail)? else {
                return Ok(false);
            };
            self.fixed = Some(fixed);
            self.fresh = Some(fresh);
        }
        self.passed.extend(tested);
        Ok(true)
    }
}

fn run_case(
    site: &Path,
    mode: &str,
    id: CaseId,
    mut cs: CaseState,
    tester: &str,
    detail: &mut String,
) -> Result<Option<Trial>> {
    let fixture = Workflow::fixtures().fixture(id);
    let mut run = generation::round(mode);
    let token = AbortToken::new();
    let draft = if mode == "model" {
        generation::model(site, fixture, &cs, &token, &mut run)
    } else {
        generation::template(fixture, &cs, &token)
    };
    cs.draft = draft.draft;
    let mut errors = clinical::issues(id, &cs);
    errors.extend(clinical::needs_review(id, &cs));
    if let Some(reason) = draft.reason {
        errors.push(reason);
    }
    if !errors.is_empty() {
        detail.push_str(&format!(
            "\n{} 未通過 · 執行 {} · {}\n原回覆 {}\n{}",
            id.as_str(),
            run.id,
            errors.join(" / "),
            run.raw,
            cs.draft
        ));
        return Ok(None);
    }
    let proof = Trial::new(id.as_str(), tester, snapshot(&cs), run.id, &cs.draft);
    detail.push_str(&format!(
        "\n{} · 五欄與九項核對通過\n{}",
        proof.summary(),
        cs.draft
    ));
    Ok(Some(proof))
}

// Isolated synthetic challenge, never a patient bed. Reuse only the field
// schema of the demonstration case. Independently check the expected facts.
fn fresh_trial(
    site: &Path,
    mode: &str,
    tester: &str,
    detail: &mut String,
) -> Result<Option<Trial>> {
    const TEXT: &str = "下午休息後仍感疲倦，檢查報告尚未回傳。";
    let id = CaseId::Demo01;
    let fx = Workflow::fixtures().fixture(id);
    let mut src = Workflow::drafting_input(id, &replay_state(id, false))?.sources;
    for s in &mut src {
        s.version = "W16-N1".into();
        if let Some(fields) = s.fields.as_mut() {
            for f in fields.iter_mut() {
                f.text = match f.label.as_ref() {
                    "病人識別" => "W16-N1（獨立合成演練）。",
                    "住院資料" => "一般病房，住院第 3 天。",
                    "住院原因" => "因倦怠住院觀察。",
                    "既往病史" => "既往病史待確認。",
                    "本班病況" => TEXT,
                    "意識與活動" => "可自行回答。",
                    "管路／裝置" => "無管路。",
                    "皮膚／傷口" => "皮膚完整。",
                    _ => return Err(review_error()),
                }
                .into();
            }
            s.text = fields
                .iter()
                .map(|f| f.text.as_ref())
                .collect::<Vec<_>>()
                .join(" ")
                .into();
        } else if s.id.ends_with("-S1") {
            s.text = "本班已完成檢查。正式報告仍待回傳。".into();
        } else if s.id.ends_with("-S2") {
            s.text = "本班用藥未變動。過敏欄記載乳膠過敏。".into();
        } else if s.id.ends_with("-S3") {
            s.text = "小夜班責任護理師須於 16:10 查詢正式報告並記錄結果。".into();
        } else {
            s.vitals = None;
            s.text = "體溫 36.7 °C、心率 76 次／分、SpO₂ 98 %。".into();
        }
    }
    let mut w = JsonWriter::with_capacity(4096);
    w.array(&src, |w, s| w.write_source(s));
    let draft = Workflow::compile_draft(fx, &src)?;
    let run = generation::round(mode);
    let result = if mode == "model" {
        let prompt = generation::observation_prompt(TEXT, &run.prompt).ok_or_else(review_error)?;
        let parts = isbar::parse(&draft).ok_or_else(review_error)?;
        let response = generation::infer(site, &prompt, &AbortToken::new()).and_then(|out| {
            detail.push_str(&format!("\n模型原回覆　{}", out.text));
            if !out.finished {
                return Err("未完整產生回覆");
            }
            generation::assemble_observation(&out.text, &parts, &src)
        });
        match response {
            Ok(value) => value,
            Err(why) => {
                detail.push_str(&format!("\n未通過 · 執行 {} · {why}", run.id));
                return Ok(None);
            }
        }
    } else {
        draft
    };
    let parts = isbar::parse(&result).ok_or_else(review_error)?;
    for (index, code, fact) in [
        (0, "P3", "W16-N1（獨立合成演練）"),
        (1, "P2", TEXT),
        (1, "S1", "正式報告仍待回傳"),
        (2, "S2", "乳膠過敏"),
        (3, "V1", "SpO₂ 98 %"),
        (4, "S3", "小夜班責任護理師須於 16:10 查詢正式報告並記錄結果"),
    ] {
        if !parts[index].contains(fact)
            || !parts[index].contains(&format!("［DEMO-01-{code}・W16-N1］"))
        {
            detail.push_str(&format!(
                "\n未通過 · 執行 {} · 缺少 {code} 必要事實或出處\n{result}",
                run.id
            ));
            return Ok(None);
        }
    }
    let trial = Trial::new("W16-N1", tester, hash(&w.buf), run.id, &result);
    detail.push_str(&format!(
        "\n{} · 六項核對通過（沿用 DEMO-01 欄位代碼）\n{result}",
        trial.summary()
    ));
    Ok(Some(trial))
}
