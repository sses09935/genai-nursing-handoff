//! 第四輪獨立重現。每例用 target 下的獨立資料庫，不啟動服務。
mod common;
use common::{case_snapshot,drive_to_phase,login_cookie,mk_form,mk_get,post_action,workspace_dir,TempDir};
use handoff_core::{backup,database,engine::{url_encode,HttpResponse,ServerEngine},office::{backups,config::Config,reviews},generation,CaseId,Phase,ReviewKey,Role::{self,*},TimerLogic,ISO8601};
use rusqlite::Connection;
use serde_json::{json,Value};
use std::{fs,path::Path,time::Duration};

const ID: CaseId = CaseId::Eval01;
const DEMO: CaseId = CaseId::Demo01;
const VALUE: &str = "/admin/safety/value";
const PAUSE: &str = "engine=template&case=EVAL-01&seq=0&action=pause&reason=合成停用查核";

struct Site {
    e: Box<ServerEngine>,
    db: Connection,
    admin: String,
    out: String,
    _tmp: TempDir,
}

fn field<'a>(html: &'a str, key: &str) -> &'a str {
    html.split_once(key)
        .unwrap_or_else(|| panic!("缺少 {key}"))
        .1
        .split('"')
        .next()
        .unwrap()
}

impl Site {
    fn new() -> Self {
        Self::prepare(|_| {})
    }
    fn prepare(setup: impl FnOnce(&Path)) -> Self {
        let tmp = TempDir::new(Path::new(env!("CARGO_TARGET_TMPDIR")).join("round4").to_str().unwrap());
        let dir = tmp.path().join("station");
        setup(&dir);
        let e = Box::new(ServerEngine::new(workspace_dir(), &dir, 18764, None, None, None));
        e.init_store().unwrap();
        let db = database::open(&dir).unwrap();
        let admin = login_cookie(&e, Admin, Admin.portal());
        let out = login_cookie(&e, Outgoing, Outgoing.portal());
        Self {
            e,
            db,
            admin,
            out,
            _tmp: tmp,
        }
    }
    fn path(&self) -> &Path {
        &self.e.data_dir
    }
    fn login(&self, role: Role) -> String {
        login_cookie(&self.e, role, role.portal())
    }
    fn page(&self, who: &str, path: &str) -> String {
        let r = self.e.handle(&mk_get(path, who, ""));
        assert_eq!(r.status(), 200, "{path}");
        String::from_utf8(r.body().to_vec()).unwrap()
    }
    fn post(&self, who: &str, path: &str, body: &str) -> HttpResponse {
        self.e.handle(&mk_form(path, who, body.as_bytes()))
    }
    #[track_caller]
    fn save(&self, path: &str, body: &str) {
        let r = self.post(&self.admin, path, body);
        assert_eq!(r.status(), 303, "{path}");
        assert!(
            !r.header("Location").unwrap().contains("err="),
            "{:?}",
            r.header("Location")
        );
    }
    #[track_caller]
    fn act(&self, who: &str, id: CaseId, op: &str, payload: Value) {
        let r = post_action(&self.e, who, id, op, &payload.to_string());
        assert_eq!(r.status(), 200, "{op} {}", String::from_utf8_lossy(r.body()));
    }
    fn export(&self) -> Value {
        serde_json::from_slice(&backup::export(self.path()).unwrap()).unwrap()
    }
    fn restore(&self, doc: &Value) -> Self {
        let file = self.path().join("上一版.json");
        fs::write(&file, doc.to_string()).unwrap();
        Self::prepare(|dir| backup::restore(&file, dir).unwrap())
    }
}

fn nested(cell: &mut Value, change: impl FnOnce(&mut Value)) {
    let mut v: Value = serde_json::from_str(cell.as_str().unwrap()).unwrap();
    change(&mut v);
    *cell = Value::String(v.to_string());
}

const Q: &str = "影像報告是誰負責追蹤？";
const A: &str = "已再次核對，改由小夜班查詢並記錄。";
const QID: &str = "DEMO-01-Q1";
const TASKS: &str = "/tasks";

fn fill(s: &mut Site) {
    // 無模型的目錄，從轉人工畫面的實際表單取回五欄。
    s.e.site_dir = s.e.data_dir.clone();
    s.act(&s.out, ID, "model", json!({"confirmed":true}));
    let h = s.page(&s.out, "/case/EVAL-01");
    let f = h
        .split_once("帶入本床原文到五欄")
        .unwrap()
        .0
        .rsplit("<form")
        .next()
        .unwrap();
    let text = field(f, "name=\"draft\" value=\"")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    let body = format!(
        "revision={}&action=edit&onlyEmpty=yes&draft={}",
        s.e.get_cases_snapshot().2[ID.idx()],
        url_encode(&text)
    );
    let r = s.post(&s.out, "/case/EVAL-01/action", &body);
    assert_eq!(r.status(), 303);
    assert_eq!(case_snapshot(&s.e, ID).draft, text);
}

