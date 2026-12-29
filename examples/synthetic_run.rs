//! Offline reproducibility harness. No scores or user progress are written.
use handoff_core::{clinical, engine::AbortToken, generation, isbar, workflow::Workflow, CaseId};
use std::{fs::OpenOptions, io::Write, path::PathBuf, time::Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let path = PathBuf::from(args.next().expect("請指定新的結果目錄"));
    std::fs::create_dir_all(&path).unwrap();
    let items = Workflow::initial_state();
    let requested = args
        .map(|s| CaseId::parse(&s).expect("未知合成案例"))
        .collect::<Vec<_>>();
    for id in if requested.is_empty() {
        CaseId::EVAL.to_vec()
    } else {
        requested
    } {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path.join(format!("{}.json", id.as_str())))
            .unwrap();
        let fx = Workflow::fixtures().fixture(id);
        let mut state = items[id.idx()].clone();
        if id == CaseId::Demo02 {
            state = Workflow::apply(
                &state,
                id,
                "resolve",
                &Default::default(),
                false,
                handoff_core::ISO8601::now_ms(),
            )
            .unwrap();
        }
        let case = &state;
        let mut run = generation::round("model");
        if let Ok(version) = std::env::var("HANDOFF_TRIAL_PROMPT") {
            assert!(
                generation::observation_prompt("", &version).is_some(),
                "未知的試驗提示版本"
            );
            run.prompt = version;
        }
        let start = Instant::now();
        let draft = generation::model(&root, fx, case, &AbortToken::new(), &mut run);
        let elapsed = start.elapsed().as_millis();
        let template = generation::template(fx, case, &AbortToken::new());
        let mut trial = case.clone();
        trial.draft = draft.draft.clone();
        let checks = clinical::issues(id, &trial);
        println!(
            "{} {:?} / {} ms / {} output tokens / {} issues",
            id.as_str(),
            draft.reason,
            elapsed,
            run.output_tokens,
            checks.len()
        );
        let evidence = serde_json::json!({"case":id.as_str(),"model":run.model,"prompt_version":run.prompt,
            "input":run.model_input,"raw":run.raw,"output":draft.draft,"template":template.draft,
            "duration_ms":elapsed,"input_tokens":run.input_tokens,"output_tokens":run.output_tokens,
            "five_columns":isbar::parse(&trial.draft).is_some(),"mechanical_issues":checks,
            "fallback_reason":draft.reason,"human_minutes":null,"clinical_grades":null,"captured_at":handoff_core::ISO8601::now(),"run_id":run.id,"model_scope":"P2-current-observation","checklist_count":fx.required_count,"unmatched":clinical::needs_review(id,&trial)});
        file.write_all(&serde_json::to_vec_pretty(&evidence).unwrap())
            .unwrap();
    }
}
