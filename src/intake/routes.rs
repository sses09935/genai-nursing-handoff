//! The review guard authenticates the page scope without exposing a login
//! cookie to the DOM. A new tab for another bed cannot reuse this consent.
use super::{bad, err, forbid, stale, HttpRequest, ServerEngine, SyncDispatch};
use crate::{intake, render, workflow::Workflow, AppError, CaseId, CaseState, Portal, Role};
use sha2::{Digest, Sha256};

const DENIED: &str = "此頁僅供交班護理師使用。";

impl ServerEngine {
    fn intake_guard(&self, req: &HttpRequest<'_>, id: CaseId, revision: i64) -> String {
        let mut digest = Sha256::new();
        digest.update(b"intake-form-v1");
        digest.update(self.boot_id.as_bytes());
        digest.update(
            Self::tok(req.cookie, Portal::Front)
                .unwrap_or_default()
                .as_bytes(),
        );
        digest.update(id.as_str().as_bytes());
        digest.update(revision.to_le_bytes());
        format!("{:x}", digest.finalize())
    }
    pub(super) fn intake_page(
        &self,
        req: &HttpRequest<'_>,
        portal: Portal,
        qs: &[(String, String)],
    ) -> Result<SyncDispatch, AppError> {
        if portal != Portal::Front {
            return Err(forbid(DENIED));
        }
        let mut s = self.lock();
        if self.auth(&mut s, req, portal, None)? != Role::Outgoing {
            return Err(forbid(DENIED));
        }
        let id = match qs {
            // 沒有指定床位時，先接續還沒校對完的那床，再找還能開始的床。
            [] => {
                let bed = |test: fn(&CaseState) -> bool| {
                    std::iter::once(CaseId::Eval01).chain(CaseId::ALL).find(|id| test(&s.cases[id.idx()]))
                };
                bed(crate::intake::pending).or_else(|| bed(crate::intake::can_start)).unwrap_or(CaseId::Eval01)
            }
            [(name, value)] if name == "bed" => {
                CaseId::parse(value).ok_or_else(|| bad("請選擇內建的合成床位。"))?
            }
            _ => return Err(bad("請一次選擇一個合成床位。")),
        };
        let rev = s.revisions[id.idx()];
        let current = &s.cases[id.idx()];
        let html = render::intake::page(
            Role::Outgoing,
            Workflow::fixtures().fixture(id),
            current,
            current.details.intake.as_ref(),
            rev,
            s.state_version,
            &self.intake_guard(req, id, rev),
            None,
            None,
        );
        Self::done(Self::hresp(200, html))
    }
    pub(super) fn intake_post(
        &self,
        req: &HttpRequest<'_>,
        portal: Portal,
        form: &[(String, String)],
    ) -> Result<SyncDispatch, AppError> {
        if portal != Portal::Front {
            return Err(forbid(DENIED));
        }
        let mut s = self.lock();
        if self.auth(&mut s, req, portal, None)? != Role::Outgoing {
            return Err(forbid(DENIED));
        }
        if s.stopped {
            return Err(err(503, "CLOSED", "工作站已關閉。"));
        }
        if req.url != "/intake" || req.body.len() > 8192 {
            return Err(bad("僅接受本機逐句核對表單。"));
        }
        let get = |key: &str| {
            form.iter()
                .find(|(name, _)| name == key)
                .map(|(_, v)| v.as_str())
        };
        let id = get("bed")
            .and_then(CaseId::parse)
            .ok_or_else(|| bad("請選擇一個合成床位。"))?;
        let idx = id.idx();
        let rev = s.revisions[idx];
        let guard = self.intake_guard(req, id, rev);
        if get("revision").and_then(|v| v.parse::<i64>().ok()) != Some(rev)
            || !get("boot").is_some_and(|g| Self::ct_eq(g, &guard))
        {
            return Err(stale(
                "床位、版本或登入狀態已變更，未寫入。請重新開啟這床的逐句核對頁。",
            ));
        }
        if s.generating.contains_key(&id) {
            return Err(stale("這床正在起草，不能變更輸入。"));
        }
        let current = &s.cases[idx];
        let next = match intake::transition(id, current, form, || Self::rand_hex(16)) {
            Ok(value) => value,
            Err(e) => {
                let partial = intake::show_selections(current, form);
                let html = render::intake::page(
                    Role::Outgoing,
                    Workflow::fixtures().fixture(id),
                    current,
                    partial.as_ref().or(current.details.intake.as_ref()),
                    rev,
                    s.state_version,
                    &guard,
                    None,
                    Some(&e.message),
                );
                return Self::done(Self::hresp(e.status, html));
            }
        };
        let next_rev = rev
            .checked_add(1)
            .ok_or_else(|| stale("修訂號已達上限。請先備份進度。"))?;
        let target = if intake::pending(&next) {
            format!("/intake?bed={}#intake-input", id.as_str())
        } else {
            format!("/case/{}#handoff-check", id.as_str())
        };
        s.cases[idx] = next;
        s.revisions[idx] = next_rev;
        s.pristine = false;
        let version = self.commit(&mut s, &[id])?;
        drop(s);
        self.emit_ev(version);
        Self::redir_done(303, target, Vec::new())
    }

    /// The private SQLite document and full backup retain the masked script.
    /// Management state/action APIs can inspect the clinical source, not the
    /// transcript, exercise session token or deliberately erroneous draft.
    pub(super) fn limited_view(item: &CaseState, role: Role) -> Vec<u8> {
        if role == Role::Admin && item.details.intake.is_some() {
            let mut projection = item.clone();
            projection.details.intake = None;
            Self::view(&projection, role, None)
        } else {
            Self::view(item, role, None)
        }
    }
}
