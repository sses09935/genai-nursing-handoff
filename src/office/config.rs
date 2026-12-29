//! 系統設定。每一項的選項、說明和預設值都寫在這張表，畫面、檢查和稽核紀錄共用。
use super::audit::{self, Event};
use crate::{
    clinical::invalid,
    database::{self, Result},
    Role,
};
use rusqlite::Connection;
use std::collections::BTreeMap;

pub struct Spec {
    pub key: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    pub choices: &'static [(&'static str, &'static str)],
    pub default: &'static str,
}
const ON_OFF: &[(&str, &str)] = &[("on", "開啟"), ("off", "關閉")];

pub const SPECS: [Spec; 9] = [
    Spec {
        key: "idle",
        group: "登入與登出",
        label: "多久沒有動作就自動登出",
        help: "登出前已經存檔的稿不受影響。計時中的床位會先暫停。登入滿 8 小時一定會登出。",
        choices: &[("15", "15 分鐘"), ("30", "30 分鐘"), ("60", "60 分鐘"), ("0", "不自動登出")],
        default: "60",
    },
    Spec {
        key: "lock-fails",
        group: "登入與登出",
        label: "連續打錯幾次密碼就鎖住帳號",
        help: "只鎖打錯的那一個帳號，已經登入的人不受影響。",
        choices: &[("3", "3 次"), ("5", "5 次"), ("10", "10 次"), ("0", "不鎖")],
        default: "5",
    },
    Spec {
        key: "lock-minutes",
        group: "登入與登出",
        label: "鎖住多久",
        help: "時間到會自動解開。教學管理者也可以在帳號頁提早解除。",
        choices: &[("15", "15 分鐘"), ("30", "30 分鐘"), ("60", "60 分鐘")],
        default: "15",
    },
    Spec {
        key: "show-demo",
        group: "登入與登出",
        label: "登入頁顯示教學帳密",
        help: "這套系統用固定的教學帳密。關閉後，登入頁不再列出帳號密碼和一鍵填入。",
        choices: ON_OFF,
        default: "on",
    },
    Spec {
        key: "model-scope",
        group: "起草",
        label: "B 本機模型開放給哪些床",
        help: "未開放模型的床位可以自行撰寫，固定範本未停用時也可使用。發現錯誤要停用時，請到「版本治理」登錄，不要只在這裡關閉。",
        choices: &[("all", "全部 13 床"), ("eval", "只有 10 床評估案例"), ("off", "都不開放")],
        default: "all",
    },
    Spec {
        key: "accept-minutes",
        group: "交班提醒",
        label: "發布後多久沒有人承接，就列入需要處理",
        help: "只影響後台的提醒，不會自動通知，也不會代替接班者承接。",
        choices: &[("15", "15 分鐘"), ("30", "30 分鐘"), ("60", "60 分鐘"), ("0", "不提醒")],
        default: "30",
    },
    Spec {
        key: "backup-daily",
        group: "備份",
        label: "每天自動備份一次",
        help: "工作站開著的時候才會備份，存在資料夾裡的「備份」。",
        choices: ON_OFF,
        default: "on",
    },
    Spec {
        key: "backup-keep",
        group: "備份",
        label: "自動備份保留幾份",
        help: "超過時刪除最舊的自動備份。自己按的備份不會自動刪除。",
        choices: &[("7", "7 份"), ("14", "14 份"), ("30", "30 份")],
        default: "14",
    },
    Spec {
        key: "front-open",
        group: "維護",
        label: "前台開放使用",
        help: "關閉後，前台三個角色會登出，也不能再登入，登入頁會請大家改用停機備援交班單。後台照常使用。",
        choices: &[("on", "開放"), ("off", "暫停使用")],
        default: "on",
    },
];
/// 和建議值不同時要提醒的項目。都是為了安全或能不能復原，不是喜好。
pub fn advice(cfg: &Config) -> Vec<&'static str> {
    [("idle", "0", "不會自動登出"), ("lock-fails", "0", "打錯密碼不鎖帳號"), ("backup-daily", "off", "沒有每天自動備份")]
        .into_iter()
        .filter(|(key, bad, _)| cfg.get(key) == *bad)
        .map(|(.., text)| text)
        .collect()
}

fn name(key: &str) -> String {
    format!("office/{key}")
}