fn failed_pause(s: &Site) -> i64 {
    s.act(&s.out, ID, "timer:start", json!({}));
    s.db.execute_batch(
        "CREATE TRIGGER pause_fail BEFORE UPDATE ON state WHEN NEW.name='station'
        BEGIN SELECT RAISE(ABORT, 'pause not saved'); END;",
    )
    .unwrap();
    let r = s.post(&s.admin, "/admin/accounts", "op=sign-out&role=outgoing");
    let upper = ISO8601::now_ms();
    assert_eq!(r.status(), 303);
    assert!(r.header("Location").unwrap().contains("err="));
    s.db.execute_batch("DROP TRIGGER pause_fail").unwrap();
    assert_eq!(s.e.handle(&mk_get("/api/state", &s.out, "")).status(), 401);
    assert!(TimerLogic::running(&case_snapshot(&s.e, ID)));
    upper
}
fn verify(s: &Site, name: &str) -> HttpResponse {
    s.post(&s.admin, "/admin/data", &format!("op=verify&name={}", url_encode(name)))
}
fn retention_limit(s: &Site) -> String {
    let dir = backups::folder(s.path());
    let first = backups::list(s.path()).unwrap().remove(0);
    let name = |i| format!("交班備份_200101{i:02}_000000_自動.json");
    for i in 1..=14 {
        fs::copy(dir.join(&first.name), dir.join(name(i))).unwrap();
        let note = backups::Note {
            seq: 0,
            at: format!("2001-01-{i:02}T00:00:00.000Z"),
            ..first.note.clone()
        };
        database::save_setting(
            &s.db,
            &format!("office/backup/{}", name(i)),
            &serde_json::to_string(&note).unwrap(),
        )
        .unwrap();
    }
    assert_eq!(backups::list(s.path()).unwrap().len(), 15);
    name(1)
}


