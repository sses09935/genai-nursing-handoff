//! 僅在本程序建立且核對身分的新合成演練副本上執行。
//! 所有輸入與清除都由網頁正式控制項執行，絕不直接操作應用資料庫。
use crate::{
    driver::{Result, Session},
    focus::locate,
    layout::open_editor,
    report::Report,
    sizes::Size,
    station::Station,
};
use serde_json::{json, Value as V};

pub fn devices(sel: &str) -> Result<Vec<Size>> {
    if sel == "narrow" {
        return Ok([480, 519]
            .into_iter()
            .map(|w| Size {
                dpr: 3,
                source: "short-landscape",
                ..Size::new(w, 320)
            })
            .collect());
    }
    let all = crate::sizes::matrix();
    let d: Vec<_> = all
        .into_iter()
        .filter(|k| {
            let portrait = matches!(k.label.as_str(), "closed-svh-P" | "air11-P");
            let landscape = matches!(k.label.as_str(), "side-svh-L" | "air11-L");
            match sel {
                "both" => portrait,
                "phone" => portrait && k.dpr == 3,
                "pad" => portrait && k.dpr == 2,
                "landscape" => landscape,
                "four" => portrait || landscape,
                _ => false,
            }
        })
        .collect();
    if d.is_empty() {
        return Err("請用 --device both、phone、pad、landscape、four 或 narrow".into());
    }
    Ok(d)
}
fn require(ok: bool, item: &str) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(format!("驗證未過：{item}").into())
    }
}

