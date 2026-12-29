use crate::{
    assessment::Batch,
    database::{self, Result},
    eval::{EvalRecord, EvalSummary, EvaluationStore},
    json::JsonWriter,
};
use serde_json::{json, Value};
use std::path::Path;

pub fn summary(view: &EvaluationStore, b: &Batch) -> EvalSummary {
    if b.mode == "template" {
        view.cached_practice
    } else {
        view.cached_summary
    }
}
pub fn minutes(r: &EvalRecord) -> Option<(f64, f64)> {
    if !r.credible_times()
        || r.a.status != "complete"
        || r.b.status != "complete"
        || (r.initial.text.trim().is_empty() && !(r.initial.status == "no-output" && r.b.fallback))
    {
        return None;
    }
    Some((r.a.human_minutes?, r.b.human_minutes?))
}

/// 同一床換一種做法，人工時間有沒有變少。只差幾秒可能是操作快慢，所以平均要較少，
/// 而且十床至少九床較快，才算省時。兩種做法其實一樣快時，碰巧達到九床的機會約 1%。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Faster {
    pub beds: usize,
    pub ahead: usize,
    pub saved: f64,
}
impl Faster {
    pub const NEED: usize = 9;
    /// 每一對是（原來的分鐘，換做法後的分鐘）。
    pub fn of(pairs: impl Iterator<Item = (f64, f64)>) -> Self {
        pairs.fold(Self::default(), |f, (before, after)| Self {
            beds: f.beds + 1,
            ahead: f.ahead + usize::from(before - after > 1e-6),
            saved: f.saved + before - after,
        })
    }
    /// 人工減這一批的起草方式。
    pub fn than_manual(view: &EvaluationStore) -> Self {
        Self::of(view.cached_records.iter().filter(|r| r.revision > 0).filter_map(|r| minutes(&r.record)))
    }
    pub fn holds(self) -> bool {
        // 分鐘有小數，加總會差一點點。合計相同就不能算較少。
        self.beds == crate::CaseId::EVAL.len() && self.ahead >= Self::NEED && self.saved > 1e-6
    }
}

#[derive(Default)]
pub struct Comparison {
    pub rows: Vec<(String, f64, f64, f64)>,
    pub totals: [f64; 3],
}

pub fn paired(model: &EvaluationStore, rules: &EvaluationStore) -> Comparison {
    let mut cmp = Comparison::default();
    for ((fx, m), t) in model
        .fixtures
        .iter()
        .zip(&model.cached_records)
        .zip(&rules.cached_records)
    {
        let (b, c) = (&m.record, &t.record);
        if m.revision == 0 && t.revision == 0 {
            continue;
        }
        if let (Some((a1, b1)), Some((a2, c1))) = (minutes(b), minutes(c)) {
            let matched = b.cutoff == c.cutoff
                && !b.cutoff.is_empty()
                && !b.source_version.trim().is_empty()
                && b.source_version == c.source_version
                && b.a.text == c.a.text
                && b.a.started_at == c.a.started_at
                && b.a.ended_at == c.a.ended_at
                && !b.a.started_at.is_empty()
                && !b.a.ended_at.is_empty()
                && b.a.text.as_ref().is_some_and(|s| !s.trim().is_empty())
                && (a1 - a2).abs() < 1e-6
                && !model.cached_summary.mixed_versions
                && !rules.cached_practice.mixed_versions
                && !b.model_version.is_empty()
                && !b.prompt_version.is_empty();
            if matched {
                cmp.rows.push((fx.id.as_str().into(), a1, b1, c1));
                for (sum, v) in cmp.totals.iter_mut().zip([a1, b1, c1]) {
                    *sum += v;
                }
                continue;
            }
        }
    }
    cmp
}

pub fn export(dir: &Path, store: &EvaluationStore) -> Result<Vec<u8>> {
    let batches = Batch::list(dir)?;
    let mut series = Vec::new();
    let mut names = Vec::new();
    for b in &batches {
        if !names.contains(&b.name) {
            names.push(b.name.clone());
        }
        let anon = names.iter().position(|s| *s == b.name).unwrap() + 1;
        let v = store.batch_view(b)?;
        let mut w = JsonWriter::with_capacity(2048);
        w.write_eval_summary(&v.fixtures, &summary(&v, b));
        let metrics: Value = serde_json::from_slice(&w.buf).expect("metric JSON");
        let rows=v.fixtures.iter().zip(&v.cached_records).filter(|(_,r)|r.revision>0).map(|(fx,row)|{
            let r=&row.record;
            json!({"case":fx.id.as_str(),"pair":fx.pair,"group":fx.group.as_deref(),"order":r.order,"revision":row.revision,
                "human_a":r.a.human_minutes,"human_assisted":r.b.human_minutes,"status_a":r.a.status,"status_assisted":r.b.status,
                "first_grade":r.initial.grade,"final_grade":r.confirmed.grade,"initial_status":r.initial.status,"final_status":r.confirmed.status,
                "checked_items":r.facts.iter().filter(|x|!x.is_empty()).count(),"missing_items":r.facts.iter().filter(|x|x.as_str()=="missing").count(),
                "traceable":r.traceable(),"fallback":r.b.fallback,"retries":r.b.retries})
        }).collect::<Vec<_>>();
        series.push(json!({"batch":anon,"attempt":b.attempt,"arm":b.mode,"metrics":metrics,"observations":rows}));
    }
    let work=database::publications(dir,None)?.iter().map(|p|json!({
        "case":p.case_id,"arm":p.run.engine,"version":p.version,"active_ms":p.human_ms,"elapsed_ms":p.elapsed_ms,"review_ms":p.review_ms,
        "generation_ms":p.run.generation_ms,"tokens_in":p.run.input_tokens,"tokens_out":p.run.output_tokens,"edit_saves":p.run.edits,
        "changed_fields":p.changed.len(),"returns_for_revision":p.run.rejections,"opens":p.viewed,"returns":p.returned,"outcome":p.run.status,"recalled":p.recalled,"timer_interrupted":p.gap
    })).collect::<Vec<_>>();
    Ok(serde_json::to_vec_pretty(&json!({"schema":"handoff-deidentified-4","synthetic":true,"time_unit":"minutes unless suffixed _ms","batches":series,"published":work})).unwrap())
}
