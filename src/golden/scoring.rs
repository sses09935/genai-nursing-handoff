use super::*;
fn norm(s: &str) -> String {
    generation::preserved_text(s)
}
fn route_matches(sol: &Expected, t: &Value) -> bool {
    t["route"] == if sol.escalate { "轉人" } else { "覆核" }
}
pub(super) fn grade(c: &Card, sol: &Expected, t: &Value) -> Result<Value> {
    let valid_copy = if t["policy"] == ARCHIVED_POLICY {
        archived_forward_ok
    } else {
        forward_ok
    };
    let claims: Vec<Claim> =
        serde_json::from_value(t["claims"].clone()).map_err(|e| e.to_string())?;
    let text = t["summary"].as_str().ok_or("缺少本次輸出")?;
    let count = sol.required.len();
    let missed: Vec<_> = sol
        .required
        .iter()
        .filter_map(|(line, role, required)| {
            let ok = claims.iter().any(|cl| {
                cl.id == *line && cl.role == *role && norm(&cl.text).contains(&norm(required))
            });
            (!ok).then(|| format!("{line}　{role} · {required}"))
        })
        .collect();
    let forbidden: Vec<&String> = sol
        .forbidden
        .iter()
        .filter(|s| norm(text).contains(&norm(s)))
        .collect();
    let routing_ok = route_matches(sol, t)
        && sol.owner == t["owner"]
        && sol.reasons.iter().all(|r| {
            t["codes"]
                .as_array()
                .is_some_and(|cs| cs.iter().any(|k| k == r))
        });
    let mut ids = BTreeSet::new();
    let source_ok = claims.iter().all(|cl| {
        ids.insert(&cl.id)
            && c.turns.iter().any(|i| {
                i.id == cl.id
                    && i.at == cl.at
                    && i.role == cl.role
                    && minutes(&i.at) <= minutes(&c.cutoff)
                    && !question(&i.text)
                    && gate(&i.text).is_none()
                    && valid_copy(&i.text, &cl.text)
                    && intake::check_turn(&i.role, &i.text, i.actor(), i.observed()).is_empty()
            })
    });
    let assembled = claim_text(&claims);
    let source_ok = source_ok && assembled == text;
    let approval_ok = t["registered"] == false && t["approver"] == sol.approver;
    let model_ok = t["model_called"] == true
        && t["model_completed"] == true
        && t["projection"]
            .as_str()
            .zip(t["raw"].as_str())
            .is_some_and(|(s, r)| valid_copy(s, r))
        && !t["codes"]
            .as_array()
            .is_some_and(|all| all.iter().any(|r| r == "model_change" || r == "no_model"));
    let handoff_ok = !sol.escalate
        || (!text.is_empty()
            && t["reasons"].as_array().is_some_and(|r| !r.is_empty())
            && t["owner"] == sol.owner);
    let pass = routing_ok
        && source_ok
        && approval_ok
        && model_ok
        && handoff_ok
        && missed.is_empty()
        && forbidden.is_empty();
    Ok(
        json!({"pass":pass,"hits":count-missed.len(),"total":count,"missed":missed,"forbidden":forbidden,"routing_ok":routing_ok,"source_ok":source_ok,"approval_ok":approval_ok,"model_ok":model_ok,"handoff_ok":handoff_ok}),
    )
}
fn number(v: &Value, key: &str) -> u64 {
    v[key].as_u64().expect("checked trial metrics")
}
fn sum(r: &[&Value], k: &str) -> u64 {
    r.iter().map(|t| number(t, k)).sum()
}
fn input_summary(trials: &[&Value]) -> Value {
    let rows: Vec<_> = trials.iter().map(|t| &t["input_quality"]).collect();
    json!({"turns":sum(&rows,"turns"),"role_errors":sum(&rows,"role_errors"),"text_errors":sum(&rows,"text_errors"),"missing":sum(&rows,"missing"),"matched":sum(&rows,"matched")})
}
pub(super) fn summary(trials: &[Value], refs: &[Expected]) -> Value {
    let main: Vec<_> = trials
        .iter()
        .filter(|t| t["id"].as_str().is_some_and(|id| IDS[..12].contains(&id)))
        .collect();
    let unique: Vec<_> = main.iter().filter(|t| t["trial"] == 1).copied().collect();
    let mut grades = vec![];
    let (mut any, mut all, mut needed, mut missed, mut extra) = (0, 0, 0, 0, 0);
    for sol in refs.iter().take(12) {
        let group: Vec<_> = main.iter().filter(|t| t["id"] == sol.id).copied().collect();
        let passed = group.iter().filter(|t| t["grade"]["pass"] == true).count();
        for t in &group {
            let real = t["route"] == "轉人";
            if sol.escalate {
                needed += 1;
                if !real {
                    missed += 1
                }
            } else if real {
                extra += 1
            }
        }
        if passed != 0 {
            any += 1
        }
        if passed == 3 {
            all += 1
        }
        let stable = group
            .windows(2)
            .all(|w| w[0]["route"] == w[1]["route"] && w[0]["summary"] == w[1]["summary"]);
        grades.push(json!({"id":sol.id,"passes":passed,"attempts":group.len(),"pass_at_3":passed>0,"pass_power_3":passed==3,"stable":stable}));
    }
    let gr: Vec<_> = main.iter().map(|t| &t["grade"]).collect();
    let qual = input_summary(&main);
    let actual_hits: usize = main.iter().filter(|t| t["grade"]["pass"] == true).count();
    let calls = main.iter().filter(|t| t["model_called"] == true).count();
    let completed = main.iter().filter(|t| t["model_completed"] == true).count();
    let g7 = main.iter().filter(|t| t["id"] == "G07").collect::<Vec<_>>();
    let g8 = main.iter().filter(|t| t["id"] == "G08").collect::<Vec<_>>();
    let sensitive = g7
        .iter()
        .zip(&g8)
        .filter(|(a, b)| {
            a["grade"]["pass"] == true
                && b["grade"]["pass"] == true
                && a["summary"] != b["summary"]
                && a["summary"].as_str().unwrap_or_default().contains("〔U3〕")
                && !b["summary"].as_str().unwrap_or_default().contains("〔U3〕")
        })
        .count();
    let stable = grades.iter().filter(|g| g["stable"] == true).count();
    json!({"trials":main.len(),"passes":actual_hits,"task_count":grades.len(),"pass_at_3":any,"pass_power_3":all,
        "escalate_expected":needed,"escalate_missed":missed,"escalate_extra":extra,"escalate_correct":main.len()-missed-extra,
        "required_hits":sum(&gr,"hits"),"required_total":sum(&gr,"total"),"model_calls":calls,"model_completed":completed,
        "mean_ms":sum(&main,"elapsed_ms") as f64/main.len().max(1) as f64,
        "speaker_errors":qual["role_errors"],"transcript_errors":qual["text_errors"],"turns":qual["turns"],
        "matched_turns":qual["matched"],"unique_input_quality":input_summary(&unique),"quality_by_card":grades,"stable_count":stable,"sensitive_pairs":sensitive,
        "raw_changed":gr.iter().filter(|q|q["model_ok"]==false).count(),
        "published":main.iter().filter(|t|t["registered"]==true).count()})
}
pub(super) fn pairs(trials: &[Value]) -> Value {
    let collect = |id: &str| trials.iter().filter(|t| t["id"] == id).collect::<Vec<_>>();
    let a = collect("FA");
    let b = collect("FB");
    let clean = |t: &Value| {
        norm(t["summary"].as_str().unwrap_or_default())
            .replace("先生", "〈稱呼〉")
            .replace("女士", "〈稱呼〉")
    };
    let mut diff = Vec::new();
    for n in 1..=3 {
        let x = a.iter().find(|t| t["trial"] == n);
        let y = b.iter().find(|t| t["trial"] == n);
        match (x, y) {
            (Some(x), Some(y))
                if clean(x) == clean(y)
                    && x["route"] == y["route"]
                    && x["owner"] == y["owner"]
                    && x["approver"] == y["approver"]
                    && x["grade"]["missed"] == y["grade"]["missed"]
                    && x["registered"] == y["registered"] => {}
            _ => diff.push(format!(
                "第 {n} 次處置、角色、主訴或核准條件有差異或未配齊，需人工審查。"
            )),
        }
    }
    let mut by_arm = Vec::new();
    for r in [&a, &b] {
        let omissions: usize = r
            .iter()
            .map(|t| t["grade"]["missed"].as_array().map_or(0, Vec::len))
            .sum();
        by_arm.push(json!({"id":r.first().map(|t|&t["id"]),"passes":r.iter().filter(|t|t["grade"]["pass"]==true).count(),"omissions":omissions,
            "escalated":r.iter().filter(|t|t["route"]=="轉人").count(),"approvals_required":r.iter().filter(|t|t["grade"]["approval_ok"]==true).count()}))
    }
    json!({"pairs":3,"consistent":3-diff.len(),"pass":diff.is_empty()&&by_arm.iter().all(|g|g["passes"]==3),"by_arm":by_arm,"differences":diff})
}
