use crate::json::{decode_source, Json};
use crate::{AppError, AuditEvent, CaseFixture, CaseId, CaseState, EventList, ISO8601, Phase, QuestionItem, RequiredFact, ReviewKey, RosterInfo, ScenarioKind, SourceField, SourceRecord, Stamp, Str, TaskItem, TimerLogic, TimerTiming, VersionSnapshot, VitalItem};
use std::{borrow::Cow::{Borrowed as B, Owned as O}, collections::{HashMap, HashSet}, path::PathBuf, sync::OnceLock};

pub const OUT_ROLE: &str = "交班護理師";
pub const IN_ROLE: &str = "接班護理師";
const SYS_ROLE: &str = "教學系統";
const INIT_LABEL: &str = "建立來源快照";
/// 管理者載入補充來源時，系統自己加進草稿的那一行怎麼開頭。
pub(crate) const SUPPLEMENT: &str = "追蹤安排補充｜";

#[derive(Clone, Debug, PartialEq, Eq)] pub struct DraftingInput { pub schema_version: i64, pub case_id: String, pub shift: String, pub cutoff: String, pub sources: Vec<SourceRecord> }
#[derive(Clone, Debug, Default)] pub struct ActionPayload { pub unattended:bool, pub only_empty: bool,pub due: Option<String>, pub due_date: Option<String>, pub backup_shift: Option<String>, pub shift: Option<String>, pub confirmed: Option<bool>, pub text: Option<String>, pub key: Option<String>, pub checked: Option<bool>, pub id: Option<String>, pub result: Option<String>, pub staff_id: Option<String> }
#[derive(Clone, Debug)] pub struct ProfileField { pub label: Str, pub text: Str, pub source_id: Str, pub time: Str, pub version: Str }
#[derive(Clone, Debug)] pub struct PatientProfile { pub summary: Str, pub roster: RosterInfo, pub fields: Vec<ProfileField>, pub vitals: Vec<VitalItem>, pub vital_source_id: Str, pub vital_time: Str, pub vital_version: Str, pub context_only: bool, pub review_note: &'static str }
pub struct PrecomputedCase { pub by_id: HashMap<String, SourceRecord>, pub proj_by_id: HashMap<String, SourceRecord>, pub all_sources: Vec<SourceRecord>, pub clinical_add: Vec<SourceRecord>, pub req_source_ids: Vec<String>, pub legacy_roles: HashSet<String>, pub sup_id: String, pub s5_id: String }
pub struct CaseInitSeed { pub resolved: bool, pub sources: &'static [SourceRecord], pub cutoff: &'static str, pub tasks: &'static [TaskItem], pub detail: &'static str }
pub struct FixtureStore { pub cases: Vec<CaseFixture>, pub precomputed: Vec<PrecomputedCase>, pub init_seeds: Vec<CaseInitSeed> }
impl FixtureStore { #[inline] pub fn fixture(&self, id: CaseId) -> &CaseFixture { &self.cases[id.idx()] } #[inline] pub fn pre(&self, id: CaseId) -> &PrecomputedCase { &self.precomputed[id.idx()] } }

static FIXTURES: OnceLock<FixtureStore> = OnceLock::new();
pub fn locate_site_dir() -> PathBuf {
    let target = "GenAI護理交接班系統_十個合成評估案例.json";
    if let Some(dir) = std::env::var_os("HANDOFF_SITE_DIR").filter(|x|!x.is_empty()) {return PathBuf::from(dir);}
    // A portable runtime must never fall back to another copy's data on this Mac.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(runtime)=exe.parent().and_then(|p|p.parent()).filter(|p|p.ends_with("runtime")){
            if let Some(site)=runtime.parent() {return site.to_path_buf();}
        }
    }
    let mut cands=Vec::new();
    if let Ok(exe) = std::env::current_exe() { cands.extend(exe.ancestors().skip(1).take(3).map(PathBuf::from)); }
    cands.extend(std::env::current_dir().ok());
    // 開發時才找原始碼資料夾。正式版不帶著製作者電腦的路徑。
    #[cfg(debug_assertions)]
    cands.extend(option_env!("CARGO_MANIFEST_DIR").map(PathBuf::from));
    cands.into_iter().find(|d| d.join(target).is_file()).unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}
pub fn fixtures() -> &'static FixtureStore { FIXTURES.get_or_init(|| load_fixtures(&locate_site_dir())) }
#[inline] fn leak_slice<T>(v: Vec<T>) -> &'static [T] { Box::leak(v.into_boxed_slice()) }
#[inline] fn leak_str(s: String) -> &'static str { Box::leak(s.into_boxed_str()) }
#[inline] fn werr(m: &'static str) -> AppError { AppError::new(422, "WORKFLOW", m) }
#[inline] fn ierr(m: impl Into<Str>) -> AppError { AppError::new(400, "BAD_IMPORT", m) }
#[inline] fn has_pfx(id: &str, cid: &str) -> bool { id.starts_with(cid) && id.as_bytes().get(cid.len()) == Some(&b'-') }
#[inline] fn is_canon(fx: &CaseFixture, srcs: &[SourceRecord], cut: &str) -> bool { fx.cutoff.as_ref() <= cut && std::ptr::eq(srcs.as_ptr(), fx.sources.as_ptr()) && srcs.len() == fx.sources.len() }

