use super::{bad, err, forbid, HttpRequest, HttpResponse, ServerEngine, SyncDispatch};
use crate::{audio, render, AppError, Portal, Role};
use serde_json::{json, Value};

impl ServerEngine {
    fn speech_user(&self, req: &HttpRequest<'_>, portal: Portal) -> Result<usize, AppError> {
        let deny = "僅交班護理師可以進入這項合成演練。";
        if portal != Portal::Front {
            return Err(forbid(deny));
        }
        let mut s = self.lock();
        if self.auth(&mut s, req, portal, None)? != Role::Outgoing {
            return Err(forbid(deny));
        }
        if s.stopped {
            return Err(err(503, "CLOSED", "工作站已關閉。"));
        }
        Ok(s.state_version)
    }
    pub(super) fn speech_page(
        &self,
        req: &HttpRequest<'_>,
        portal: Portal,
        form: Option<&[(String, String)]>,
    ) -> Result<SyncDispatch, AppError> {
        let ver = self.speech_user(req, portal)?;
        if req.url != "/audio-lab" || req.body.len() > 128 {
            return Err(bad("請使用這一頁的語音示範表單。"));
        }
        let Some(fields) = form else {
            return Self::done(Self::hresp(
                200,
                render::audio::page(Role::Outgoing, ver, &Value::Null, false, None),
            ));
        };
        let field = |key: &str| {
            fields
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        };
        if field("consent") != Some("yes") {
            return Err(bad("請先確認本次使用的是合成音檔。"));
        }
        let rerun = match (field("action"), field("id"), fields.len()) {
            (Some("show"), None, 2) => None,
            (Some("retry"), Some(id), 3) if audio::IDS.contains(&id) => Some(id),
            _ => return Err(bad("只接受六段指定示範音檔，請勿上傳資料。")),
        };
        let doc = audio::view(&self.site_dir).map_err(|e| err(503, "SPEECH_EVIDENCE", e))?;
        let live =
            rerun.map(|id| audio::retry(&self.site_dir, id).unwrap_or_else(|e| json!({"error":e})));
        let ver = self.speech_user(req, portal)?;
        let html = render::audio::page(Role::Outgoing, ver, &doc, true, live.as_ref());
        let mut response = Self::hresp(200, html);
        // A consented response is the only route allowed inline media.
        if let HttpResponse::Dynamic { headers, .. } = &mut response {
            if let Some((_, value)) = headers
                .iter_mut()
                .find(|(k, _)| *k == "Content-Security-Policy")
            {
                *value = format!("{value}; media-src 'self' data:").into();
            }
        }
        Self::done(response)
    }
}