fn prep(s: &Site) {
    for k in ReviewKey::ALL {
        s.act(&s.out, ID, "check", json!({"key":k.as_str(),"checked":true}));
    }
}
fn publish(s: &Site, who: &str) -> HttpResponse {
    post_action(&s.e, who, ID, "approve", r#"{"staffId":"RN-D01"}"#)
}

#[test]
fn publish_after_failed_pause_preserves_cutoff() {
    let s = Site::new();
    s.act(&s.out,ID,"generate",json!({"confirmed":true}));
    prep(&s);
    let upper=failed_pause(&s);
    let start=case_snapshot(&s.e,ID).handoff_timer.unwrap().started_at;
    std::thread::sleep(Duration::from_millis(80));
    let who=s.login(Outgoing);
    let r=publish(&s,&who);
    if r.status()==409 {
        assert!(!TimerLogic::running(&case_snapshot(&s.e,ID)));
        assert_eq!(publish(&s,&who).status(),200);
    } else {assert_eq!(r.status(),200);}
    let c=case_snapshot(&s.e,ID);
    let t=c.versions[0].timing.unwrap();
    let p=database::publications(s.path(),None).unwrap().remove(0);
    assert!(p.gap && t.active_ms<=upper-start,"上限 {} ms，封存 {} ms，gap={}",upper-start,t.active_ms,p.gap);
}

#[test]
fn undo_clear_after_failed_pause_preserves_cutoff() {
    let s=Site::new();
    let upper=failed_pause(&s);
    let start=case_snapshot(&s.e,ID).handoff_timer.unwrap().started_at;
    std::thread::sleep(Duration::from_millis(80));
    let reset=|| format!("scope=EVAL-01&mode=handoff-and-timer&boot={}&confirm=EVAL-01&rev.EVAL-01={}",s.e.boot_id,s.e.get_cases_snapshot().2[ID.idx()]);
    let r=s.post(&s.admin,"/admin/reset",&reset());
    if r.header("Location").unwrap().contains("err=") {s.save("/admin/reset",&reset());}
    assert!(case_snapshot(&s.e,ID).handoff_timer.is_none());
    let list=s.page(&s.admin,"/admin/data");
    let token=list.split_once("restorePreview=").unwrap().1.split('#').next().unwrap();
    let page=s.page(&s.admin,&format!("/admin/data?restorePreview={token}"));
    let form=page.split_once("action=\"/admin/restore-reset\"").unwrap().1.split("</form>").next().unwrap();
    let mut body=String::new();
    for v in form.split("<input type=\"hidden\" name=\"").skip(1) {
        let (key,rest)=v.split_once("\" value=\"").unwrap();
        body.push_str(&format!("{key}={}&",url_encode(rest.split('"').next().unwrap())));
    }
    body.push_str(&format!("confirm={}",url_encode(field(form,"data-restore-expected=\""))));
    s.save("/admin/restore-reset",&body);
    let c=case_snapshot(&s.e,ID);
    let t=c.handoff_timer.unwrap();
    assert!(c.details.timer_gap && t.active_ms<=upper-start,"上限 {} ms，復原 {} ms，gap={}",upper-start,t.active_ms,c.details.timer_gap);
}

#[test]
fn concurrent_pause_precedes_fill_publication() {
    let s=&mut Site::new();
    fill(s);
    prep(s);
    assert_eq!(case_snapshot(&s.e,ID).details.round.filled,generation::RULES);
    // 另一連線已寫下停版，尚未提交。先讓簽認讀到舊值，等它要寫入時才放鎖。
    s.db.execute_batch("BEGIN IMMEDIATE").unwrap();
    database::governance_event(&s.db,"template",generation::TEMPLATE,generation::RULES,"paused","合成測試","admin").unwrap();
    let (eng,who)=(&s.e,&s.out);
    let code=std::thread::scope(|scope|{
        let (tx,rx)=std::sync::mpsc::channel();
        let job=scope.spawn(move || {
            tx.send(()).unwrap();
            post_action(eng,who,ID,"approve",r#"{"staffId":"RN-D01"}"#).status()
        });
        rx.recv().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        assert!(!job.is_finished());
        s.db.execute_batch("COMMIT").unwrap();
        job.join().unwrap()
    });
    assert!(reviews::incident(&s.db,"template").unwrap().is_some());
    let n=database::publications(s.path(),None).unwrap().len();
    assert!(code>=400 && n==0,"停版先提交，發布 HTTP {code}，封存 {n} 份");
}

#[test]
fn governance_identifies_rules_used_after_model_failure() {
    let mut s=Site::new();
    fill(&mut s);
    drive_to_phase(&s.e,ID,Phase::Receive,&s.out,"","");
    let pubs=database::publications(s.path(),None).unwrap();
    assert_eq!(pubs[0].run.filled,generation::RULES);
    let h=s.page(&s.admin,"/admin/governance");
    let opt=h.split_once("<option value=\"EVAL-01\">").unwrap().1.split("</option>").next().unwrap();
    assert!(opt.contains('C') || opt.contains("帶入本床原文"),"治理選單只標 {opt}");
}

fn old_fill(published: bool) -> Site {
    let mut s=Site::new();
    fill(&mut s);
    if published {drive_to_phase(&s.e,ID,Phase::Receive,&s.out,"","");}
    let mut doc=s.export();
    nested(&mut doc["tables"]["state"][0][1],|v|{v["cases"]["EVAL-01"]["details"]["round"].as_object_mut().unwrap().remove("filled").unwrap();});
    if published {nested(&mut doc["tables"]["publications"][0][4],|p|{p["run"].as_object_mut().unwrap().remove("filled").unwrap();});}
    let old=s.restore(&doc);
    old.save("/admin/governance",PAUSE);
    old
}

#[test]
fn legacy_fill_warns_same_receiver_as_review_queue() {
    let s=old_fill(true);
    let all=database::publications(s.path(),None).unwrap();
    assert_eq!(reviews::waiting(&s.db,&all,"template").unwrap(),1);
    let h=s.page(&s.login(Incoming),"/case/EVAL-01");
    assert!(h.contains("承接前請逐項對照來源") || h.contains("可能帶入"),"後台列 1 份待查，接班者無停版提示");
}

#[test]
fn legacy_unchanged_fill_cannot_be_signed_after_pause() {
    let s=old_fill(false);
    prep(&s);
    let code=publish(&s,&s.out).status();
    let all=database::publications(s.path(),None).unwrap();
    assert!(code>=400 && all.is_empty(),"舊稿停版後發布 HTTP {code}，待查 {} 份",reviews::waiting(&s.db,&all,"template").unwrap());
}

fn question(s:&Site, answer:&str)->String{
    let inc=s.login(Incoming);
    s.act(&s.out,DEMO,"generate",json!({"confirmed":true}));
    drive_to_phase(&s.e,DEMO,Phase::Receive,&s.out,&inc,"");
    s.act(&inc,DEMO,"read",json!({}));
    s.act(&inc,DEMO,"ask",json!({"key":"R","text":Q}));
    if !answer.is_empty(){s.act(&s.out,DEMO,"answer",json!({"id":QID,"text":answer}));}
    inc
}
fn decision(s:&Site,who:&str,key:&str)->String {
    let ver=s.e.get_cases_snapshot().2[DEMO.idx()];
    let r=s.post(who,"/case/DEMO-01/action",&format!("revision={ver}&action=questionDecision&qid={QID}&key={key}&text=請核對追蹤時間與責任&shift=小夜班&backupShift=值班護理主管&due=23:45&dueDate=2099-03-01"));
    assert_eq!(r.status(),303);
    let loc=r.header("Location").unwrap();
    assert!(loc.contains("msg="),"{loc}");
    s.page(who,loc)
}
fn release(s:&Site) {
    s.save("/admin/case/DEMO-01/action",&format!("revision={}&action=questionRelease&qid={QID}&text=已核對完整病程紀錄",s.e.get_cases_snapshot().2[DEMO.idx()]));
}
#[test]
fn escalation_without_reply_routes_to_giver_first() {
    let s=Site::new();
    let inc=question(&s,"");
    let bed=decision(&s,&inc,"escalate");
    let queue=s.page(&inc,"/overview");
    let admin=s.page(&s.admin,"/admin/case/DEMO-01");
    let home=s.page(&s.admin,"/admin/dashboard");
    assert!(bed.contains("1 題等交班者回覆"));
    assert!(!admin.contains("完成覆核，請接班者再確認"));
    assert!(s.page(&s.out,"/case/DEMO-01").contains("儲存回覆"));
    assert!(!queue.contains("暫停承接，等主管查核") && !home.contains("重大疑點等你查核"),
        "未答就升級，清單等主管={}，總覽等主管={}，主管無查核表單",queue.contains("暫停承接，等主管查核"),home.contains("重大疑點等你查核"));
}

#[test]
fn bare_ack_requires_incoming_return() {
    let s=Site::new();
    let inc=question(&s,"收到");
    let h=s.page(&inc,"/case/DEMO-01");
    let giver=s.page(&s.out,"/case/DEMO-01");
    assert!(h.contains("要求補充回覆") && !giver.contains("儲存回覆"));
    let queue=s.page(&inc,"/overview");
    decision(&s,&inc,"return");
    assert!(s.page(&s.out,"/case/DEMO-01").contains("儲存回覆"));
    assert!(!queue.contains("等交班者回覆疑點"),"只答收到後，只有接班者可要求補充，清單卻等交班者");
}

#[test]
fn released_question_does_not_send_triage_back_to_giver() {
    let s=Site::new();
    let inc=question(&s,A);
    decision(&s,&inc,"escalate");
    release(&s);
    let h=s.page(&inc,"/overview");
    assert!(h.contains("等接班者確認疑點"));
    assert!(!s.page(&s.out,"/case/DEMO-01").contains("儲存回覆"));
    let admin=s.page(&s.admin,"/admin/triage?filter=questions");
    assert!(!admin.contains("請交班者回覆疑問，再由接班者確認"),"主管已查核，後台清單仍要求交班者回覆");
}

#[test]
fn unresolved_second_question_does_not_prompt_signing() {
    let s=Site::new();
    let inc=question(&s,A);
    s.act(&inc,DEMO,"ask",json!({"text":"請釐清過敏紀錄"}));
    s.act(&inc,DEMO,"questionDecision",json!({"id":"DEMO-01-Q2","key":"escalate","text":"請查證過敏記錄"}));
    s.act(&inc,DEMO,"read",json!({}));
    let h=decision(&s,&inc,"confirm");
    assert_eq!(post_action(&s.e,&inc,DEMO,"accept",r#"{"staffId":"RN-E01"}"#).status(),422);
    assert!(!h.contains("請往下輸入工作識別碼簽認"),"第二題仍升級暫停，第一題的成功訊息卻催簽");
}

#[test]
fn followup_keeps_agreement_until_reacceptance() {
    let s=Site::new();
    let inc=question(&s,A);
    let ex=s.login(Executor);
    s.act(&inc,DEMO,"read",json!({}));
    decision(&s,&inc,"followup");
    s.act(&inc,DEMO,"accept",json!({"staffId":"RN-E01"}));
    assert!(s.page(&ex,TASKS).contains(A));
    s.act(&s.out,DEMO,"recall",json!({"text":"再次核對時間"}));
    assert!(s.page(&ex,TASKS).contains(A));
    for k in ReviewKey::ALL {
        s.act(&s.out,DEMO,"check",json!({"key":k.as_str(),"checked":true}));
    }
    s.act(&s.out,DEMO,"approve",json!({"staffId":"RN-D01","reviewNote":"保留 已重新核對來源及報告進度"}));
    decision(&s,&inc,"return");
    let returned=s.page(&ex,TASKS);
    let other="改由白班查詢並記錄。";
    s.act(&s.out,DEMO,"answer",json!({"id":QID,"text":other}));
    let h=s.page(&ex,TASKS);
    assert!(h.contains("DEMO-01-T2"));
    assert_eq!(case_snapshot(&s.e,DEMO).details.question_decisions[QID].agreed.as_ref().unwrap().1,A);
    assert!(returned.contains(A) && h.contains(A),"尚未承接新版，補問時仍見舊答={}，補答後仍見舊答={}，出現相反的新答={}",returned.contains(A),h.contains(A),h.contains(other));
}

#[test]
fn first_failed_verify_cannot_download_broken_copy() {
    let s=Site::new();
    let name="交班備份_外來.json";
    fs::write(backups::folder(s.path()).join(name),b"broken").unwrap();
    assert_eq!(verify(&s,name).status(),422);
    let item=backups::list(s.path()).unwrap().into_iter().find(|i|i.name==name).unwrap();
    assert_eq!(item.note.result,"failed");
    let r=s.e.handle(&mk_get(&format!("/admin/data/backup.json?name={}",url_encode(name)),&s.admin,""));
    assert!(r.status()>=400,"首次試還原已失敗，下載仍回 {} {:?}",r.status(),String::from_utf8_lossy(r.body()));
}

#[test]
fn verified_copy_must_match_at_commit() {
    let s=Site::new();
    let name="交班備份_等候提交.json";
    let path=backups::folder(s.path()).join(name);
    fs::write(&path,backup::export(s.path()).unwrap()).unwrap();
    s.db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let dir=s.path().to_path_buf();
    let h=std::thread::spawn(move ||backups::verify(&dir,name,Admin,""));
    std::thread::sleep(Duration::from_millis(600));
    assert!(!h.is_finished());
    fs::write(&path,b"broken").unwrap();
    s.db.execute_batch("COMMIT").unwrap();
    let ok=h.join().unwrap().is_ok();
    let item=backups::list(s.path()).unwrap().into_iter().find(|i|i.name==name).unwrap();
    assert!(!ok && item.note.result!="ok","等寫入權時檔案已替換，驗證成功={ok}，登錄={}，可讀={}",item.note.result,backups::read(s.path(),name).is_ok());
}

#[test]
fn prune_does_not_replace_an_existing_staged_copy() {
    let s=Site::new();
    let name=retention_limit(&s);
    let aside=backups::folder(s.path()).join(format!(".刪除中-{name}"));
    let another=backup::export(s.path()).unwrap();
    assert_ne!(another,backups::read(s.path(),&name).unwrap());
    fs::write(&aside,&another).unwrap();
    let _=backups::daily(s.path(),&Config::default());
    assert!(fs::read(&aside).is_ok_and(|b|b==another),"清理覆蓋並刪除先前移開的另一份完整備份");
}

#[test]
fn prune_requires_current_registration_under_lock() {
    let s=Site::new();
    let name=retention_limit(&s);
    let path=backups::folder(s.path()).join(&name);
    s.db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let key=format!("office/backup/{name}");
    assert_eq!(s.db.execute("DELETE FROM settings WHERE name=?",[&key]).unwrap(),1);
    let dir=s.path().to_path_buf();
    let h=std::thread::spawn(move ||backups::daily(&dir,&Config::default()));
    std::thread::sleep(Duration::from_millis(600));
    assert!(!h.is_finished());
    s.db.execute_batch("COMMIT").unwrap();
    h.join().unwrap().unwrap();
    assert!(path.exists(),"取得寫入權時已沒有這份檔案的自動備份登錄，仍刪檔");
}

#[test]
fn negative_revision_cannot_pass_restore_trial() {
    let s=Site::new();
    database::save_setting(&s.db,"workshop.v1/safety/value",r#"{"revision":-1,"data":null}"#).unwrap();
    let name=backups::create(s.path(),false,Some(Admin),"").unwrap();
    let trial=verify(&s,&name).status();
    let dest=s.path().join("restore");
    let ok=backup::restore(&backups::folder(s.path()).join(name),&dest).is_ok();
    if ok {
        let e=ServerEngine::new(workspace_dir(),&dest,18764,None,None,None);
        e.init_store().unwrap();
        let who=login_cookie(&e,Admin,Admin.portal());
        assert_eq!(e.handle(&mk_get(VALUE,&who,"")).status(),422);
    }
    assert!(trial==422 && !ok,"試還原 HTTP {trial}，正式還原成功={ok}，還原後試行頁 422");
}

#[test]
fn startup_h1_is_as_private_as_form_import() {
    let s=Site::new();
    drive_to_phase(&s.e,DEMO,Phase::Review,&s.out,"","");
    let mut state:Value=serde_json::from_slice(&database::snapshot(s.path(),"station").unwrap().unwrap()).unwrap();
    let c=&mut state["cases"]["DEMO-01"];
    let mark="合成未發布文字甲";
    c["draft"]=json!(mark);
    c["events"].as_array_mut().unwrap().iter_mut().find(|ev|ev["label"]=="H1 核對來源").unwrap()["detail"]=json!(mark);
    let old=Site::prepare(|dir|{
        fs::create_dir(dir).unwrap();
        fs::write(dir.join("交班進度.json"),state.to_string()).unwrap();
    });
    assert_eq!(case_snapshot(&old.e,DEMO).draft,mark);
    let inc=old.login(Incoming);
    assert!(!old.page(&inc,"/history").contains(mark),"首次讀取舊進度，接班歷程仍有 H1 說明內的未發布文字");
}

#[test]
fn overdue_blocked_bed_should_not_call_for_signature() {
    let s=Site::new();
    let inc=question(&s,A);
    decision(&s,&inc,"escalate");
    // 把測試床的發布時間調到一小時前，超過預設的 30 分鐘提醒門檻。
    let mut doc=s.export();
    let time=ISO8601::format_ms(ISO8601::now_ms()-3600000);
    nested(&mut doc["tables"]["state"][0][1],|v|{v["cases"]["DEMO-01"]["versions"][0]["at"]=json!(time);});
    nested(&mut doc["tables"]["publications"][0][4],|p|p["at"]=json!(time));
    doc["tables"]["publications"][0][3]=json!(time);
    let old=s.restore(&doc);
    assert!(old.page(&old.login(Incoming),"/overview").contains("暫停承接，等主管查核"));
    let home=old.page(&old.admin,"/admin/dashboard");
    assert!(home.contains("重大疑點等你查核"));
    assert!(!home.contains("請聯絡接班護理師閱讀並簽認"),"同一床同時叫主管查核與通知接班者簽認");
}

#[test]
fn wrong_publication_must_match_record_after_restore() {
    let s=Site::new();
    drive_to_phase(&s.e,ID,Phase::Receive,&s.out,"","");
    let run=case_snapshot(&s.e,ID).details.round.id;
    s.save("/admin/drafts",&format!("id={run}&v=1&result=wrong&note=核對來源發現有誤"));
    let standing=|dir:&Path|reviews::standing(&database::publications(dir,None).unwrap(),&reviews::findings(&database::open(dir).unwrap()).unwrap(),&s.e.get_cases_snapshot().1).len();
    assert_eq!(standing(s.path()),1);
    let mut doc=s.export();
    // 外層 id 和版次仍在，實際讀取與顯示用的內層起草編號遺失。
    nested(&mut doc["tables"]["publications"][0][4],|p|{p["run"].as_object_mut().unwrap().remove("id").unwrap();});
    let file=s.path().join("複查.json");
    let dir=s.path().join("restored");
    fs::write(&file,doc.to_string()).unwrap();
    let result=backup::restore(&file,&dir);
    let count=result.as_ref().ok().map(|_|standing(&dir));
    assert!(result.is_err() || count==Some(1),"還原成功，使用中錯稿由 1 變 {count:?}");
}

#[test]
fn malformed_trial_book_does_not_pass_verify() {
    let s=Site::new();
    database::save_setting(&s.db,"workshop.v1/safety/value",r#"{"revision":1,"data":{"selected":"A","trials":[]}}"#).unwrap();
    let name=backups::create(s.path(),false,Some(Admin),"").unwrap();
    let trial=verify(&s,&name).status();
    let dest=s.path().join("restore");
    let ok=backup::restore(&backups::folder(s.path()).join(name),&dest).is_ok();
    if ok {
        let e=ServerEngine::new(workspace_dir(),&dest,18764,None,None,None);
        e.init_store().unwrap();
        let who=login_cookie(&e,Admin,Admin.portal());
        let r=e.handle(&mk_get(VALUE,&who,""));
        assert!(String::from_utf8_lossy(r.body()).contains("試行紀錄格式不符"));
    }
    assert!(trial==422 && !ok,"試還原 HTTP {trial}，正式還原成功={ok}，開啟試行頁才報格式不符");
}

/// 帶入後有修改的稿、範本停用時的人工稿、舊備份和補停計時，都要照常可用。
#[test]
fn stricter_checks_do_not_block_ordinary_work(){
    let mut s=Site::new();
    fill(&mut s);
    let draft=case_snapshot(&s.e,ID).draft;
    s.save("/admin/governance",PAUSE);
    let new=format!("{draft}\n待確認　請由小夜班核對影像報告。");
    s.act(&s.out,ID,"edit",json!({"text":new}));
    prep(&s);
    let r=post_action(&s.e,&s.out,ID,"approve",r#"{"staffId":"RN-D01","reviewNote":"Q01 請小夜班於 20:00 前核對影像報告"}"#);
    assert_eq!(r.status(),200,"{}",String::from_utf8_lossy(r.body()));
    assert_eq!(case_snapshot(&s.restore(&s.export()).e,ID).phase,Phase::Receive);
    let s=Site::new();
    s.save("/admin/governance",PAUSE);
    drive_to_phase(&s.e,ID,Phase::Receive,&s.out,"","");
    let docs=s.export();
    let restored=s.restore(&docs);
    assert_eq!(case_snapshot(&restored.e,ID).phase,Phase::Receive);
    let mut old=docs.clone();
    for k in ["audit","accounts","notices","tickets","reviews","incidents"]{old["tables"].as_object_mut().unwrap().remove(k);}
    old["tables"]["settings"].as_array_mut().unwrap().retain(|r|!r[0].as_str().unwrap().starts_with("office/"));
    assert_eq!(case_snapshot(&s.restore(&old).e,ID).phase,Phase::Receive);
    let s=Site::new();
    failed_pause(&s);
    let who=s.login(Outgoing);
    s.act(&who,DEMO,"timer:start",json!({}));
    assert!(case_snapshot(&s.e,ID).details.timer_gap);
    assert!(TimerLogic::running(&case_snapshot(&s.e,DEMO)));
}

/// 兩則疑點的一百種組合，前台清單、床位頁、後台床位頁、後台清單和總覽都要說同一件事。
#[test]
fn every_mix_of_two_questions_says_the_same_everywhere() {
    // 每一種第一題開一條執行緒，一百種組合才不會拖太久。
    let counts:Vec<std::sync::atomic::AtomicU32>=(0..4).map(|_|Default::default()).collect();
    std::thread::scope(|scope|for a in 0..10 {let counts=&counts; scope.spawn(move || for b in 0..10 {
        let s=Site::new();
        let inc=s.login(Incoming);
        drive_to_phase(&s.e,DEMO,Phase::Receive,&s.out,&inc,"");
        drive_to_phase(&s.e,ID,Phase::Receive,&s.out,&inc,"");
        for (idx,state) in [a,b].into_iter().enumerate() {
            let q=format!("DEMO-01-Q{}",idx+1);
            s.act(&inc,DEMO,"ask",json!({"text":Q}));
            if !matches!(state,0|3) {s.act(&s.out,DEMO,"answer",json!({"id":q,"text":if matches!(state,1|4){"收到"}else{A}}));}
            if matches!(state,3..=6|9){
                s.act(&inc,DEMO,"questionDecision",json!({"id":q,"key":"escalate","text":"請求主管查核"}));
                if matches!(state,6|9){
                    s.save("/admin/case/DEMO-01/action",&format!("revision={}&action=questionRelease&qid={q}&text=已核對完整病程紀錄",s.e.get_cases_snapshot().2[DEMO.idx()]));
                }
            }
            if state>=7{
                s.act(&inc,DEMO,"read",json!({}));
                s.act(&inc,DEMO,"questionDecision",json!({"id":q,"key":if state==8{"followup"}else{"confirm"},"text":"請核對來源內容","shift":"小夜班","due":"23:59","dueDate":"2099-03-01","backupShift":"值班護理主管"}));
            }
        }
        // 0 沒回覆、1 只答收到、2 已回覆、3 沒回覆就升級、4 只答收到又升級、5 回覆後升級、6 主管查過、7 以後都已確認。
        let any=|set:&[i32]| [a,b].iter().any(|v|set.contains(v));
        let role=if any(&[5]) {0} else if any(&[0,3]) {1} else if any(&[1,2,4,6]) {2} else {3};
        let label=["暫停承接，等主管查核","等交班者回覆疑點","等接班者確認疑點","已發布待承接"][role];
        let queue=s.page(&inc,"/overview");
        let hero=queue.split_once("ward-shift-title").unwrap().1.split("</section>").next().unwrap();
        assert!(hero.contains(if role<2{"/case/EVAL-01"}else{"/case/DEMO-01"}),"{a} {b} {hero}");
        assert!(queue.contains(label));
        assert!(s.page(&inc,"/case/DEMO-01").contains(label));
        assert!(s.page(&s.admin,"/admin/case/DEMO-01").contains(label));
        let triage=s.page(&s.admin,"/admin/triage?filter=receive");
        let home=s.page(&s.admin,"/admin/dashboard");
        assert_eq!(home.contains("重大疑點等你查核"),role==0);
        assert_eq!(triage.contains("重大疑點待管理者覆核"),role==0);
        counts[role].fetch_add(1,std::sync::atomic::Ordering::Relaxed);
    });});
    assert!(counts.iter().all(|n| n.load(std::sync::atomic::Ordering::Relaxed)>0), "四種情況都要走到 {counts:?}");
}

#[test]
fn legacy_agreement_survives_supplementary_source() {
    let s = Site::new();
    let inc = question(&s, A);
    s.act(&inc, DEMO, "read", json!({}));
    decision(&s, &inc, "followup");
    s.act(&inc, DEMO, "accept", json!({"staffId":"RN-E01"}));
    let mut doc = s.export();
    nested(&mut doc["tables"]["state"][0][1], |v| {
        v["cases"]["DEMO-01"]["details"]["question_decisions"][QID]
            .as_object_mut()
            .unwrap()
            .remove("agreed")
            .unwrap();
    });
    let old = s.restore(&doc);
    let ex = old.login(Executor);
    assert!(old.page(&ex, TASKS).contains(A));
    old.save(
        "/admin/case/DEMO-01/action",
        &format!(
            "revision={}&action=updateSource",
            old.e.get_cases_snapshot().2[DEMO.idx()]
        ),
    );
    let h = old.page(&ex, TASKS);
    assert!(h.contains("DEMO-01-T2"));
    assert!(
        h.contains(Q) && h.contains(A),
        "管理者載入補充來源後，舊追蹤單仍在，承接問答消失"
    );
}

#[test]
fn manual_a_cannot_be_mistagged_by_exact_fill_form() {
    let s = Site::new();
    s.act(&s.out, ID, "manual", json!({"confirmed":true}));
    let fx = handoff_core::workflow::Workflow::fixtures().fixture(ID);
    let draft = handoff_core::workflow::Workflow::compile_draft(fx, fx.sources).unwrap();
    assert!(!s.page(&s.out, "/case/EVAL-01").contains("data-source-fill"));
    let response = s.post(
        &s.out,
        "/case/EVAL-01/action",
        &format!(
            "action=edit&revision={}&onlyEmpty=yes&draft={}",
            s.e.get_cases_snapshot().2[ID.idx()],
            url_encode(&draft)
        ),
    );
    if response.status() >= 400
        || response
            .header("Location")
            .is_some_and(|loc| loc.contains("err="))
    {
        return;
    }
    prep(&s);
    s.save("/admin/governance", PAUSE);
    let c = case_snapshot(&s.e, ID);
    let result = publish(&s, &s.out);
    assert!(
        c.details.round.filled.is_empty() && result.status() == 200,
        "A 被標為 {}，停 C 後簽認 HTTP {}",
        c.details.round.filled,
        result.status()
    );
}

#[test]
fn suspended_fill_is_counted_as_suspension() {
    let mut s = Site::new();
    fill(&mut s);
    prep(&s);
    s.save("/admin/governance", PAUSE);
    let r = publish(&s, &s.out);
    assert_eq!(r.status(), 409);
    assert!(String::from_utf8_lossy(r.body()).contains("固定範本已停用"));
    let usage = handoff_core::office::usage::collect(s.path(), 0).unwrap();
    assert_eq!(usage.blocked, 1);
    assert_eq!(
        usage.causes,
        vec![("起草版本停用".to_owned(), 1)],
        "四項全勾，唯一原因是停用 C"
    );
}

#[test]
fn supplement_alone_does_not_count_as_manual_rewrite() {
    let mut s = Site::new();
    fill(&mut s);
    drive_to_phase(&s.e, ID, Phase::Receive, &s.out, "", "");
    s.save("/admin/governance", PAUSE);
    s.save(
        "/admin/case/EVAL-01/action",
        &format!(
            "revision={}&action=updateSource",
            s.e.get_cases_snapshot().2[ID.idx()]
        ),
    );
    let c = case_snapshot(&s.e, ID);
    assert!(c.draft.starts_with(&c.versions[0].text));
    assert!(c.draft.contains("追蹤安排補充｜"));
    prep(&s);
    let r = publish(&s, &s.out);
    let n = database::publications(s.path(), None).unwrap().len();
    assert!(
        r.status() >= 400 && n == 1,
        "C 已停用，只加系統補充，交班者沒改稿，發布 HTTP {}，封存 {n} 版",
        r.status()
    );
}

#[test]
fn stop_after_failed_pause_preserves_cutoff() {
    let s = Site::new();
    let upper = failed_pause(&s);
    let start = case_snapshot(&s.e, ID).handoff_timer.unwrap().started_at;
    std::thread::sleep(Duration::from_millis(80));
    s.e.stop();
    let reopened = ServerEngine::new(workspace_dir(), s.path(), 18764, None, None, None);
    reopened.init_store().unwrap();
    let c = case_snapshot(&reopened, ID);
    let t = c.handoff_timer.unwrap();
    assert!(
        c.details.timer_gap && t.active_ms <= upper - start,
        "上限 {} ms，結束後重開 {} ms，gap={}",
        upper - start,
        t.active_ms,
        c.details.timer_gap
    );
}
