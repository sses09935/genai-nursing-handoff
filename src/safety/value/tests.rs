use super::*;
use crate::eval::{EvalEntry, EvalRecord, EvalRun};
use std::{fs, path::PathBuf};

struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("value430-{}", generation::round("manual").id));
        fs::create_dir(&dir).unwrap();
        database::setup(&dir).unwrap();
        Self(dir)
    }
    fn seed(&self, mode: &str, id: CaseId, minutes: f64, revision: i64, missing: usize) {
        let f = Workflow::fixtures().fixture(id);
        let mut record = EvalRecord::blank(f.required_count);
        record.engine = mode.into();
        record.test_date = "2026-12-01".into();
        record.evaluator = "QA".into();
        record.cutoff = "15:00".into();
        record.order = "AB".into();
        record.source_version = "v1".into();
        record.model_version = if mode == "model" {
            generation::MODEL
        } else {
            generation::TEMPLATE
        }
        .into();
        record.prompt_version = if mode == "model" {
            generation::PROMPT
        } else {
            generation::RULES
        }
        .into();
        record.a = EvalRun {
            status: "complete".into(),
            human_minutes: Some(12.),
            started_at: "2026-12-01T15:00".into(),
            ended_at: "2026-12-01T15:12".into(),
            text: Some("合成基準 A".into()),
            ..Default::default()
        };
        record.b = EvalRun {
            status: "complete".into(),
            human_minutes: Some(minutes),
            started_at: "2026-12-01T15:13".into(),
            ended_at: "2026-12-01T15:30".into(),
            retries: Some(1),
            ..Default::default()
        };
        for d in [&mut record.initial, &mut record.confirmed] {
            d.text = "合成輔助稿".into();
            d.status = "graded".into();
            d.grade = Some(0);
            d.reason = "對照教學題".into();
        }
        record.facts.fill("present".into());
        record.facts[..missing].fill("missing".into());
        let batch = Batch::new("", mode, "1").unwrap();
        crate::assessment::save_rating(
            &database::open(&self.0).unwrap(),
            &batch,
            id.as_str(),
            &EvalEntry::new(revision, record),
        )
        .unwrap();
    }
    fn form(&self, op: &str) -> Vec<(String, String)> {
        let b = Batch::new("", "model", "1").unwrap();
        vec![
            ("op".into(), op.into()),
            ("series".into(), key(&b)),
            ("snapshot".into(), Review::read(&self.0, &b).unwrap().token),
        ]
    }
}
impl Sandbox {
    fn review(&self) -> Review {
        Review::read(&self.0, &Batch::new("", "model", "1").unwrap()).unwrap()
    }
    /// 送審用的表單，三項確認都勾好。
    fn ask(&self, stage: &str, scope: &str, decision: &str) -> Vec<(String, String)> {
        let mut f = self.form("review");
        add(
            &mut f,
            &[
                ("stage", stage),
                ("scope", scope),
                ("decision", decision),
                ("sample", "10"),
                ("checked", "yes"),
                ("clean", "yes"),
                ("week1", "yes"),
                ("owner", "QA"),
                ("report", "DOC1"),
            ],
        );
        f
    }
}
fn set(f: &mut [(String, String)], key: &str, value: &str) {
    f.iter_mut().find(|(k, _)| k == key).unwrap().1 = value.into();
}
fn add(f: &mut Vec<(String, String)>, items: &[(&str, &str)]) {
    f.extend(items.iter().map(|(k, v)| (k.to_string(), v.to_string())))
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn no_assumed_benefit_or_clearance_without_evidence() {
    let dir = Sandbox::new();
    let mut data = Value::Null;
    let html = render(&data, &[], 3, &dir.0);
    assert!(
        html.contains("可配對 0／10 床")
            && html.contains("待測")
            && html.contains("name=\"revision\" value=\"3\"")
    );
    let mut f = dir.ask("0", "template", "next");
    assert!(update(&mut data, &f, &dir.0).is_err());
    assert!(data.is_null());
    set(&mut f, "decision", "hold");
    update(&mut data, &f, &dir.0).unwrap();
    assert!(render(&data, &[], 4, &dir.0).contains("暫緩</td>"));
    assert!(Batch::list(&dir.0).unwrap().is_empty());
    dir.seed("model", CaseId::Eval01, 6., 1, 0);
    database::open(&dir.0)
        .unwrap()
        .execute("UPDATE ratings SET batch='QA2'", [])
        .unwrap();
    let view = render(&data, &[], 5, &dir.0);
    assert!(view.contains("QA2") && view.contains("暫緩</td>"));
}

#[test]
fn supplemental_observations_never_cross_revisions_or_mutate_kpi_records() {
    let dir = Sandbox::new();
    let mut data = Value::Null;
    dir.seed("model", CaseId::Eval01, 6., 1, 0);
    dir.seed("template", CaseId::Eval01, 8., 1, 0);
    let mut f = dir.form("reading");
    add(
        &mut f,
        &[
            ("case", "EVAL-01"),
            ("order", "ABC"),
            ("edits0", "3"),
            ("edits1", "7"),
            ("edits2", "2"),
            ("understood0", "yes"),
            ("understood1", "no"),
            ("understood2", "yes"),
            ("evidence", "T01"),
        ],
    );
    assert!(update(&mut data, &f, &dir.0).is_err());
    f[6].1 = "1".into();
    update(&mut data, &f, &dir.0).unwrap();
    let view = render(&data, &[], 2, &dir.0);
    assert!(
        view.contains("已補充 1／1")
            && view.contains("0／1（0.0%）")
            && view.contains("C 減 B 為 <strong>2.00")
    );
    let rows: i64 = database::open(&dir.0)
        .unwrap()
        .query_row("SELECT count(*) FROM ratings", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 2);
    dir.seed("model", CaseId::Eval01, 5., 2, 0);
    assert!(update(&mut data, &f, &dir.0).is_err());
    assert!(render(&data, &[], 3, &dir.0).contains("原評分異動，需重核"));
}

#[test]
fn both_groups_can_omit_and_equal_rates_do_not_clear_omissions() {
    let dir = Sandbox::new();
    for id in CaseId::EVAL {
        dir.seed("model", id, 6., 1, 1);
        dir.seed(
            "template",
            id,
            8.,
            1,
            usize::from(Workflow::fixtures().fixture(id).is_general),
        );
    }
    let view = render(&Value::Null, &[], 0, &dir.0);
    assert!(view.contains("兩組皆有漏項") && view.contains("一般組較高"));
    // 兩組漏項率一樣，仍然是有漏項。
    assert!(plan::day30(&dir.review()) == plan::Day30::Missing);
    assert!(plan::model_gaps(&dir.review()).contains(&"模型輔助有漏項"));
}

/// 報告第 30 天決定表的每一列，由上往下。
#[test]
fn day_thirty_follows_the_reported_table_from_the_top() {
    use plan::Day30::*;
    let at = |dir: &Sandbox| plan::day30(&dir.review());
    let dir = Sandbox::new();
    assert_eq!(at(&dir), Unfinished);
    for id in CaseId::EVAL {
        dir.seed("template", id, 8., 1, 0);
    }
    // 只比人工和固定範本，十床都快就可以送審。模型輔助還沒做，不影響。
    assert_eq!(at(&dir), Ready);
    let gaps = plan::model_gaps(&dir.review());
    assert!(gaps.iter().any(|g| g.contains("十床完整配對")), "{gaps:?}");

    // 一床沒有比較快仍算省時，兩床就不算。人工是 12 分鐘。
    dir.seed("template", CaseId::Eval01, 12., 2, 0);
    assert_eq!(at(&dir), Ready);
    dir.seed("template", CaseId::Eval02, 12., 2, 0);
    assert_eq!(at(&dir), Slower);
    // 九床較快，但有一床多花很多，平均沒有較少。
    dir.seed("template", CaseId::Eval02, 8., 3, 0);
    dir.seed("template", CaseId::Eval01, 16.9, 3, 0);
    assert_eq!(at(&dir), Ready);
    for id in &CaseId::EVAL[1..] {
        dir.seed("template", *id, 11.9, 4, 0);
    }
    assert_eq!(at(&dir), Slower);

    // 漏項排在省時前面，危害又排在漏項前面。
    dir.seed("template", CaseId::Eval03, 11.9, 5, 1);
    assert_eq!(at(&dir), Missing);
    database::open(&dir.0)
        .unwrap()
        .execute("DELETE FROM ratings WHERE case_id=?1", ["EVAL-04"])
        .unwrap();
    assert_eq!(at(&dir), Unfinished);
    let batch = Batch::new("", "template", "1").unwrap();
    let mut store = EvaluationStore::new(&dir.0, Workflow::fixtures().cases[3..].to_vec())
        .batch_view(&batch)
        .unwrap();
    let mut worst = *store.entry("EVAL-05").unwrap().1.record;
    worst.confirmed.grade = Some(2);
    crate::assessment::save_rating(
        &database::open(&dir.0).unwrap(),
        &batch,
        "EVAL-05",
        &EvalEntry::new(9, worst),
    )
    .unwrap();
    assert_eq!(at(&dir), Harm);
    let page = render(&Value::Null, &[], 0, &dir.0);
    assert_eq!(page.matches("符合這一列").count(), 1);
    assert_eq!(page.matches("data-now").count(), 1);
}

#[test]
fn the_model_can_be_dropped_without_blocking_the_template() {
    let dir = Sandbox::new();
    for id in CaseId::EVAL {
        dir.seed("template", id, 8., 1, 0);
        // 模型比人工快，但沒有比固定範本快。
        dir.seed("model", id, 9., 1, 0);
    }
    assert_eq!(plan::day30(&dir.review()), plan::Day30::Ready);
    assert_eq!(plan::model_gaps(&dir.review()), ["模型輔助沒有比固定範本省時"]);
    let mut data = Value::Null;
    let err = update(&mut data, &dir.ask("0", "both", "next"), &dir.0).unwrap_err();
    assert!(err.contains("沒有比固定範本省時"), "{err}");

    // 三項確認少一項都不能送審。
    for (key, scope) in [("checked", "template"), ("clean", "template")] {
        let mut f = dir.ask("0", scope, "next");
        set(&mut f, key, "no");
        assert!(update(&mut data, &f, &dir.0).is_err(), "{key}");
    }
    update(&mut data, &dir.ask("0", "template", "next"), &dir.0).unwrap();

    // 送審以後停用模型，固定範本的決議仍然有效。
    let db = database::open(&dir.0).unwrap();
    database::governance_event(&db, "model", generation::MODEL, generation::PROMPT, "paused", "測試", "QA").unwrap();
    let view = render(&data, &[], 1, &dir.0);
    assert!(!view.contains("資料已變"), "停用模型不該讓固定範本的決議失效");
    assert_eq!(plan::day30(&dir.review()), plan::Day30::Ready);
    // 停用固定範本就要重看。
    database::governance_event(&db, "template", generation::TEMPLATE, generation::RULES, "paused", "測試", "QA").unwrap();
    assert_eq!(plan::day30(&dir.review()), plan::Day30::Unfinished);
    assert!(render(&data, &[], 1, &dir.0).contains("資料已變"));
}

#[test]
fn two_way_comparisons_can_reach_the_second_stage() {
    let dir = Sandbox::new();
    let mut data = Value::Null;
    for id in CaseId::EVAL {
        dir.seed("template", id, 8., 1, 0);
    }
    update(&mut data, &dir.ask("0", "template", "next"), &dir.0).unwrap();
    let step = dir.ask("1", "template", "next");
    assert!(update(&mut data, &step, &dir.0).is_err());
    let mut reading = dir.form("reading");
    add(
        &mut reading,
        &[
            ("case", "EVAL-01"),
            ("order", "ABC"),
            ("edits0", "1"),
            ("edits2", "1"),
            ("understood0", "yes"),
            ("understood2", "yes"),
            ("evidence", "DOC2"),
        ],
    );
    // 沒有做模型輔助，就不能填三種的順序。
    assert!(update(&mut data, &reading, &dir.0).is_err());
    set(&mut reading, "order", "AC");
    for id in CaseId::EVAL {
        set(&mut reading, "case", id.as_str());
        update(&mut data, &reading, &dir.0).unwrap();
    }
    update(&mut data, &step, &dir.0).unwrap();
    // 前一階段沒有把模型一起送審，後面不能突然加回來。
    let err = update(&mut data, &dir.ask("1", "both", "next"), &dir.0).unwrap_err();
    assert!(err.contains("前一階段沒有把模型輔助送審"), "{err}");
}

#[test]
fn decisions_saved_before_the_scope_field_still_open() {
    let dir = Sandbox::new();
    let batch = key(&Batch::new("", "model", "1").unwrap());
    let old = serde_json::json!({"selected": batch, "trials": {batch.clone(): {"checks": {}, "assumptions": null, "decisions": [
        {"stage": 0, "decision": "hold", "snapshot": "舊", "owner": "QA", "report": "OLD1", "sample": 3, "recorded": "2026-12-20T01:00:00.000Z"}
    ]}}});
    let view = render(&old, &[], 1, &dir.0);
    assert!(view.contains("OLD1") && view.contains("固定範本和模型輔助") && view.contains("資料已變"));
}

#[test]
fn break_even_handles_zero_cost_negative_minutes_and_fractional_threshold() {
    let dir = Sandbox::new();
    let mut data = Value::Null;
    let mut f = dir.form("cost");
    add(
        &mut f,
        &[
            ("basis", "A"),
            ("cost_ref", "H01"),
            ("setup", "3600"),
            ("monthly", "0"),
            ("hour", "300"),
            ("volume0", "20"),
            ("saved0", "-1"),
            ("variable0", "0"),
            ("volume1", "30"),
            ("saved1", "2"),
            ("variable1", "0"),
            ("volume2", "120"),
            ("saved2", "2"),
            ("variable2", "1"),
        ],
    );
    update(&mut data, &f, &dir.0).unwrap();
    let html = render(&data, &[], 1, &dir.0);
    assert!(
        html.contains("-133.3%")
            && html.contains(">30 份<")
            && html.contains(">34 份<")
            && html.contains("增量無助")
    );
    f[5].1 = "0".into();
    update(&mut data, &f, &dir.0).unwrap();
    assert!(render(&data, &[], 2, &dir.0).contains("成本為零"));
    f[5].1 = "-3".into();
    assert!(update(&mut data, &f, &dir.0).is_err());
    f[5].1 = "3600".into();
    f[9].1 = "NaN".into();
    assert!(update(&mut data, &f, &dir.0).is_err());
}

#[test]
fn decisions_require_ordered_same_version_evidence() {
    let dir = Sandbox::new();
    for id in CaseId::EVAL {
        dir.seed("model", id, 6., 1, 0);
        dir.seed("template", id, 8., 1, 0);
    }
    let mut data = Value::Null;
    let mut step = dir.ask("1", "both", "next");
    assert!(update(&mut data, &step, &dir.0).is_err());
    set(&mut step, "stage", "0");
    set(&mut step, "week1", "no");
    assert!(update(&mut data, &step, &dir.0).is_err());
    set(&mut step, "week1", "yes");
    update(&mut data, &step, &dir.0).unwrap();
    set(&mut step, "stage", "1");
    assert!(update(&mut data, &step, &dir.0).is_err());
    let mut reading = dir.form("reading");
    add(
        &mut reading,
        &[
            ("case", "EVAL-01"),
            ("order", "ABC"),
            ("edits0", "1"),
            ("edits1", "1"),
            ("edits2", "1"),
            ("understood0", "yes"),
            ("understood1", "yes"),
            ("understood2", "yes"),
            ("evidence", "DOC2"),
        ],
    );
    for id in CaseId::EVAL {
        reading[3].1 = id.as_str().into();
        update(&mut data, &reading, &dir.0).unwrap();
    }
    update(&mut data, &step, &dir.0).unwrap();
    set(&mut step, "stage", "2");
    assert!(update(&mut data, &step, &dir.0).is_err());
    let mut cost = dir.form("cost");
    add(
        &mut cost,
        &[
            ("basis", "C"),
            ("cost_ref", "H02"),
            ("setup", "3600"),
            ("monthly", "200"),
            ("hour", "300"),
            ("volume0", "30"),
            ("saved0", "0"),
            ("variable0", "0"),
            ("volume1", "80"),
            ("saved1", "2"),
            ("variable1", "0"),
            ("volume2", "120"),
            ("saved2", "2"),
            ("variable2", "0"),
        ],
    );
    update(&mut data, &cost, &dir.0).unwrap();
    // 第三階段另取兩批各十床，填十床不夠。
    assert!(update(&mut data, &step, &dir.0).unwrap_err().contains("20 床"));
    set(&mut step, "sample", "20");
    update(&mut data, &step, &dir.0).unwrap();
    assert_eq!(
        render(&data, &[], 7, &dir.0)
            .matches("建議進階</td>")
            .count(),
        3
    );
    dir.seed("model", CaseId::Eval02, 4., 2, 0);
    assert!(update(&mut data, &step, &dir.0).is_err());
    assert_eq!(render(&data, &[], 8, &dir.0).matches("資料已變").count(), 3);
}