/// 目前生效的設定。沒存過或存的值不在選項裡，就用預設值。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config(BTreeMap<&'static str, String>);
impl Default for Config {
    fn default() -> Self {
        Self(SPECS.iter().map(|s| (s.key, s.default.to_owned())).collect())
    }
}
impl Config {
    pub fn load(db: &Connection) -> Result<Self> {
        let mut out = Self::default();
        for spec in &SPECS {
            if let Some(v) = database::setting(db, &name(spec.key))?.filter(|v| spec.choices.iter().any(|(k, _)| k == v)) {
                out.0.insert(spec.key, v);
            }
        }
        Ok(out)
    }
    pub fn get(&self, key: &str) -> &str {
        self.0.get(key).map_or("", String::as_str)
    }
    fn number(&self, key: &str) -> i64 {
        self.get(key).parse().unwrap_or(0)
    }
    pub fn idle_ms(&self) -> i64 {
        self.number("idle") * 60_000
    }
    pub fn lock_fails(&self) -> i64 {
        self.number("lock-fails")
    }
    pub fn lock_minutes(&self) -> i64 {
        self.number("lock-minutes")
    }
    pub fn accept_ms(&self) -> i64 {
        self.number("accept-minutes") * 60_000
    }
    pub fn backup_keep(&self) -> usize {
        self.number("backup-keep") as usize
    }
    pub fn on(&self, key: &str) -> bool {
        self.get(key) == "on"
    }
    /// 這一床能不能用本機模型起草。
    pub fn model_open(&self, id: crate::CaseId) -> bool {
        match self.get("model-scope") {
            "off" => false,
            "eval" => id.is_eval(),
            _ => true,
        }
    }
}
fn shown(spec: &Spec, value: &str) -> &'static str {
    spec.choices.iter().find(|(k, _)| *k == value).map_or("", |(_, label)| label)
}

/// 改了哪幾項、從什麼改成什麼。存完以後給人看。
pub fn changed(before: &Config, after: &Config) -> String {
    SPECS
        .iter()
        .filter(|s| before.get(s.key) != after.get(s.key))
        .map(|s| format!("{}　{} 改成 {}", s.label, shown(s, before.get(s.key)), shown(s, after.get(s.key))))
        .collect::<Vec<_>>()
        .join("；")
}

/// 畫面上每一項打開時的值，跟著表單一起送回來。
pub const SHOWN: &str = "was.";

/// 存一整頁的設定。只有真的改過的項目會寫入，每一項各留一筆改前改後。
/// 一次會送出整頁，所以要和打開時的值比。沒動過的項目不能把別人剛改好的蓋回去。
/// 帶了一部分打開時的值，卻少了要改的那一項，就分不出是不是舊頁面，整份不存。
pub fn save(db: &Connection, form: &[(String, String)], by: Role, session: &str) -> Result<usize> {
    let now = Config::load(db)?;
    let paired = form.iter().any(|(k, _)| k.starts_with(SHOWN));
    let mut changed = 0;
    for spec in &SPECS {
        let mut given = form.iter().filter(|(k, _)| k == spec.key).map(|(_, v)| v.as_str());
        let Some(value) = given.next() else { continue };
        if given.next().is_some() || !spec.choices.iter().any(|(k, _)| *k == value) {
            return Err(invalid(format!("「{}」請從清單選一個。", spec.label)));
        }
        let was = form.iter().find(|(k, _)| k.strip_prefix(SHOWN) == Some(spec.key)).map(|(_, v)| v.as_str());
        if now.get(spec.key) == value || was == Some(value) {
            continue;
        }
        if paired && was.is_none() {
            return Err(invalid("表單少了打開頁面時的設定，沒有存。請重新整理頁面再改一次。"));
        }
        if was.is_some_and(|was| was != now.get(spec.key)) {
            return Err(invalid(format!("「{}」剛剛有人改成{}，還沒有存。請看過目前的設定再改一次。", spec.label, shown(spec, now.get(spec.key)))));
        }
        database::save_setting(db, &name(spec.key), value)?;
        let detail = format!("{}　改前 {}，改後 {}", spec.label, shown(spec, now.get(spec.key)), shown(spec, value));
        audit::append(
            db,
            &Event { kind: "config", action: "變更設定", actor: Some(by), session, target: spec.key, detail: &detail, ..Default::default() },
        )?;
        changed += 1;
    }
    Ok(changed)
}
