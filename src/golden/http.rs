//! 合成測試的瀏覽與單題重跑。獨立於工作站 13 床，不寫入正式演練進度。
use super::{
    bad, err, forbid, not_found, AppError, HttpRequest, Portal, Role, ServerEngine, SyncDispatch,
    CT_JSON, O,
};
use crate::{golden, render};
use serde_json::Value;
use std::sync::OnceLock;

pub(crate) fn report() -> &'static Value {
    static ORIGINAL: OnceLock<Value> = OnceLock::new();
    ORIGINAL.get_or_init(|| {
        let contents = include_str!("../../evidence/week15/report.json");
        match serde_json::from_str::<Value>(contents) {
            Ok(v) if golden::verify_report(&v).is_ok() => v,
            _ => golden::empty(),
        }
    })
}
impl ServerEngine {
    pub(super) fn desk_view(
        &self,
        req: &HttpRequest<'_>,
        portal: Portal,
        sp: &str,
        query: &[(String, String)],
    ) -> Result<SyncDispatch, AppError> {
        let (role, _) = self.golden_user(req, portal)?;
        let (cases, ver) = {
            let state = self.lock();
            (state.cases.clone(), state.state_version)
        };
        match sp {
            "/triage" => Self::done(Self::hresp(
                200,
                render::triage::page(&cases, ver, query)?,
            )),
            "/triage.csv" => Self::done(Self::dyn_r(
                200,
                Some("text/csv; charset=utf-8"),
                "private, no-store",
                render::triage::export(&cases, ver, query)?,
                vec![(
                    "Content-Disposition",
                    O(format!("attachment; filename=handoff-review-{ver}.csv")),
                )],
            )),
            "/speech" if query.is_empty() => Self::done(Self::hresp(
                200,
                render::desk::speech(role,ver,None),
            )),
            "/quality.json" if query.is_empty() => {
                let doc=report();
                let speech=crate::audio::evidence().map_err(|e|err(503,"SPEECH_EVIDENCE",e))?;
                let data=render::desk::quality_receipt(doc,&speech)
                    .ok_or_else(||err(503,"NO_REPORT","驗收原件不完整，暫緩匯出。"))?;
                let bytes=serde_json::to_vec_pretty(&data).map_err(|_|bad("無法整理驗收摘要。"))?;
                Self::done(Self::dyn_r(
                    200,Some(CT_JSON),"private, no-store",bytes,
                    vec![("Content-Disposition",O("attachment; filename=handoff-quality-summary.json".to_owned()))],
                ))
            }
            _=>Err(bad("此頁不接受額外參數。")),
        }
    }

    pub(super) fn desk_speech(
        &self,
        req: &HttpRequest<'_>,
        portal: Portal,
        fields: &[(String,String)],
    ) -> Result<SyncDispatch,AppError> {
        let (role, ver) = self.golden_user(req,portal)?;
        if req.url!="/admin/speech" || req.body.len()>64
            || !matches!(fields,[(name,value)] if name=="consent" && value=="yes") {
            return Err(bad("請先勾選確認，且僅能檢視固定的合成語音結果。"));
        }
        let data=crate::audio::evidence().map_err(|e|err(503,"SPEECH_EVIDENCE",e))?;
        Self::done(Self::hresp(200,render::desk::speech(role,ver,Some(&data))))
    }

    fn golden_user(
        &self,
        req: &HttpRequest<'_>,
        portal: Portal,
    ) -> Result<(Role, usize), AppError> {
        let denied = "僅限教學管理者使用合成測試。";
        if portal != Portal::Back {
            return Err(forbid(denied));
        }
        let mut state = self.lock();
        let actor = self.auth(&mut state, req, portal, Some(denied))?;
        if actor != Role::Admin {
            return Err(forbid(denied));
        }
        if state.stopped {
            return Err(err(503, "CLOSED", "工作站已關閉。"));
        }
        Ok((actor, state.state_version))
    }
    pub(super) fn golden_view(
        &self,
        req: &HttpRequest<'_>,
        portal: Portal,
        sp: &str,
        qs: &[(String, String)],
    ) -> Result<SyncDispatch, AppError> {
        let (user, ver) = self.golden_user(req, portal)?;
        let doc = report();
        let html = match (sp, qs) {
            ("/golden/pilot.json" | "/golden/quote.json", []) => {
                let tag = if sp.ends_with("/pilot.json") {
                    "pilot"
                } else {
                    "quote"
                };
                let (raw, _) = render::golden::archive(tag)
                    .ok_or_else(|| err(503, "NO_ARCHIVE", "歷史試跑原件未通過校驗。"))?;
                return Self::done(Self::dyn_r(
                    200,
                    Some(CT_JSON),
                    "private, no-store",
                    raw.to_vec(),
                    vec![(
                        "Content-Disposition",
                        O(format!("attachment; filename=TW-G15-1.0-{tag}.json")),
                    )],
                ));
            }
            ("/golden", []) => render::golden::page(user, ver, None, None, doc, None),
            ("/golden", [(key, value)])
                if key == "case" && golden::IDS.contains(&value.as_str()) =>
            {
                render::golden::page(user, ver, Some(value.as_str()), None, doc, None)
            }
            ("/golden", [(key, value)]) if key == "section" && value == "blind" => {
                render::golden::page(user, ver, None, Some("blind"), doc, None)
            }
            ("/golden/peer" | "/golden/governance", []) => {
                render::peer::page(user, ver, sp == "/golden/governance", doc)
            }
            ("/golden/export.json", []) => {
                if doc["trials"].as_array().is_none_or(|r| r.len() != 42) {
                    return Err(err(503, "NO_REPORT", "目前沒有可驗證的完整試跑紀錄。"));
                }
                let raw = serde_json::to_vec_pretty(doc).map_err(|_| bad("測試集無法匯出。"))?;
                return Self::done(Self::dyn_r(
                    200,
                    Some(CT_JSON),
                    "private, no-store",
                    raw,
                    vec![(
                        "Content-Disposition",
                        O("attachment; filename=TW-G15-1.0-4.2.0-results.json".to_owned()),
                    )],
                ));
            }
            _ => return Err(not_found("找不到這個測試頁面。")),
        };
        Self::done(Self::hresp(200, html))
    }
    pub(super) fn golden_trial(
        &self,
        req: &HttpRequest<'_>,
        portal: Portal,
        form: &[(String, String)],
    ) -> Result<SyncDispatch, AppError> {
        self.golden_user(req, portal)?;
        let get = |k: &str| {
            form.iter()
                .find(|(name, _)| name == k)
                .map(|(_, v)| v.as_str())
        };
        let (Some(id), Some(mode), Some("yes")) = (get("case"), get("mode"), get("consent")) else {
            return Err(bad("請先確認只使用合成資料。"));
        };
        if req.url != "/admin/golden/run"
            || req.body.len() > 200
            || form.len() != 3
            || !golden::IDS.contains(&id)
            || !matches!(mode, "blind" | "sample")
            || mode == "blind" && !matches!(id, "G01" | "G09")
        {
            return Err(bad("只能重跑畫面列出的固定題卡。"));
        }
        let t = golden::run_one(&self.site_dir, id).map_err(|_| bad("題庫驗證失敗，未重跑。"))?;
        let (user, ver) = self.golden_user(req, portal)?;
        Self::done(Self::hresp(
            200,
            render::golden::page(
                user,
                ver,
                Some(id),
                (mode == "blind").then_some("blind"),
                report(),
                Some(&t),
            ),
        ))
    }
}