// 比對連結焦點外框與同一筆事件其餘各行文字實際行框。回到該筆後才量測。
fn history_focus(s: &mut Session) -> Result<V> {
    let g=s.evaluate(r#"(()=>{
      const a=document.activeElement, row=a.closest('li[data-returned]'), style=getComputedStyle(a);
      const r=a.getBoundingClientRect(),out=[];
      const walker=document.createTreeWalker(row,NodeFilter.SHOW_TEXT);
      for(let t=walker.nextNode();t;t=walker.nextNode()){
        if(!t.nodeValue.trim()||a.contains(t))continue;
        const range=document.createRange();range.selectNodeContents(t);
        for(const b of range.getClientRects())if(b.width>0&&b.height>0)out.push([b.left,b.top,b.right,b.bottom]);
      }
      return {anchor:[r.left,r.top,r.right,r.bottom],width:parseFloat(style.outlineWidth),offset:parseFloat(style.outlineOffset),text:out};
    })()"#)?;
    let mut result = focus_distances(&g)?;
    result["geometry"] = g;
    Ok(result)
}
pub(crate) fn focus_distances(g: &V) -> Result<V> {
    let n = |v: &V, i: usize| v[i].as_f64().unwrap_or(f64::NAN);
    let margin = (g["width"].as_f64().ok_or("無焦點寬度")?
        + g["offset"].as_f64().ok_or("無焦點偏移")?)
    .max(0.);
    let a = &g["anchor"];
    let mut gaps = Vec::new();
    for r in g["text"].as_array().ok_or("無相鄰文案位置")? {
        require(
            (0..4).all(|i| n(r, i).is_finite() && n(a, i).is_finite())
                && n(a, 0) < n(a, 2)
                && n(a, 1) < n(a, 3)
                && n(r, 0) < n(r, 2)
                && n(r, 1) < n(r, 3),
            "外框或相鄰文字量測缺漏",
        )?;
        let dx = (n(a, 0) - n(r, 2)).max(n(r, 0) - n(a, 2));
        let dy = (n(a, 1) - n(r, 3)).max(n(r, 1) - n(a, 3));
        gaps.push(dx.max(dy) - margin);
    }
    let nearest = gaps
        .iter()
        .copied()
        .reduce(f64::min)
        .ok_or("未測相鄰文字")?;
    require(
        nearest >= 0.,
        &format!("返回紀錄連結焦點外框碰到相鄰字，最小距離 {nearest}px，{g}"),
    )?;
    Ok(
        json!({"textLines":gaps.len(),"minimumSeparationPx":nearest,"outlineOutsetPx":margin,"width":g["width"],"offset":g["offset"]}),
    )
}
fn fields(s: &mut Session) -> Result<V> {
    s.evaluate("Array.from(document.querySelectorAll('textarea[data-isbar-field]'),e=>e.value)")
}
fn check_fields(s: &mut Session, wanted: &V) -> Result<()> {
    let actual = fields(s)?;
    require(actual == *wanted, "五個草稿欄位應逐一相符")
}
fn saved(s: &mut Session) -> Result<()> {
    s.wait_for("!document.querySelector('[data-save-draft]').disabled && document.querySelector('.nd-feedback').textContent.includes('已儲存')","伺服器完成存稿")?;
    s.settle(75)
}
fn no_versions(s: &mut Session) -> Result<()> {
    require(
        s.count(
            "[data-draft=undo]:enabled,[data-draft=redo]:enabled,[data-draft=versions]:enabled",
        )? == 0,
        "此床或新登入不應有可選的舊版本",
    )
}
fn leave(s: &mut Session) -> Result<()> {
    s.tap("#log-out")?;
    s.wait("body[data-access=login]")?;
    s.ready()
}
fn touch(s: &mut Session, sel: &str) -> Result<()> {
    s.center(sel)?;
    s.tap(sel)?;
    Ok(())
}
fn scenes(s: &mut Session) -> Result<V> {
    s.evaluate("Object.fromEntries(Array.from(document.querySelectorAll('[data-bed-phase]'),e=>[e.getAttribute('data-bed-phase'),e.innerText.trim()]))")
}
fn event_ids(s: &mut Session, sel: &str) -> Result<V> {
    s.evaluate(&format!(
        "Array.from(document.querySelectorAll({}),e=>e.dataset.record)",
        json!(sel)
    ))
}
fn check_modal(s: &mut Session, sel: &str) -> Result<()> {
    let v = locate(s, sel)?;
    require(v["fullyInside"] == true, "確認視窗越界")
}
fn mark(r: &mut Report, s: &Session, k: &Size, step: &str, details: V) -> Result<()> {
    r.progress_event(json!({"engine":s.engine,"profile":k.label,"step":step,"details":details}))
}
pub struct Scenario<'a> {
    pub s: &'a mut Session,
    pub r: &'a mut Report,
    pub k: &'a Size,
    pub station: &'a mut Station,
    pub stage: String,
    pub steps: Vec<V>,
    pub shots: Vec<V>,
}
impl Scenario<'_> {
    fn stage(&mut self, key: &str) {
        self.stage = key.to_string();
        println!("{} {} {key}", self.s.engine, self.k.label);
    }
    fn pass(&mut self, detail: V) -> Result<()> {
        mark(self.r, self.s, self.k, &self.stage, detail.clone())?;
        self.steps
            .push(json!({"step":self.stage,"observed":detail}));
        Ok(())
    }
    fn image(&mut self, key: &str) -> Result<()> {
        let img = self.r.shot(self.s, self.k, key, false, true)?;
        if !img.is_null() {
            self.shots.push(img)
        }
        Ok(())
    }
    fn init(&mut self) -> Result<()> {
        self.stage("test-instance");
        self.s
            .context(self.k.device(), self.k.dpr, self.k.width, self.k.height)?;
        let v = self.station.verify()?;
        self.s.login(false)?;
        self.s.go("/case/EVAL-02")?;
        require(
            self.s.count("[data-check=h1]")? == 1,
            "全新副本應處於核對階段",
        )?;
        open_editor(self.s)?;
        no_versions(self.s)?;
        self.pass(json!({"version":v,"case":"EVAL-02","isolated":true}))
    }
    fn draft(&mut self) -> Result<V> {
        let original = fields(self.s)?;
        let mut cursor = original.clone();
        let mut versions = vec![original];
        for (idx, id, additional) in [
            (0, "I", "已確認案例床位。"),
            (1, "S", "本班敘述已核對。"),
            (4, "R", "已核對本班交辦。"),
        ] {
            self.stage(&format!("edit-{id}"));
            let value = format!(
                "{}\n{additional}",
                cursor[idx].as_str().ok_or("缺少草稿文字")?
            );
            let field = format!("textarea[data-isbar-field={id}]");
            self.s.center(&field)?;
            self.s.fill(&field, &value)?;
            saved(self.s)?;
            cursor[idx] = json!(value);
            check_fields(self.s, &cursor)?;
            versions.push(cursor.clone());
            self.pass(json!({"edited":id,"matched":5}))?;
        }
        self.stage("undo");
        touch(self.s, "[data-draft=undo]")?;
        saved(self.s)?;
        check_fields(self.s, &versions[2])?;
        self.pass(json!({"matched":5}))?;
        self.stage("redo");
        touch(self.s, "[data-draft=redo]")?;
        saved(self.s)?;
        check_fields(self.s, &versions[3])?;
        self.pass(json!({"matched":5}))?;
        self.stage("clear-cancel");
        touch(self.s, "[data-draft=clear]")?;
        self.s.wait("dialog.draft-history-dialog[open]")?;
        self.s.settle(95)?;
        check_modal(self.s, ".draft-history-dialog[open]")?;
        require(
            self.s.evaluate(
                "document.activeElement===document.querySelector('[data-draft=cancel]')",
            )? == true,
            "取消應取得焦點",
        )?;
        self.image("draft-confirm")?;
        self.s.tap("[data-draft=cancel]")?;
        self.s
            .wait_for("!document.querySelector('dialog[open]')", "取消清空")?;
        check_fields(self.s, &versions[3])?;
        self.pass(json!({"matched":5,"initialFocus":"cancel"}))?;
        self.stage("clear-confirm");
        touch(self.s, "label:has([data-check=allergy])")?;
        self.s.wait_for("document.querySelector('[data-check=allergy]').checked&&!document.querySelector('[data-check=allergy]').disabled","覆核勾選已記錄")?;
        self.s.fill("[name=staffId]", "QA")?;
        touch(self.s, "[data-draft=clear]")?;
        self.s.wait("dialog.draft-history-dialog[open]")?;
        self.s.tap("[data-draft=confirm-clear]")?;
        saved(self.s)?;
        check_fields(self.s, &json!(["", "", "", "", ""]))?;
        let gates=self.s.evaluate("({reviews:document.querySelectorAll('.nd-stage-card input[data-check]').length,blocked:document.querySelectorAll('.nd-stage-card input[data-check]:disabled:not(:checked)').length,publishDisabled:document.querySelector('[data-act=approve]').disabled,signBlank:document.querySelector('[name=staffId]').value===''})")?;
        require(
            gates["reviews"] == 4
                && gates["blocked"] == 4
                && gates["publishDisabled"] == true
                && gates["signBlank"] == true,
            "空稿應清除勾選及簽名，並阻擋覆核、發布",
        )?;
        self.s.center("[data-act=approve]")?;
        self.image("draft-blank-blocked")?;
        self.pass(gates)?;
        self.stage("undo-clear");
        touch(self.s, "[data-draft=undo]")?;
        saved(self.s)?;
        check_fields(self.s, &versions[3])?;
        require(
            self.s.count("input[data-check]:checked")? == 0,
            "恢復文字後應重新覆核",
        )?;
        self.pass(json!({"matched":5,"reviewsKept":false}))?;
        self.stage("select-version");
        touch(self.s, "[data-draft=versions]")?;
        self.s.wait("dialog[open] #draft-version")?;
        self.s.settle(100)?;
        check_modal(self.s, ".draft-history-dialog[open]")?;
        let n = self.s.count("#draft-version option")?;
        require(n >= 4, "缺少三次編輯與初始稿")?;
        self.s.choose("#draft-version", "1")?;
        let preview=self.s.evaluate("Array.from(document.querySelectorAll('.draft-history-preview section p'),e=>e.textContent)")?;
        require(preview == versions[1], "回選前的預覽應逐欄吻合")?;
        self.image("draft-preview")?;
        self.s.tap("[data-draft=restore]")?;
        saved(self.s)?;
        check_fields(self.s, &versions[1])?;
        self.pass(json!({"versions":n,"previewFields":5,"restoredFields":5}))?;
        self.stage("manual-save");
        touch(self.s, "[data-save-draft]")?;
        self.s
            .wait("body[data-ui=ready] .nd-feedback:has-text('已儲存最新草稿')")?;
        self.s.ready()?;
        self.s.settle(220)?;
        self.s.wait_for("location.pathname==='/case/EVAL-02'&&new URL(location.href).searchParams.get('msg')?.includes('已儲存最新草稿')","手動儲存完成，已回到同一床")?;
        check_fields(self.s, &versions[1])?;
        require(
            self.s.count("[data-draft=versions]:enabled")? == 1,
            "手動儲存應保留歷程",
        )?;
        self.pass(json!({"matched":5}))?;
        self.stage("reload-history");
        self.s.reload()?;
        self.s.wait("textarea[data-isbar-field=R]")?;
        self.s.settle(100)?;
        check_fields(self.s, &versions[1])?;
        require(
            self.s.count("[data-draft=versions]:enabled")? == 1,
            "重載後應可選擇版本",
        )?;
        touch(self.s, "[data-draft=versions]")?;
        self.s.wait("dialog[open] #draft-version")?;
        let count = self.s.count("#draft-version option")?;
        require(count >= 4, "重載後應保留原有四筆草稿")?;
        self.s.tap("[data-draft=cancel]")?;
        self.pass(json!({"matched":5,"versions":count}))?;
        Ok(versions[1].clone())
    }
    fn switch(&mut self, last: &V) -> Result<V> {
        self.stage("different-bed");
        self.s.go("/case/EVAL-03")?;
        open_editor(self.s)?;
        let other = fields(self.s)?;
        require(other != *last, "兩床原稿不同")?;
        no_versions(self.s)?;
        self.s.go("/case/EVAL-02")?;
        check_fields(self.s, last)?;
        self.pass(json!({"other":"EVAL-03","otherHistoryEmpty":true,"originalMatched":5}))?;
        self.stage("different-role");
        leave(self.s)?;
        self.s.role("incoming")?;
        self.s.go("/case/EVAL-02")?;
        require(
            self.s
                .count("[data-draft=versions]:enabled, textarea[data-isbar-field]:enabled")?
                == 0,
            "接班者不應看到可編輯的舊稿歷程",
        )?;
        leave(self.s)?;
        self.s.login(false)?;
        self.s.go("/case/EVAL-02")?;
        check_fields(self.s, last)?;
        no_versions(self.s)?;
        self.pass(json!({"incomingEdit":false,"newLoginHistoryEmpty":true,"latestMatched":5}))?;
        Ok(other)
    }
    fn records(&mut self, admin: bool) -> Result<()> {
        let label = if admin { "admin" } else { "front" };
        let path = if admin { "/admin/history" } else { "/history" };
        self.stage(&format!("{label}-return"));
        self.s.go(path)?;
        self.s.wait("#history-bed")?;
        let all = event_ids(self.s, "#history-list li[data-record]:not([hidden])")?;
        let sources = event_ids(self.s, ".history-sources li[data-record]")?;
        require(
            sources.as_array().is_some_and(|v| v.len() == 13),
            "初始合成來源應有 13 床",
        )?;
        self.s.choose("#history-bed", "EVAL-02")?;
        let selected = event_ids(self.s, "#history-list li[data-record]:not([hidden])")?;
        let items = selected.as_array().ok_or("無床位紀錄")?;
        let n = items.len();
        require(
            n > 0 && n < all.as_array().ok_or("無操作紀錄")?.len(),
            "驗收需 EVAL-02 和其他床各有操作",
        )?;
        let key = items[n / 2].as_str().ok_or("無事件識別")?;
        require(
            key.len() == 32 && key.bytes().all(|c| c.is_ascii_hexdigit()),
            "紀錄識別碼格式",
        )?;
        let sel = format!("#event-{key} a[data-record-link]");
        self.s.center(&sel)?;
        let before = locate(self.s, &sel)?;
        self.image(&format!("{label}-filtered"))?;
        self.s.tap(&sel)?;
        self.s.wait("body[data-case=EVAL-02] .back-link")?;
        self.s.ready()?;
        require(
            self.s.evaluate(
                "document.querySelector('.back-link').textContent.includes('返回操作紀錄')",
            )? == true,
            "詳細頁須能回原紀錄",
        )?;
        touch(self.s, ".back-link")?;
        self.s.wait(&format!("#event-{key}[data-returned=true]"))?;
        self.s.ready()?;
        self.s.settle(105)?;
        let after = locate(self.s, &sel)?;
        let current = self
            .s
            .evaluate("document.querySelector('#history-bed').value")?;
        require(
            current == "EVAL-02" && after["hit"] == true && after["focused"] == true,
            "返回後原床、原事件均應正確，而且連結可觸及並取得焦點",
        )?;
        require(
            event_ids(self.s, "#history-list li[data-record]:not([hidden])")? == selected,
            "返回紀錄順序與篩選",
        )?;
        self.image(&format!("{label}-returned"))?;
        let spacing = history_focus(self.s)?;
        self.pass(
            json!({"filtered":n,"bed":current,"sameRecord":true,"before":before,"after":after,"focusSpacing":spacing}),
        )?;
        self.stage(&format!("{label}-cancel"));
        touch(self.s, "#history-clear")?;
        self.s.wait("#history-clear-dialog[open]")?;
        self.s.settle(100)?;
        check_modal(self.s, "#history-clear-dialog")?;
        require(
            self.s.evaluate("document.activeElement.id")? == "history-cancel",
            "紀錄確認視窗應預設聚焦取消",
        )?;
        self.image(&format!("{label}-clear"))?;
        self.s.tap("#history-cancel")?;
        self.s.settle(70)?;
        require(
            event_ids(self.s, "#history-list li[data-record]:not([hidden])")? == selected,
            "取消後紀錄不應改變",
        )?;
        self.pass(json!({"retained":n,"initialFocus":"cancel"}))?;
        self.stage(&format!("{label}-clear-visible"));
        touch(self.s, "#history-clear")?;
        self.s.wait("#history-clear-dialog[open]")?;
        self.s.tap("#history-confirm")?;
        self.s.settle(70)?;
        require(
            self.s
                .count("#history-list li[data-record]:not([hidden])")?
                == 0
                && self.s.count("#history-clear:disabled")? == 1,
            "清除後應顯示空狀態",
        )?;
        require(
            event_ids(self.s, ".history-sources li[data-record]")? == sources,
            "初始快照不得跟著清掉",
        )?;
        self.s.choose("#history-bed", "all")?;
        let others = event_ids(self.s, "#history-list li[data-record]:not([hidden])")?;
        let expected: Vec<V> = all
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| !items.contains(v))
            .cloned()
            .collect();
        require(others == json!(expected), "清除不得影響其他床")?;
        self.s.reload()?;
        self.s.wait("#history-bed")?;
        require(
            others == event_ids(self.s, "#history-list li[data-record]:not([hidden])")?,
            "同一分頁重載後應保留目前隱藏範圍",
        )?;
        self.pass(json!({"removedFromView":n,"othersKept":expected.len(),"sourcesKept":13}))?;
        self.stage(&format!("{label}-undo-batches"));
        touch(self.s, "#history-clear")?;
        self.s.wait("#history-clear-dialog[open]")?;
        self.s.tap("#history-confirm")?;
        require(
            self.s
                .count("#history-list li[data-record]:not([hidden])")?
                == 0,
            "第二次清除全部可見紀錄",
        )?;
        touch(self.s, "#history-undo")?;
        require(
            others == event_ids(self.s, "#history-list li[data-record]:not([hidden])")?,
            "先復原第二批",
        )?;
        touch(self.s, "#history-undo")?;
        require(
            all == event_ids(self.s, "#history-list li[data-record]:not([hidden])")?,
            "兩次復原後全部事件與順序一致",
        )?;
        require(
            self.s.count("#history-undo:disabled")? == 1,
            "全部復原後停用按鈕",
        )?;
        self.image(&format!("{label}-recovered"))?;
        self.pass(json!({"batches":2,"fullCount":all.as_array().unwrap().len(),"sameOrder":true}))
    }
    fn reset(&mut self, all: bool, last: &V, other: &V) -> Result<()> {
        let scope = if all { "all" } else { "EVAL-02" };
        let token = if all { "清除全部13床" } else { "EVAL-02" };
        let restore = if all { "還原全部13床" } else { "EVAL-02" };
        self.stage(&format!("reset-{scope}"));
        self.station.verify()?;
        self.s.go(&format!(
            "/admin/dashboard?previewScope={scope}&previewMode=handoff-and-timer"
        ))?;
        self.s
            .wait("form[action='/admin/reset'] [data-reset-token]")?;
        let before = scenes(self.s)?;
        require(
            before["EVAL-02"] == "草稿覆核" && before["EVAL-03"] == "草稿覆核",
            "兩床均有已存草稿再清除",
        )?;
        let observed = self.s.evaluate(
            "document.querySelector('[data-reset-token]').getAttribute('data-reset-expected')",
        )?;
        require(observed == token, "確認詞須與本次預設範圍一致")?;
        self.s
            .fill("form[action='/admin/reset'] [data-reset-token]", "測試")?;
        require(
            self.s.count("[data-reset-submit]:disabled")? == 1,
            "清除確認詞輸入不符時不可提交",
        )?;
        self.s
            .fill("form[action='/admin/reset'] [data-reset-token]", token)?;
        self.s.wait("[data-reset-submit]:enabled")?;
        self.s.center("[data-reset-submit]")?;
        self.image(&format!("reset-{scope}"))?;
        self.station.verify()?;
        self.s
            .tap("form[action='/admin/reset'] [data-reset-submit]")?;
        self.s.wait("#reset-recovery [data-restore-preview]")?;
        self.s.ready()?;
        self.s.wait_for("location.pathname==='/admin/dashboard'&&new URL(location.href).searchParams.get('msg')?.includes('已完成清除')&&document.body.innerText.includes('已完成清除')","清除後回到管理頁並出現成功訊息")?;
        let changed = scenes(self.s)?;
        let mut expected = before.clone();
        for (id, v) in expected.as_object_mut().ok_or("床位進度不存在")? {
            if all || id == scope {
                *v = json!("核對來源")
            }
        }
        require(
            expected.as_object().unwrap().len() == 13 && changed == expected,
            "僅指定床位回到初始進度",
        )?;
        self.pass(json!({"scope":scope,"otherBedPhase":changed["EVAL-03"],"phasesChecked":13,"wrongTokenBlocked":true}))?;
        self.stage(&format!("restore-{scope}"));
        require(
            self.s.count("#reset-recovery [data-restore-preview]")? == 1,
            "應有且僅有一筆新的還原點",
        )?;
        touch(self.s, "#reset-recovery [data-restore-preview]")?;
        self.s.wait("#reset-recovery [data-restore-token]")?;
        self.s.ready()?;
        let observed = self.s.evaluate(
            "document.querySelector('[data-restore-token]').getAttribute('data-restore-expected')",
        )?;
        require(observed == restore, "還原確認詞應與指定範圍相符")?;
        self.s.fill("[data-restore-token]", "測試")?;
        let blocked=self.s.evaluate("document.querySelector('[data-restore-submit]').disabled||!document.querySelector('[data-restore-token]').validity.valid")?;
        require(blocked == true, "還原確認詞錯誤應被阻擋")?;
        self.s.fill(
            "form[action='/admin/restore-reset'] [data-restore-token]",
            restore,
        )?;
        self.s.wait("[data-restore-submit]:enabled")?;
        self.s.center("[data-restore-submit]")?;
        self.image(&format!("restore-{scope}"))?;
        self.station.verify()?;
        self.s
            .tap("form[action='/admin/restore-reset'] [data-restore-submit]")?;
        // Form POST replaces the document. Wait in the frame instead of
        // evaluating an expression in the old execution context.
        self.s
            .wait("body[data-ui=ready]:has([data-bed-phase]):not(:has([data-restore-token]))")?;
        self.s.ready()?;
        self.s.wait_for("location.pathname==='/admin/dashboard'&&new URL(location.href).searchParams.get('msg')?.includes('已還原清除前進度')&&document.body.innerText.includes('已還原清除前進度')","還原後回到管理頁並出現成功訊息")?;
        self.s.center("#reset-recovery")?;
        self.image(&format!("restored-{scope}"))?;
        require(
            scenes(self.s)? == before && self.s.count("[data-restore-preview]")? == 0,
            "全床狀態恢復且還原點已用完",
        )?;
        self.s.go("/case/EVAL-02")?;
        check_fields(self.s, last)?;
        self.s.go("/case/EVAL-03")?;
        check_fields(self.s, other)?;
        self.pass(json!({"scope":scope,"phasesRestored":13,"draftFieldsMatched":10,"usedOnce":true,"wrongTokenBlocked":true}))
    }
    fn test(&mut self, part: &str) -> Result<()> {
        self.init()?;
        let last = if matches!(part, "all" | "draft") {
            self.draft()?
        } else {
            fields(self.s)?
        };
        let other = self.switch(&last)?;
        if part == "draft" {
            return Ok(());
        }
        if matches!(part, "history" | "all") {
            self.records(false)?;
        }
        self.s.login(true)?;
        if matches!(part, "history" | "all") {
            self.records(true)?;
        }
        if matches!(part, "admin" | "all") {
            self.reset(false, &last, &other)?;
            self.reset(true, &last, &other)?;
        }
        Ok(())
    }
    pub fn run(&mut self, part: &str) -> Result<()> {
        let result = self.test(part);
        let mut issues = vec![];
        if let Err(e) = result {
            let error = format!("{}: {e}", self.stage);
            issues.push(error.clone());
            eprintln!("{error}");
            if let Ok(pic) = self.r.shot(self.s, self.k, "failed", true, false) {
                if !pic.is_null() {
                    self.shots.push(pic)
                }
            }
        }
        self.r.push(json!({"kind":"workflow","engine":self.s.engine,"profile":self.k.label,"part":part,"width":self.k.width,"height":self.k.height,"steps":self.steps,"captures":self.shots,"problems":issues}))?;
        self.r.progress()
    }
}

#[cfg(test)]
mod spacing_tests {
    use super::*;
    #[test]
    fn history_gap_is_outside_focus() {
        let mut geometry = json!({"anchor":[100,110,220,154],"width":3.0,"offset":3.0,"text":[[100,88,220,102],[100,162,238,180],[228,122,360,139]]});
        assert_eq!(
            focus_distances(&geometry).unwrap()["minimumSeparationPx"],
            2.
        );
        geometry["text"][1][1] = json!(155);
        assert!(focus_distances(&geometry).is_err());
        geometry["text"] = json!([]);
        assert!(focus_distances(&geometry).is_err());
    }
}