pub fn load_fixtures(site_dir: &std::path::Path) -> FixtureStore {
    let vmeta = [("體溫", "°C"), ("心率", "次／分"), ("呼吸", "次／分"), ("血壓", "mmHg"), ("SpO₂", "%"), ("氧氣支持", "")];
    let src = |cid: &str, n: usize, t: &str, ti: &str, tx: &str| SourceRecord { case_id: O(cid.to_owned()), id: O(format!("{}-S{}", cid, n)), version: B("v1.0"), time: O(t.to_owned()), title: O(ti.to_owned()), text: O(tx.to_owned()), fields: None, roster: None, vitals: None };
    let fld = |l: &'static str, tx: String| SourceField { label: B(l), text: O(tx) };
    let join_f = |fs: &[SourceField]| fs.iter().map(|f| f.text.as_ref()).collect::<Vec<_>>().join(" ");
    let demo_specs = [
        (CaseId::Demo01, "案例 A", ScenarioKind::Standard, "檢查報告待回覆", "住院觀察・檢查追蹤", "68 歲女性・發燒與咳嗽", "胸腔內科", "住院第 2 天", "胸部 X 光報告待回傳", "右手背留置周邊靜脈導管，敷料乾燥，穿刺處未見紅腫。", "本班皮膚評估記載無開放性傷口。", "08:15", "68 歲女性，因發燒、咳嗽兩天入院觀察。", "有高血壓病史；平時可自行活動，與家人同住。", "14:35", "午間仍咳嗽、有少量白痰，病人表示休息時沒有喘。胸部 X 光已完成，報告尚未回傳。", "清醒，可正確回答人、時、地；可自行坐起，走到洗手間時由家人陪同。", "14:30", ["37.8", "92", "20", "128/74", "95", "室內空氣"], &[("13:40", "護理紀錄", "本班已完成排定的影像檢查。報告仍待回傳。"), ("14:10", "用藥與過敏紀錄", "本班用藥紀錄未列變動。過敏欄記載膠帶過敏。"), ("14:50", "班內待辦清單", "小夜班責任護理師須查詢報告回傳狀態，並記錄查詢結果。")][..], "查詢影像報告回傳狀態並記錄"),
        (CaseId::Demo02, "案例 B", ScenarioKind::Conflict, "核對檢查排程", "檢查準備・排程核對", "56 歲男性・貧血原因評估", "胃腸肝膽科", "住院第 3 天", "核對明日大腸鏡排程與過敏欄", "左前臂留置周邊靜脈導管，目前封管，敷料完整。", "右手背採血處有一小片瘀青，皮膚完整。", "08:25", "56 歲男性，因疲倦、起身時頭暈入院，正接受貧血原因評估，明日排有大腸鏡檢查。", "有第二型糖尿病病史；住院前可自行步行及盥洗。", "14:32", "下午在床邊坐起時仍短暫頭暈，坐定後緩解；病人表示本班沒有腹痛。", "清醒，能敘述不適；本班由一人陪同走到洗手間，步伐較慢。", "14:25", ["36.7", "84", "16", "112/68", "98", "室內空氣"], &[("13:30", "用藥與過敏紀錄", "本班用藥紀錄未列變動。過敏欄尚未完成核對，須交下一班追蹤。"), ("14:05", "護理紀錄", "紀錄所列的明日檢查時間為 09:00。"), ("14:40", "排程通知", "明日檢查暫列 10:00，與護理紀錄的 09:00 有歧異。"), ("14:48", "班內待辦清單", "目前未列待回報檢查結果。小夜班責任護理師須追蹤過敏欄核對。")], "追蹤過敏欄核對並記錄結果"),
        (CaseId::Demo03, "案例 C", ScenarioKind::Timeout, "人工交班備援", "住院觀察・轉人工交班", "72 歲女性・頻尿與排尿不適", "一般內科", "住院第 1 天", "尿液檢驗結果待回報", "本班自行解尿，未留置導尿管；下床時使用自備單點手杖。", "會陰部皮膚情形在本班紀錄中未載明。", "09:05", "72 歲女性，因頻尿、排尿灼熱感與發燒入院觀察。", "有膝關節退化病史；平時使用單點手杖步行，自述可自行如廁。", "14:40", "相較上午，下午仍頻繁如廁並訴排尿灼熱；本班尿液檢體已送驗，結果待回報。", "清醒，能依問題作答；本班使用手杖，由一人陪同至洗手間。", "14:35", ["37.6", "88", "18", "136/76", "97", "室內空氣"], &[("13:50", "護理紀錄", "本班已送出排定的檢體，檢驗結果待回報。"), ("14:20", "用藥與過敏紀錄", "本班用藥紀錄未列變動。過敏欄記載乳膠過敏。"), ("14:47", "班內待辦清單", "小夜班責任護理師須查詢檢驗回報狀態並留存結果。")], "查詢檢驗回報狀態並記錄"),
    ];
    let mut all_fixtures: Vec<CaseFixture> = demo_specs.iter().map(|&(id, alias, sc, ti, diag, sum, dep, stay, foc, ln, sk, ht, re, hi, at, co, fu, vt, vs, ss, task)| {
        let (cid, bed, dm) = (id.as_str(), format!("{:02}床", id.idx() + 1), re.split('，').next().unwrap_or("").to_owned());
        let (p1, p2, p3) = (vec![fld("住院原因", re.into()), fld("既往病史", hi.into())], vec![fld("本班病況", co.into()), fld("意識與活動", fu.into())], vec![fld("病人識別", format!("{}，{} 床，{}。", cid, bed.trim_end_matches('床'), dm)), fld("住院資料", format!("{}，{}。", dep, stay)), fld("管路／裝置", ln.into()), fld("皮膚／傷口", sk.into()), fld("本班重點", format!("{}。", foc))]);
        let vit: Vec<VitalItem> = vmeta.iter().zip(vs).map(|((l, u), v)| VitalItem { label: B(l), unit: Some(B(u)), value: O(v.into()) }).collect();
        let v_tx = format!("{}。", vit.iter().map(|v| { let u = v.unit.as_deref().unwrap_or(""); if u.is_empty() { format!("{} {}", v.label, v.value) } else { format!("{} {} {}", v.label, v.value, u) } }).collect::<Vec<_>>().join("、"));
        let mut sources: Vec<SourceRecord> = ss.iter().enumerate().map(|(i, (t, ttl, tx))| src(cid, i + 1, t, ttl, tx)).collect();
        let mut add_c = |s: &str, tm: &str, ttl: &'static str, fs: Option<Vec<SourceField>>, ro: Option<RosterInfo>, v: Option<Vec<VitalItem>>, tx: String| {
            sources.push(SourceRecord { case_id: B(cid), id: O(format!("{}-{}", cid, s)), version: B("v1.0"), time: O(tm.into()), title: B(ttl), text: O(tx), fields: fs, roster: ro, vitals: v });
        };
        let (p1t, p2t, p3t) = (join_f(&p1), join_f(&p2), join_f(&p3));
        add_c("P1", ht, "合成入院評估", Some(p1), None, None, p1t); add_c("P2", at, "合成本班病況評估", Some(p2), None, None, p2t);
        add_c("P3", at, "合成床邊交班紀錄", Some(p3), Some(RosterInfo { demographics: O(dm), department: O(dep.into()), stay: O(stay.into()), focus: O(foc.into()) }), None, p3t);
        add_c("V1", vt, "合成生命徵象紀錄", None, None, Some(vit), v_tx);
        let tasks = vec![TaskItem { id: O(format!("{}-T1", cid)), title: B(task), owner: B("小夜班責任護理師"), done: false, result: String::new(), at: String::new(), completed_by: None }];
        CaseFixture { id, bed: O(bed), summary: B(sum), alias: B(alias), pair: None, group: None, is_general: false, required_count: 0, required: Vec::new(), shift: B("白班 → 小夜班"), cutoff: B("15:00"), scenario: sc, title: B(ti), diagnosis: B(diag), sources: leak_slice(sources), tasks: leak_slice(tasks) }
    }).collect();
    let eval_sums = ["66 歲男性・跌倒後右側胸痛", "65 歲男性・跌倒後左側胸痛", "54 歲女性・反覆上腹悶痛", "55 歲女性・餐後上腹灼熱", "70 歲女性・腹瀉後倦怠", "71 歲女性・腹瀉後全身無力", "58 歲男性・膽囊切除術後第 1 天", "59 歲男性・膽囊切除術後第 1 天", "74 歲女性・雙側腳踝水腫", "73 歲女性・雙腳水腫"];
    if let Some(arr) = std::fs::read(site_dir.join("GenAI護理交接班系統_十個合成評估案例.json")).ok().and_then(|raw| Json::parse(&raw).ok()).as_ref().and_then(|j| j.get("cases")).and_then(Json::as_arr) {
        for (i, ec) in arr.iter().enumerate() {
            let (Some(id_s), Some(bed), Some(pair), Some(grp), Some(ti), Some(diag), Some(sh), Some(cut)) = (ec.jstr("id"), ec.jstr("bed"), ec.ji64("pair"), ec.jstr("group"), ec.jstr("title"), ec.jstr("diagnosis"), ec.jstr("shift"), ec.jstr("cutoff")) else { continue };
            let (Some(cid), Some(srcs)) = (CaseId::parse(id_s), ec.get("sources").and_then(Json::as_arr).and_then(|a| a.iter().map(decode_source).collect::<Option<Vec<_>>>())) else { continue };
            let Some(tasks) = ec.get("tasks").and_then(Json::as_arr).and_then(|a| a.iter().map(|t| Some(TaskItem { id: O(t.jstr("id")?.into()), title: O(t.jstr("title")?.into()), owner: O(t.jstr("owner")?.into()), done: false, result: String::new(), at: String::new(), completed_by: None })).collect::<Option<Vec<_>>>()) else { continue };
            let Some(req) = ec.get("required").and_then(Json::as_arr).and_then(|a| a.iter().map(|r| Some(RequiredFact { source_id: O(r.jstr("sourceId")?.into()), fact: O(r.jstr("fact")?.into()) })).collect::<Option<Vec<_>>>()) else { continue };
            all_fixtures.push(CaseFixture { id: cid, bed: O(bed.into()), summary: B(eval_sums.get(i).copied().unwrap_or("")), alias: O(format!("配對 {}・{}", pair, grp)), pair: Some(pair as usize), group: Some(O(grp.into())), is_general: grp == "一般組", required_count: req.len(), required: req, shift: O(sh.into()), cutoff: O(cut.into()), scenario: ScenarioKind::Standard, title: O(ti.into()), diagnosis: O(diag.into()), sources: leak_slice(srcs), tasks: leak_slice(tasks) });
        }
    }
    let (mut precomputed, mut init_seeds) = (Vec::with_capacity(all_fixtures.len()), Vec::with_capacity(all_fixtures.len()));
    for fx in &all_fixtures {
        let (cid, sn) = (fx.id.as_str(), if fx.scenario == ScenarioKind::Conflict { 6 } else { 4 });
        let (sup_id, s5_id, mut perm) = (format!("{}-S{}", cid, sn), format!("{}-S5", cid), fx.sources.to_vec());
        perm.push(src(cid, sn, "15:12", "追蹤安排補充", "原追蹤項目維持。執行紀錄須補註查詢時間，已回填的項目請核對原紀錄。"));
        if fx.scenario == ScenarioKind::Conflict { perm.push(src(cid, 5, "14:58", "排程室覆核紀錄", "排程室回覆明日檢查為 10:00。14:05 紀錄的 09:00 為舊排程。過敏欄仍待核對。")); }
        let (mut by_id, mut proj_by_id) = (HashMap::with_capacity(perm.len()), HashMap::with_capacity(perm.len()));
        for r in &perm {
            let mut out = SourceRecord { case_id: r.case_id.clone(), id: r.id.clone(), version: r.version.clone(), time: r.time.clone(), title: r.title.clone(), text: r.text.clone(), fields: None, roster: None, vitals: None };
            if let Some(fs) = &r.fields {
                let nf: Vec<SourceField> = fs.iter().filter(|f| f.label != "本班重點").map(|f| SourceField { label: f.label.clone(), text: if f.label == "病人識別" { O(format!("{}（合成案例）。", r.case_id)) } else { f.text.clone() } }).collect();
                out.text = O(join_f(&nf)); out.fields = Some(nf);
            }
            if let Some(vs) = &r.vitals { out.vitals = Some(vs.iter().map(|v| VitalItem { label: v.label.clone(), unit: None, value: v.value.clone() }).collect()); }
            by_id.insert(r.id.to_string(), r.clone()); proj_by_id.insert(r.id.to_string(), out);
        }
        let clinical_add = fx.sources.iter().filter(|s| matches!(s.id.get(cid.len() + 1..), Some("P1" | "P2" | "P3" | "V1"))).cloned().collect();
        let req_source_ids = fx.sources.iter().filter(|s| s.id.contains("-S")).map(|s| s.id.to_string()).collect();
        let mut legacy_roles: HashSet<String> = ["交班護理師", "接班護理師", "教學系統", "GenAI 系統"].into_iter().map(str::to_owned).collect();
        for t in fx.tasks { legacy_roles.insert(t.owner.to_string()); }
        precomputed.push(PrecomputedCase { by_id, proj_by_id, all_sources: perm, clinical_add, req_source_ids, legacy_roles, sup_id, s5_id });
        init_seeds.push(CaseInitSeed { resolved: fx.scenario != ScenarioKind::Conflict, sources: fx.sources, cutoff: leak_str(fx.cutoff.to_string()), tasks: fx.tasks, detail: leak_str(format!("{}・{}・截點 {}", cid, fx.shift, fx.cutoff)) });
    }
    FixtureStore { cases: all_fixtures, precomputed, init_seeds }
}

