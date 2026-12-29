use super::*;
use serde_json::json;

fn fields(input: &str) -> Vec<(String, String)> {
    input
        .split_ascii_whitespace()
        .map(|s| {
            let (key, val) = s.split_once('=').unwrap();
            (key.into(), val.into())
        })
        .collect()
}
fn record(data: &mut Value, input: &str) -> Result<String> {
    let mut f = fields(input);
    if get(&f, "actor").is_empty() {
        f.push(("actor".into(), "RN01".into()));
    }
    if get(&f, "minute").is_empty() {
        f.push(("minute".into(), "5".into()));
    }
    if get(&f, "op") != "start" {
        f.push(("incident".into(), "DR-0001".into()));
    }
    let orig = data.clone();
    let out = update(data, &f);
    if out.is_err() {
        assert_eq!(data, &orig, "失敗時必須保留原資料");
    }
    out
}
const NEW: &str = "op=start risk=A01 mode=offline sla=15 stage_DEMO-01=accepted";
const PAUSE: &str = "op=pause suspended=yes pause_ref=P1 minute=1";
const TAKE: &str = "op=take backup=RN02 paper=yes minute=3";
const NOTIFY: &str = "op=notify bed=DEMO-01 sent=4 recipient=RN02 manager=S01 corrected=yes";
const SAVE: &str = "op=save preserved=yes original=LOG01 source=V421";
const BALANCE: &str = "op=balance copies_DEMO-01=1 open_DEMO-01=2 owner_DEMO-01=RN03";
const CAUSE: &str = "op=cause cause=outage fix=restore repair=FIX01 owner=IT01";
const TEST: &str = "op=test build=V430 failed=A01 fixed=G04 fresh=T01 result=pass";
const APPROVE:&str="op=approve decision_kind=allow decision=D1 remains=attention limit=limited accept=yes days=10 actor=S01";

#[test]
fn eight_steps_with_reconciliation_and_separate_approval() {
    let mut data = Value::Null;
    for cmd in [
        NEW, PAUSE, TAKE, NOTIFY, SAVE, BALANCE, CAUSE, TEST, APPROVE,
    ] {
        let page = render(&data, &[], 37);
        let op = get(&fields(cmd), "op").to_owned();
        assert!(page.contains(&format!(r#"name="op" value="{op}""#)));
        assert!(page.contains(r#"name="revision" value="37""#));
        record(&mut data, cmd).unwrap();
    }
    let page = render(&data, &[], 38);
    for name in [
        "已模擬核准",
        "DR-0001",
        "已承接",
        "未結 2 件",
        "RN03",
        "S01",
        "核准單 D1",
        "10 天內複查",
        "/admin/governance",
        "/admin/safety?risk=A01",
    ] {
        assert!(page.contains(name), "{name}");
    }
    assert!(record(&mut data, APPROVE).is_err());
    record(
        &mut data,
        "op=start risk=L02 mode=model sla=5 stage_EVAL-01=draft",
    )
    .unwrap();
    assert_eq!(data["incidents"].as_array().unwrap().len(), 2);
    assert_eq!(data["incidents"][1]["id"], "DR-0002");
    assert!(render(&data, &[], 39).contains(crate::generation::PROMPT));
}

#[test]
fn delayed_receipts_require_proxy_escalation_and_every_bed() {
    let mut data = Value::Null;
    record(&mut data, &format!("{NEW} stage_EVAL-01=published")).unwrap();
    assert!(record(&mut data, TAKE).is_err());
    record(&mut data, PAUSE).unwrap();
    assert!(record(&mut data, "op=take paper=yes backup=rn01").is_err());
    record(&mut data, TAKE).unwrap();
    assert!(record(&mut data, &NOTIFY.replace("sent=4", "sent=1")).is_err());
    record(&mut data, NOTIFY).unwrap();
    assert!(record(&mut data, NOTIFY).is_err());
    assert!(record(&mut data, SAVE).is_err());
    let late = NOTIFY.replace("DEMO-01", "EVAL-01") + " minute=16";
    assert!(record(&mut data, &late).is_err());
    assert!(record(&mut data, &(late.replace("RN02", "RN03") + " escalate=yes")).is_err());
    record(&mut data, &(late + " escalate=yes")).unwrap();
    assert!(render(&data, &[], 5).contains("逾時，由代理人簽收"));
    assert!(record(&mut data, SAVE).is_err());
    record(&mut data, &format!("{SAVE} minute=18")).unwrap();
    assert!(record(&mut data, &format!("{BALANCE} minute=18")).is_err());
    record(
        &mut data,
        "op=balance minute=19 copies_DEMO-01=2 open_DEMO-01=0 copies_EVAL-01=0 open_EVAL-01=1",
    )
    .unwrap();
    let page = render(&data, &[], 6);
    for mark in ["漏補 1 份", "重複 1 份", "無人承接 1 件"] {
        assert!(page.contains(mark));
    }
    assert!(record(&mut data, &format!("{CAUSE} minute=20")).is_err());
    record(
        &mut data,
        &format!("{BALANCE} minute=20 copies_EVAL-01=1 open_EVAL-01=0"),
    )
    .unwrap();
    let page = render(&data, &[], 7);
    assert!(page.contains("漏補 1 份") && page.contains("漏補 0 份"));
    record(&mut data, &format!("{CAUSE} minute=21")).unwrap();
}

#[test]
fn missing_evidence_or_rejected_decision_cannot_close() {
    let mut data = Value::Null;
    for cmd in [NEW, PAUSE, TAKE, NOTIFY, SAVE, BALANCE, CAUSE] {
        record(&mut data, cmd).unwrap();
    }
    assert!(record(&mut data, &TEST.replace("fresh=T01", "fresh=g04")).is_err());
    assert!(record(&mut data, &TEST.replace("fresh=T01", "")).is_err());
    record(&mut data, &TEST.replace("result=pass", "result=fail")).unwrap();
    assert!(record(&mut data, APPROVE).is_err());
    record(&mut data, CAUSE).unwrap();
    record(&mut data, TEST).unwrap();
    for invalid in [
        APPROVE.replace("S01", "rn01"),
        APPROVE.replace("accept=yes", ""),
        APPROVE.replace("days=10", "days=0"),
    ] {
        assert!(record(&mut data, &invalid).is_err());
    }
    record(
        &mut data,
        "op=approve actor=S01 decision_kind=hold decision=D3 remains=attention",
    )
    .unwrap();
    assert_eq!(
        data["incidents"][0]["events"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["next"],
        "cause"
    );
    assert!(record(&mut data, APPROVE).is_err());
}
#[test]
fn codes_only_history_and_blank_backup_sheet() {
    let mut data = Value::Null;
    for input in [
        NEW.replace("stage_DEMO-01", "stage_BAD"),
        NEW.replace("A01", "X02"),
        NEW.to_owned() + " actor=姓名",
        NEW.to_owned() + " op=stop",
        NEW.replace("sla=15", "sla=-1"),
    ] {
        assert!(record(&mut data, &input).is_err());
    }
    record(&mut data, NEW).unwrap();
    assert!(record(&mut data, "op=stop stop_id=DR-0009").is_err());
    record(&mut data, "op=stop stop_id=DR-0001").unwrap();
    let history = render(&data, &[], 2);
    assert!(history.contains("已中止，未核准") && !history.contains("已模擬核准"));
    let blank = render(&data, &fields("paper=1"), 2);
    assert!(blank.contains("停機備援單") && !blank.contains("DR-0001") && !blank.contains("<form"));
    let mut bad = json!({"incidents":[{}]});
    assert!(record(&mut bad, NEW).is_err());
}