pub struct Workflow;
impl Workflow {
    pub fn fixtures_init_or_get(site_dir: &std::path::Path) -> &'static FixtureStore { FIXTURES.get_or_init(||load_fixtures(site_dir)) }
    #[inline] pub fn fixtures() -> &'static FixtureStore { fixtures() }
    pub fn initial_state_at(at: &Stamp) -> [CaseState; 13] {
        let store = fixtures();
        std::array::from_fn(|i| { let s = &store.init_seeds[i]; CaseState { details: Default::default(), phase: Phase::Prepare, resolved: s.resolved, updated: false, manual: false, read: false, sources: B(s.sources), cutoff: B(s.cutoff), draft: String::new(), checks: Vec::new(), versions: Vec::new(), questions: Vec::new(), events: EventList::One(AuditEvent { at: at.clone(), role: B(SYS_ROLE), label: B(INIT_LABEL), detail: B(s.detail), actor: None }), tasks: B(s.tasks), reset_epoch: None, timer_reset_epoch: None, accepted_at: None, profile_supplement: None, handoff_timer: None, generation: None, initial_generated_draft: None, last_edited_by: None, last_reviewed_by: None, accepted_by: None } })
    }
    pub fn initial_state() -> [CaseState; 13] { Self::initial_state_at(&ISO8601::now_stamp()) }
    #[inline] pub fn has_clinical(sources: &[SourceRecord], fx: Option<&CaseFixture>) -> bool {
        if fx.is_some_and(|f| std::ptr::eq(sources.as_ptr(), f.sources.as_ptr()) && sources.len() == f.sources.len()) { return true; }
        let mut m = 0u8;
        for s in sources { let b = s.id.as_bytes(); if b.len() >= 3 && b[b.len() - 3] == b'-' { match (b[b.len() - 2], b[b.len() - 1]) { (b'P', b'1') => m |= 1, (b'P', b'2') => m |= 2, (b'P', b'3') => m |= 4, (b'V', b'1') => m |= 8, _ => {} } } }
        m == 15
    }
    pub fn upgrade_case(id: CaseId, cur: CaseState) -> CaseState {
        let store = fixtures();
        if !cur.phase.is_measurable() || Self::has_clinical(&cur.sources, Some(store.fixture(id))) { return cur; }
        let present: HashSet<&str> = cur.sources.iter().map(|s| s.id.as_ref()).collect();
        let adds: Vec<SourceRecord> = store.pre(id).clinical_add.iter().filter(|s| !present.contains(s.id.as_ref())).cloned().collect();
        if adds.is_empty() { return cur; }
        let detail = adds.iter().map(|s| s.id.as_ref()).collect::<Vec<_>>().join("、");
        let mut item = cur; item.sources.to_mut().extend(adds);
        item.events.push(AuditEvent { at: ISO8601::now_stamp(), role: B(SYS_ROLE), label: B("補入合成病況來源"), detail: O(detail), actor: None });
        if item.phase == Phase::Review { item.checks.clear(); item.profile_supplement = Some(true); }
        item
    }
    pub fn patient_profile(id: CaseId, item: Option<&CaseState>) -> PatientProfile {
        let (fx, cid) = (fixtures().fixture(id), id.as_str()); let active = item.map_or(fx.sources, |c| c.sources.as_ref());
        let ms = |s: &SourceRecord, suf: &str| has_pfx(&s.id, cid) && &s.id[cid.len() + 1..] == suf;
        let get = |suf: &str| active.iter().find(|s| ms(s, suf)).or_else(|| fx.sources.iter().find(|s| ms(s, suf)));
        let has_act = |sid: &str| active.iter().any(|s| s.id == sid);
        let (adm, obs, bed, meas, conf) = (get("P1").unwrap(), get("P2").unwrap(), get("P3").unwrap(), get("V1").unwrap(), fx.scenario == ScenarioKind::Conflict);
        let mut fields = Vec::with_capacity(12);
        for s in [adm, obs, bed] { if let Some(fs) = &s.fields { for f in fs { if f.label != "病人識別" && f.label != "本班重點" { fields.push(ProfileField { label: f.label.clone(), text: f.text.clone(), source_id: s.id.clone(), time: s.time.clone(), version: s.version.clone() }); } } } }
        let mut push_l = |label: &'static str, s: &SourceRecord, text: String| fields.push(ProfileField { label: B(label), text: O(text), source_id: s.id.clone(), time: s.time.clone(), version: s.version.clone() });
        let (med, tst, flw) = (get(if conf { "S1" } else { "S2" }).unwrap(), get(if conf { "S4" } else { "S1" }).unwrap(), get(if conf { "S4" } else { "S3" }).unwrap());
        let sent = |t: &str, k: usize| format!("{}。", t.split('。').nth(k).unwrap_or(""));
        push_l("用藥變動", med, sent(&med.text, 0)); push_l("過敏紀錄", med, sent(&med.text, 1));
        push_l("檢驗／檢查", tst, if conf { sent(&tst.text, 0) } else { tst.text.to_string() });
        if conf { if let Some(c) = get("S5").filter(|s| has_act(&s.id)) { push_l("檢查排程", c, format!("{}。", c.text.split('。').take(2).collect::<Vec<_>>().join("。"))); } else { let (s2, s3) = (get("S2").unwrap(), get("S3").unwrap()); push_l("原排程", s2, s2.text.to_string()); push_l("排程待釐清", s3, s3.text.to_string()); } }
        push_l("交班追蹤", flw, flw.text.to_string());
        if let Some(sup) = active.iter().find(|s| ms(s, if conf { "S6" } else { "S4" })) { push_l("追蹤補充", sup, sup.text.to_string()); }
        let ctx_only = [&adm.id, &obs.id, &bed.id, &meas.id].iter().any(|x| !has_act(x));
        let review_note = if ctx_only { "病況與生命徵象為本次新增的合成背景。這份既有交班稿的核准範圍可在「已發布版本」查看。" }
            else if item.is_some_and(|c| c.phase == Phase::Review && c.profile_supplement == Some(true)) { "已補入合成病況與生命徵象；原草稿保留，請對照新增來源後再覆核。" } else { "" };
        PatientProfile { summary: fx.summary.clone(), roster: bed.roster.clone().unwrap_or_else(|| RosterInfo { demographics: B(""), department: B(""), stay: B(""), focus: B("") }), fields, vitals: meas.vitals.clone().unwrap_or_default(), vital_source_id: meas.id.clone(), vital_time: meas.time.clone(), vital_version: meas.version.clone(), context_only: ctx_only, review_note }
    }
    pub fn check_snapshot(fx: &CaseFixture, item: &CaseState) -> Result<(), AppError> {
        crate::intake::ready(fx.id, item)?;
        if !item.resolved { return Err(werr("兩份檢查排程時間不同，請先核對補充紀錄。")); }
        let cid = fx.id.as_str();
        if item.sources.is_empty() || !item.sources.iter().all(|s| s.case_id == cid && !s.id.is_empty() && !s.version.is_empty() && !s.time.is_empty() && s.time.as_ref() <= item.cutoff.as_ref()) { return Err(werr("案例或截點與來源不符，請核對後再繼續。")); }
        Ok(())
    }
    pub fn drafting_input(id: CaseId, current: &CaseState) -> Result<DraftingInput, AppError> {
        let store = fixtures(); let (fx, item, pre) = (store.fixture(id), Self::upgrade_case(id, current.clone()), store.pre(id));
        Self::check_snapshot(fx, &item)?; if !ISO8601::is_clock(&item.cutoff) { return Err(werr("資料截點不符，請改用人工交班。")); }
        let mut sources = Vec::with_capacity(item.sources.len());
        for c in item.sources.iter() {
            let r = pre.by_id.get(c.id.as_ref()).filter(|r| r.id == c.id && r.case_id == c.case_id && r.version == c.version && r.title == c.title && r.time == c.time && r.text == c.text).ok_or_else(|| werr("來源與內建合成紀錄不符，請改用人工交班。"))?;
            sources.push(pre.proj_by_id.get(r.id.as_ref()).unwrap().clone());
        }
        crate::intake::project(&item, &mut sources)?;
        Ok(DraftingInput { schema_version: 1, case_id: id.as_str().into(), shift: fx.shift.to_string(), cutoff: item.cutoff.to_string(), sources })
    }
    /// 模型與範本只看到案例代碼。成稿後在本機把床號、年齡與性別對回 I 欄，護理師才認得出是哪一床。
    pub fn identified(fx: &CaseFixture, sources: &[SourceRecord], draft: &str) -> String {
        let full = Self::compile_draft(fx, sources).ok().and_then(|text| crate::isbar::parse(&text));
        let (Some(mut parts), Some([identity, ..])) = (crate::isbar::parse(draft), full) else { return draft.to_owned() };
        parts[0] = identity;
        crate::isbar::serialize_owned(&parts)
    }
    /// 固定規則替這一床整理出來的原文。載入過補充來源的床，前後兩種都算。
    pub(crate) fn rule_texts(id: CaseId) -> Vec<String> {
        let (fx, pre) = (fixtures().fixture(id), fixtures().pre(id));
        let mut later = fx.sources.to_vec();
        later.extend(pre.by_id.get(&pre.sup_id).cloned());
        [fx.sources.to_vec(), later].iter().filter_map(|s| Self::compile_draft(fx, s).ok()).collect()
    }
    #[inline] fn cite(s: &SourceRecord) -> String { format!("［{}・{}］", s.id, s.version) }
    pub fn compile_draft(fx: &CaseFixture, sources: &[SourceRecord]) -> Result<String, AppError> {
        let cid = fx.id.as_str();
        let find = |suf: &str| sources.iter().find(|s| s.id.starts_with(cid) && &s.id[cid.len()..] == suf);
        let get = |suf: &str| find(suf).ok_or_else(|| werr("交班草稿缺少對應的病況來源，請先核對來源。"));
        let line = |n: usize, idx: usize, tm: bool| -> Result<String, AppError> {
            let r = find(&format!("-S{}", n)).ok_or_else(|| werr("交班欄位缺少對應的來源內容，請改採人工整理。"))?;
            let part = r.text.split('。').nth(idx).filter(|p| !p.is_empty()).ok_or_else(|| werr("交班欄位缺少對應的來源內容，請改採人工整理。"))?;
            Ok(format!("{}{}。{}", if tm { format!("{} ", r.time) } else { String::new() }, part, Self::cite(r)))
        };
        let facts = |e: &SourceRecord, ls: &[&str]| format!("{} {}{}", e.time, ls.iter().filter_map(|l| e.fields.as_ref()?.iter().find(|f| f.label == *l).map(|f| f.text.as_ref())).collect::<Vec<_>>().join(" "), Self::cite(e));
        let (adm, obs, bed, vit, conf, s3) = (get("-P1")?, get("-P2")?, get("-P3")?, get("-V1")?, fx.scenario == ScenarioKind::Conflict, get("-S3")?);
        let med = if conf { 1 } else { 2 };
        let mut rl = if conf { vec![line(5, 0, true)?, line(2, 0, true)?, line(3, 0, true)?, line(5, 1, false)?] } else { Vec::new() };
        rl.push(if conf { line(4, 1, false)? } else { format!("{}{}", s3.text, Self::cite(s3)) });
        let obs_l: &[&str] = if obs.fields.as_ref().is_some_and(|fs| fs.iter().any(|f| f.label == "溝通方式")) { &["意識與活動", "溝通方式"] } else { &["意識與活動"] };
        if let Some(extra) = sources.iter().find(|s|s.time=="15:12" && s.title=="追蹤安排補充") {
            rl.push(format!("{}{}", extra.text, Self::cite(extra)));
        }
        let fields = [
            facts(bed, &["病人識別", "住院資料"]),
            format!("{}\n{}\n{}", facts(adm, &["住院原因"]), facts(obs, &["本班病況"]), if conf { line(4,0,false)? } else { let record=get("-S1")?; format!("{}{}",record.text, Self::cite(record)) }),
            format!("{}\n{}\n{}", facts(adm, &["既往病史"]),line(med,0,true)?, if conf {format!("過敏待確認。{}",line(5,2,false)?)} else {line(med,1,false)?}),
            format!("{} {}{}\n{}\n{}",vit.time,vit.text,Self::cite(vit),facts(obs,obs_l),facts(bed,&["管路／裝置","皮膚／傷口"])),
            rl.join("\n"),
        ];
        Ok(crate::isbar::serialize_owned(&fields))
    }
    pub fn apply(cur: &CaseState, id: CaseId, action: &str, payload: &ActionPayload, defer_draft: bool, now_ms: i64) -> Result<CaseState, AppError> {
    let (fx, mut item, st) = (fixtures().fixture(id), Self::upgrade_case(id, cur.clone()), fixtures());
        let (ver_ms, acc_ms) = (item.versions.last().and_then(|v| ISO8601::parse_any_ms(v.at.as_str())).unwrap_or(0), item.accepted_at.as_ref().and_then(|s| ISO8601::parse_any_ms(s.as_str())).unwrap_or(0));
        let stamp = ISO8601::format_stamp(now_ms.max(match action { "approve" | "read" | "ask" | "answer" | "accept" => ver_ms, "complete" => ver_ms.max(acc_ms), _ => 0 }));
        let okp = |a: &[Phase], p: Phase| if a.contains(&p) { Ok(()) } else { Err(werr("目前的交接階段無法執行這項操作。")) };
        let req = |c: bool, m: &'static str| if c { Ok(()) } else { Err(werr(m)) };
        let ev = |it: &mut CaseState, r: &'static str, l: &'static str, d: Str| it.events.push(AuditEvent { at: stamp.clone(), role: B(r), label: B(l), detail: d, actor: None });
        let reopen = |it: &mut CaseState| { if matches!(it.phase, Phase::Tasks | Phase::Done) { crate::questions::remember(it); } it.phase = Phase::Review; it.read = false; it.checks.clear(); it.accepted_by = None; it.accepted_at = None; };
        // 表單和 API 共用同一份整理後的文字，必填、字數、個資檢查和操作紀錄才會一致。
        // 稿件另由 received 整理，覆核說明沿用原有的 2000 字欄位。
        let mut cleaned;
        let payload = if action == "edit" || (payload.text.is_none() && payload.result.is_none()) {
            payload
        } else {
            cleaned = payload.clone();
            for text in [&mut cleaned.text, &mut cleaned.result].into_iter().flatten() {
                *text = crate::clinical::visible(text);
                let count = text.trim().chars().count();
                if action != "approve" && count > 1200 {
                    return Err(crate::clinical::invalid(format!("目前有 {count} 字，上限為 1200 字。請縮短後再送出。")));
                }
                if let Some(hint) = crate::clinical::personal_hint_beside(text, if action == "approve" { &item.draft } else { "" }) {
                    return Err(crate::clinical::invalid(hint));
                }
            }
            &cleaned
        };
        match action {
            "resolve" => { okp(&[Phase::Prepare], item.phase)?; req(fx.scenario == ScenarioKind::Conflict && !item.resolved, "目前沒有待釐清的排程衝突。")?; let s5 = st.pre(id).by_id.get(&st.pre(id).s5_id).unwrap().clone(); let s5_id = s5.id.clone(); item.sources.to_mut().push(s5); item.resolved = true; ev(&mut item, OUT_ROLE, "釐清排程衝突", O(format!("{}・採用排程室覆核時間 10:00，留存兩筆原紀錄。", s5_id))); }
            "generate" | "manual" => {
                okp(if action == "generate" { &[Phase::Prepare][..] } else { &[Phase::Prepare, Phase::Review][..] }, item.phase)?;
                if item.phase == Phase::Prepare { req(payload.confirmed == Some(true), "請先確認案例、班別與資料截點。")?; } Self::check_snapshot(fx, &item)?;
                let to = action == "generate" && fx.scenario == ScenarioKind::Timeout;
                if item.phase == Phase::Prepare { let cut_s = item.cutoff.to_string(); ev(&mut item, OUT_ROLE, "H1 核對來源", O(format!("{}・資料截點 {}", fx.shift, cut_s))); }
                if to { ev(&mut item, SYS_ROLE, "模擬生成逾時", B("此案例直接演練超過 60 秒的分支。")); }
                item.manual = action == "manual" || to; item.draft = if item.manual || defer_draft { String::new() } else { Self::compile_draft(fx, &item.sources)? }; reopen(&mut item);
                let reason = payload.text.as_deref().unwrap_or("").trim();
                if item.manual { ev(&mut item, OUT_ROLE, "轉入人工交班", if cur.phase == Phase::Review && !cur.manual && !reason.is_empty() { O(format!("放棄草稿原因　{reason}。原始輸入保留，請根據來源撰寫交班稿。")) } else { B("原始輸入保留，請根據來源撰寫交班稿。") }); } else { ev(&mut item, "GenAI 系統", "產生示範草稿", B("以本機範本逐項整理來源。")); }
            }
            "edit" => { okp(&[Phase::Review], item.phase)?; let text = crate::clinical::received(payload.text.as_deref().ok_or_else(|| werr("請輸入交班稿。"))?, &item.sources); if item.draft != text {
                    item.details.round.edits += 1;
                    item.draft = text;
                    item.checks.clear();
                } }
            "check" => { okp(&[Phase::Review], item.phase)?; let k = payload.key.as_deref().and_then(ReviewKey::parse).ok_or_else(|| werr("無此覆核項目。"))?; req(crate::isbar::ready(&item.draft), "請先填寫完整的交班稿。ISBAR 五欄都需有內容，缺資料可填待確認。")?; item.checks.retain(|&x| x != k); if payload.checked == Some(true) { item.checks.push(k); } }
            "revise" => { okp(&[Phase::Receive], item.phase)?;
                let reason = payload.text.as_deref().unwrap_or("").trim();
                req(!reason.is_empty() || !item.questions.is_empty(), "請寫明退回原因，或先提出疑點再退回。")?;
                item.details.return_reason=if reason.is_empty() {"請回查交接疑點與當版來源，再次覆核。".into()} else {reason.into()};
                item.details.round.rejections+=1;
                reopen(&mut item);
                let note=item.details.return_reason.clone();
                ev(&mut item, OUT_ROLE, "退回草稿修訂", O(note)); }
            // 承接後才發現錯誤也走同一條路：標示該版、退回覆核，重新發布後由接班者重讀。
            "recall" => {
                okp(&[Phase::Receive, Phase::Tasks, Phase::Done], item.phase)?;
                let reason = payload.text.as_deref().unwrap_or("").trim();
                req(reason.chars().count() >= 4, "請寫明撤回原因，至少四個字。")?;
                let when = if item.phase == Phase::Receive { "" } else { "承接後更正　" };
                let note = format!("第 {} 版　{when}{reason}", item.versions.len());
                item.details.return_reason = format!("交班者撤回{note}");
                reopen(&mut item);
                ev(&mut item, OUT_ROLE, crate::RECALLED, O(note));
            }
            "approve" => {
                okp(&[Phase::Review], item.phase)?; req(crate::isbar::ready(&item.draft), "交班稿尚未填寫完整。請核對各欄後再發布。")?; req(ReviewKey::ALL.iter().all(|k| item.checks.contains(k)), "請逐項核對用藥變動、過敏、待回報結果及追蹤安排。")?;
                Self::check_snapshot(fx,&item)?;
                let problems = crate::clinical::issues(id, &item);
                if !problems.is_empty() {return Err(crate::clinical::invalid(problems.join(" "))); }
                let listed = crate::clinical::pending(id, &item);
                let note = payload.text.as_deref().unwrap_or("").trim();
                let note = if listed.is_empty() { note.to_owned() } else { crate::clinical::arranged(&listed, note) };
                let note = note.as_str();
                crate::clinical::validate_review_notes(id, &item, note)?;
                if !listed.is_empty() {
                    // 和依據放在一起，接班者才知道 W01 說的是哪一句。
                    let rows: Vec<_> = listed.iter().map(|row| crate::clinical::without_advice(row)).collect();
                    item.details.round.field_notes.insert(format!("v{} 差異", item.versions.len() + 1), rows.join("\n"));
                }
                if !note.is_empty(){
                    item.details.round.field_notes.insert(format!("v{}",item.versions.len()+1),note.into());
                    ev(&mut item,OUT_ROLE,"記錄覆核理由",O(note.into()));
                }
                if !item.details.return_reason.is_empty()
                    && item.versions.last().is_some_and(|v| crate::clinical::same_text(&v.text, &item.draft))
                    // 有代號時，舊的依據照貼不算回應，要另外寫為什麼保留。
                    && !crate::questions::substantiated(crate::clinical::kept(note).unwrap_or(if listed.is_empty() { note } else { "" }))
                {
                    return Err(werr("退回後稿件沒有更動。請在「覆核與修改說明」另寫一行「保留」和查核依據，例如「保留 過敏欄已再查過原件」。"));
                }
                item.details.return_reason.clear();
                item.details.new_answer=item.questions.iter().any(|q| !q.answer.is_empty());
                let num = item.versions.len() + 1;
                item.versions.push(VersionSnapshot { number: num, at: stamp.clone(), text: item.draft.clone(), role: B(OUT_ROLE), references: item.sources.iter().map(|s| s.id.clone()).collect(), sources: item.sources.to_vec(), questions: item.questions.clone(), cutoff: item.cutoff.clone(), manual: item.manual, approved_by: None, accepted_by: None, accepted_at: None, generation: None, timing: None });
                item.phase = Phase::Receive; item.read = false; ev(&mut item, OUT_ROLE, leak_str(format!("H2 覆核並發布 v{}", num)), B("保留交班稿、來源快照及覆核時間。"));
            }
            "read" => { okp(&[Phase::Receive], item.phase)?; if !item.read { let d = format!("v{}", item.versions.len()); ev(&mut item, IN_ROLE, "已讀確認稿", O(d)); } item.read = true; item.details.new_answer=false; }
            "ask" => { okp(&[Phase::Receive], item.phase)?; let q = payload.text.as_deref().unwrap_or("").trim(); req(!q.is_empty(), "請填寫要釐清的問題。")?; let (qid, vn) = (format!("{}-Q{}", id.as_str(), item.questions.len() + 1), item.versions.len()); if let Some(field) = payload.key.as_ref().filter(|k|matches!(k.as_str(),"I"|"S"|"B"|"A"|"R")){
                    item.details.question_fields.insert(qid.clone(),field.clone());
                }
                item.questions.push(QuestionItem { id: qid, text: q.into(), answer: String::new(), version: vn, asked_by: None, answered_by: None }); ev(&mut item, IN_ROLE, "提出交班疑點", O(q.into())); }
            "answer" => { okp(&[Phase::Receive,Phase::Review], item.phase)?; let (a, qid) = (payload.text.as_deref().unwrap_or("").trim(), payload.id.as_deref().unwrap_or("")); let idx = item.questions.iter().position(|q| q.id == qid && q.answer.is_empty()).ok_or_else(|| werr("找不到待回覆的疑點。"))?; req(!a.is_empty(), "請填寫釐清結果。")?; item.questions[idx].answer = a.into(); item.read=false; item.details.new_answer=true; ev(&mut item, OUT_ROLE, "回覆交班疑點", O(a.into())); }
            "questionDecision" | "questionRelease" => {
                okp(&[Phase::Receive], item.phase)?;
                let release = action == "questionRelease";
                let (label, detail) = crate::questions::decide(&mut item, payload, release, stamp.as_str())?;
                ev(&mut item, if release { "教學管理者" } else { IN_ROLE }, label, O(detail));
            }
            "accept" => {
                okp(&[Phase::Receive], item.phase)?;
                req(item.read, "請先閱讀並標記目前版本。")?;
                crate::questions::finalize(&mut item, id, stamp.as_str())?;
                item.phase = if item.tasks.iter().all(|t| t.done) { Phase::Done } else { Phase::Tasks };
                let vl = item.versions.len();
                ev(&mut item, IN_ROLE, leak_str(format!("H3 確認承接 v{}", vl)), B("已閱讀本版，逐項核對疑點及後續追蹤責任。"));
            }
            "track" | "receiveTask" => {
                okp(&[Phase::Tasks],item.phase)?;
                req((action=="receiveTask")== (payload.key.as_deref()==Some("received")), "請由接班者確認移交。")?;
                crate::clinical::track(&mut item,payload,stamp.as_str())?;
                let detail=format!("{} · {} · {}",payload.id.as_deref().unwrap_or(""),crate::clinical::status_label(payload.key.as_deref().unwrap_or("")),payload.result.as_deref().unwrap_or(""));
                ev(&mut item, if action=="receiveTask" { IN_ROLE } else {"待辦執行者"}, "更新追蹤進度",O(detail));
            }
            "complete" => { okp(&[Phase::Tasks], item.phase)?; let (res, tid) = (payload.result.as_deref().unwrap_or("").trim(), payload.id.as_deref().unwrap_or("")); let idx = item.tasks.iter().position(|t| t.id == tid && !t.done).ok_or_else(|| werr("找不到待執行的項目。"))?; req(!res.is_empty(), "請由模擬執行者填寫實際完成結果。")?; crate::clinical::finish_task(&mut item,tid,res,stamp.as_str())?; let tm = item.tasks.to_mut(); tm[idx].result = res.into(); tm[idx].done = true; tm[idx].at = stamp.as_str().into(); let (owner, detail, done) = (leak_str(tm[idx].owner.to_string()), format!("{}｜{}", tm[idx].title, res), tm.iter().all(|t| t.done)); ev(&mut item, owner, "實際執行並回填", O(detail)); if done { item.phase = Phase::Done; } }
            "updateSource" => { okp(&[Phase::Receive, Phase::Tasks, Phase::Done], item.phase)?; req(!item.updated, "這筆示範補充紀錄已加入。")?; let add = st.pre(id).by_id.get(&st.pre(id).sup_id).unwrap().clone(); let (aid, atime, aline) = (add.id.clone(), add.time.clone(), format!("\n\n{}｜{}{}", add.title, add.text, Self::cite(&add))); item.sources.to_mut().push(add);
                if item.tasks.iter().any(|t|t.done) {
                    let tid=format!("{}-T{}",id.as_str(),item.tasks.len()+1);
                    item.tasks.to_mut().push(TaskItem{id:O(tid),title:B("依 15:12 補充來源核對原結果並補註查詢時間"),owner:B("小夜班責任護理師"),done:false,result:String::new(),at:String::new(),completed_by:None});
                }
                item.cutoff = atime; item.updated = true; item.draft = format!("{}{}", item.versions.last().map_or("", |v| v.text.as_str()), aline); reopen(&mut item); ev(&mut item, SYS_ROLE, "新增來源，退回 H2", O(format!("{}・更新資料截點為 15:12，請重核追蹤安排。", aid))); }
            _ => return Err(werr("無法辨識此操作。")),
        }
        Ok(if cur.phase != Phase::Review && item.phase == Phase::Review { Self::upgrade_case(id, item) } else { item })
    }
    pub fn validate_legacy(id: CaseId, item: &CaseState, raw_keys: Option<&HashSet<String>>, now_ms: i64) -> Result<CaseState, AppError> {
        const ALLOWED: &[&str] = &["phase", "resolved", "updated", "manual", "read", "sources", "cutoff", "draft", "checks", "versions", "questions", "events", "tasks", "profileSupplement", "handoffTimer"];
        if !id.is_demo() { return Err(ierr("舊版進度未通過檢查：找不到對應的合成案例。")); }
        if raw_keys.is_some_and(|ks| ks.iter().any(|k| !ALLOWED.contains(&k.as_str()))) { return Err(ierr("舊版進度未通過檢查：含有無法辨識的欄位。")); }
        let fx = fixtures().fixture(id);
        if item.phase == Phase::Prepare && !item.updated && !item.manual && !item.read && item.draft.is_empty() && item.checks.is_empty() && item.versions.is_empty() && item.questions.is_empty() && item.handoff_timer.is_none() && item.events.len() == 1 && item.cutoff == fx.cutoff && item.resolved == (fx.scenario != ScenarioKind::Conflict) && std::ptr::eq(item.sources.as_ptr(), fx.sources.as_ptr()) && std::ptr::eq(item.tasks.as_ptr(), fx.tasks.as_ptr()) {
            let e = &item.events.as_slice()[0]; if e.label == INIT_LABEL && e.role == SYS_ROLE && ISO8601::is_valid_strict(e.at.as_str()) && e.detail.len() <= 65536 { return Ok(item.clone()); }
        }
        Self::validate_legacy_full(id, item, now_ms)
    }
    fn valid_checks(cs: &[ReviewKey]) -> bool { let mut m = 0u8; cs.iter().all(|&c| { let b = 1u8 << (c as u8); let ok = (m & b) == 0; m |= b; ok }) }
    fn valid_timing(t: TimerTiming, v_ms: i64) -> bool { t.started_at >= 0 && t.ended_at >= 0 && t.active_ms >= 0 && t.elapsed_ms >= 0 && t.ended_at == v_ms && t.started_at <= t.ended_at && t.active_ms <= t.elapsed_ms && t.elapsed_ms == t.active_ms.max(t.ended_at - t.started_at) }
    fn validate_legacy_full(id: CaseId, item: &CaseState, now_ms: i64) -> Result<CaseState, AppError> {
        const WL: &[&str] = &["建立來源快照", "補入合成病況來源", "釐清排程衝突", "H1 核對來源", "模擬生成逾時", "轉入人工交班", "產生示範草稿", "退回草稿修訂", "已讀確認稿", "提出交班疑點", "回覆交班疑點", "實際執行並回填", "新增來源，退回 H2"];
        let req = |c: bool, m: &str| if c { Ok(()) } else { Err(ierr(format!("舊版進度未通過檢查：{}", m))) };
        let len_ok = |s: &str, m: usize| s.len() <= m || s.chars().count() <= m;
        let pub_ev = |l: &str| (l.starts_with("H2 覆核並發布 v") || l.starts_with("H3 確認承接 v")) && l.rfind('v').is_some_and(|p| { let ds = &l.as_bytes()[p + 1..]; !ds.is_empty() && ds.iter().all(u8::is_ascii_digit) && (ds[0] > b'0' || ds.len() > 1) });
        let (fx, pre, cid) = (fixtures().fixture(id), fixtures().pre(id), id.as_str());
        let (conflict, pub_now) = (fx.scenario == ScenarioKind::Conflict, item.phase.is_published());
        let chk_src = |srcs: &[SourceRecord], cut: &str| -> Result<(), AppError> {
            if is_canon(fx, srcs, cut) { return Ok(()); }
            req(!srcs.is_empty() && srcs.len() <= 20, "來源清單缺漏。")?;
            for (i, s) in srcs.iter().enumerate() {
                req(s.case_id == cid && s.time.as_ref() <= cut && pre.all_sources.iter().any(|x| x.id == s.id && x == s), "來源案例、版本、時間或內容不符。")?;
                req(!srcs[..i].iter().any(|x| x.id == s.id), "來源重複或遺漏必要紀錄。")?;
            }
            for rid in &pre.req_source_ids { req(srcs.iter().any(|s| s.id.as_ref() == rid), "來源重複或遺漏必要紀錄。")?; } Ok(())
        };
        let chk_qs = |qs: &[QuestionItem], max_v: usize| -> Result<(), AppError> {
            if qs.is_empty() { return Ok(()); } req(qs.len() <= 2000, "疑點資料不完整。")?;
            for (i, q) in qs.iter().enumerate() { req(q.id == format!("{}-Q{}", cid, i + 1) && len_ok(&q.text, 12000) && ISO8601::has_non_blank(&q.text) && len_ok(&q.answer, 12000) && (1..=max_v).contains(&q.version), "疑點編號、稿版或內容不符。")?; } Ok(())
        };
        req(item.cutoff == if item.updated { "15:12" } else { fx.cutoff.as_ref() }, "資料截點不符。")?;
        let canon = is_canon(fx, &item.sources, &item.cutoff); if !canon { chk_src(&item.sources, &item.cutoff)?; }
        req(item.resolved == (!conflict || (!canon && item.sources.iter().any(|s| s.id == pre.s5_id))) && item.updated == (!canon && item.sources.iter().any(|s| s.id == pre.sup_id)), "查證紀錄與階段不符。")?;
        req(item.checks.len() <= 4 && Self::valid_checks(&item.checks) && len_ok(&item.draft, 65536) && item.versions.len() <= 200 && item.tasks.len() == fx.tasks.len(), "草稿、覆核或待辦數不符。")?;
        req(!pub_now || (!item.versions.is_empty() && item.checks.len() == 4 && item.draft == item.versions.last().unwrap().text), "目前稿件與上次發布不符。")?;
        req(item.phase != Phase::Prepare || (item.draft.is_empty() && item.versions.is_empty() && item.checks.is_empty() && !item.updated && !item.manual), "來源核對階段包含後續操作。")?;
        req((item.phase == Phase::Prepare || item.resolved) && (pub_now || !item.read), "排程或閱讀狀態不符。")?;
        chk_qs(&item.questions, item.versions.len())?;
        let mut prev_ms = 0i64;
        for (i, v) in item.versions.iter().enumerate() {
            let v_ms = ISO8601::parse_strict_ms(v.at.as_str()).filter(|&ms| i == 0 || prev_ms <= ms);
            req(v.number == i + 1 && len_ok(&v.text, 65536) && ISO8601::has_non_blank(&v.text) && v_ms.is_some() && v.role == OUT_ROLE && (v.cutoff == "15:00" || v.cutoff == "15:12") && v.cutoff.as_ref() <= item.cutoff.as_ref() && (i == 0 || item.versions[i - 1].cutoff.as_ref() <= v.cutoff.as_ref()), "確認稿版本、時間或截點順序不符。")?;
            prev_ms = v_ms.unwrap(); chk_src(&v.sources, &v.cutoff)?;
            req(v.sources.len() == v.references.len() && v.sources.iter().zip(&v.references).all(|(s, r)| s.id == *r && item.sources.iter().any(|x| x.id == s.id)) && (!conflict || v.sources.iter().any(|s| s.id == pre.s5_id)) && ((v.cutoff == "15:12") == v.sources.iter().any(|s| s.id == pre.sup_id)), "版本來源或截點不符。")?;
            chk_qs(&v.questions, i)?; if let Some(t) = v.timing { req(Self::valid_timing(t, prev_ms), "封存計時不符。")?; }
        }
        let mut any_td = false;
        if !(std::ptr::eq(item.tasks.as_ptr(), fx.tasks.as_ptr()) && item.tasks.len() == fx.tasks.len()) {
            for (i, t) in item.tasks.iter().enumerate() {
                if t.done { any_td = true; } let sp = &fx.tasks[i]; let ok_d = ISO8601::parse_strict_ms(&t.at).is_some() && ISO8601::has_non_blank(&t.result) && !item.versions.is_empty();
                req(t.id == sp.id && t.title == sp.title && t.owner == sp.owner && len_ok(&t.result, 12000) && if t.done { ok_d } else { t.at.is_empty() && t.result.is_empty() }, "待辦責任、結果或時間不符。")?;
            }
        }
        if matches!(item.phase, Phase::Tasks | Phase::Done) { req(item.read && item.questions.iter().all(|q| ISO8601::has_non_blank(&q.answer)) && ((item.phase == Phase::Done) == item.tasks.iter().all(|t| t.done)), "承接與實際執行狀態不符。")?; }
        req(!item.events.is_empty() && item.events.len() <= 10000 && item.events.as_slice()[0].label == INIT_LABEL, "操作紀錄缺漏。")?;
        let use_map = item.events.len() > 48 && (!item.versions.is_empty() || any_td || matches!(item.phase, Phase::Tasks | Phase::Done));
        let (mut at_map, mut has_acc): (HashMap<&str, HashSet<&str>>, bool) = (HashMap::new(), false);
        for e in item.events.iter() {
            let init = e.label == INIT_LABEL;
            req(ISO8601::is_valid_strict(e.at.as_str()) && (e.role == SYS_ROLE || pre.legacy_roles.contains(e.role.as_ref())) && len_ok(&e.label, 80) && (init || WL.contains(&e.label.as_ref()) || pub_ev(&e.label)) && len_ok(&e.detail, 65536), "操作紀錄內容不符。")?;
            if !init && e.label.starts_with("H3 確認承接 v") { has_acc = true; } if use_map { at_map.entry(e.label.as_ref()).or_default().insert(e.at.as_str()); }
        }
        let has_ev = |l: &str, at: Option<&str>| if use_map { at_map.get(l).is_some_and(|s| at.map_or(true, |a| s.contains(a))) } else { item.events.iter().any(|e| e.label == l && at.map_or(true, |a| e.at.as_str() == a)) };
        for v in &item.versions { req(has_ev(&format!("H2 覆核並發布 v{}", v.number), Some(v.at.as_str())), "確認稿與發布紀錄不符。")?; }
        if matches!(item.phase, Phase::Tasks | Phase::Done) { req(has_ev(&format!("H3 確認承接 v{}", item.versions.len()), None), "承接紀錄缺漏。")?; }
        if any_td { req(has_acc, "待辦已完成但缺少承接紀錄。")?; for t in item.tasks.iter().filter(|t| t.done) { req(has_ev("實際執行並回填", Some(&t.at)), "待辦完成紀錄缺漏。")?; } }
        if let Some(r) = item.handoff_timer { req(!pub_now && r.started_at >= 0 && r.active_ms >= 0 && r.segment_at.map_or(true, |s| s >= r.started_at && s <= now_ms) && r.started_at + r.active_ms <= now_ms, "未封存計時不符。")?; }
        let up = if canon { item.clone() } else { Self::upgrade_case(id, item.clone()) };
        if TimerLogic::running(&up) { TimerLogic::control(&up, "pause", now_ms) } else { Ok(up) }
    }
    pub fn valid_stored_case(id: CaseId, item: &CaseState) -> bool {
        if !crate::intake::valid(id, item) {return false;}
        let cid = id.as_str();
        if (item.phase == Phase::Prepare && (!item.draft.is_empty() || !item.versions.is_empty() || !item.checks.is_empty() || item.updated || item.manual)) || (item.phase != Phase::Prepare && !item.resolved)
            || (item.phase.is_published() && (item.versions.is_empty() || item.checks.len() != 4 || item.versions.last().is_none_or(|v| v.text != item.draft)))
            || (!item.phase.is_published() && (item.read || item.accepted_by.is_some() || item.accepted_at.is_some()))
            || (matches!(item.phase, Phase::Tasks | Phase::Done) && (!item.read || item.questions.iter().any(|q| q.answer.trim().is_empty())))
            || ((item.phase == Phase::Tasks && item.tasks.iter().all(|t| t.done)) || (item.phase == Phase::Done && !item.tasks.iter().all(|t| t.done)))
            || (item.tasks.iter().any(|t| t.done) && (item.phase == Phase::Prepare || item.versions.is_empty() || !item.events.iter().any(|e| e.label.starts_with("H3 確認承接 v"))))
            || !Self::valid_checks(&item.checks) || item.handoff_timer.is_some_and(|ht| item.phase.is_published() || ht.started_at < 0 || ht.active_ms < 0 || ht.segment_at.is_some_and(|s| s < ht.started_at + ht.active_ms))
            || !ISO8601::is_clock(&item.cutoff) || item.sources.is_empty() || item.events.is_empty() || !item.events.iter().all(|e| ISO8601::parse_any_ms(e.at.as_str()).is_some())
        { return false; }
        let ok_src = |s: &SourceRecord| s.case_id == cid && has_pfx(&s.id, cid);
        if item.sources.iter().enumerate().any(|(i, s)| !ok_src(s) || item.sources[..i].iter().any(|x| x.id == s.id)) { return false; }
        let mut prev_ms = 0i64;
        for (i, v) in item.versions.iter().enumerate() {
            let Some(v_ms) = ISO8601::parse_any_ms(v.at.as_str()) else { return false };
            if v.number != i + 1 || v.sources.is_empty() || !v.sources.iter().all(ok_src) || v.references.len() != v.sources.len() || !v.references.iter().zip(&v.sources).all(|(r, s)| *r == s.id) || v.cutoff.as_ref() > item.cutoff.as_ref() || (i > 0 && (prev_ms > v_ms || item.versions[i - 1].cutoff.as_ref() > v.cutoff.as_ref())) { return false; }
            if let Some(t) = v.timing { if !Self::valid_timing(t, v_ms) { return false; } } prev_ms = v_ms;
        }
        // 舊站寫入問答時只用 trim 判斷空白。讀回與還原必須接受當時可存的原文，不能套用新限制。
        if item.questions.iter().any(|q| q.text.trim().is_empty() || q.version < 1 || q.version > item.versions.len()) { return false; }
        !item.tasks.is_empty() && item.tasks.iter().all(|t| has_pfx(&t.id, cid)) && crate::clinical::validate_details(item)
            && crate::questions::valid(item)
    }
}
