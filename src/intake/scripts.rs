//! Synthetic teaching dialogue tied to the existing 13 cases. These lines are
//! explicitly scripted reconstructions, never attributed to a real speaker.
use super::{check_turn, Turn};
use crate::{AppError, CaseId, SourceRecord};

struct Script {
    ask: &'static str,
    reply: &'static str,
    changed_reply: &'static str,
    problem: &'static str,
    observation: &'static str,
    first_fact: &'static str,
    last_fact: &'static str,
    doctor: &'static str,
    handoff: &'static str,
}

// First and last facts are *written* segments. Their exact concatenation must
// equal the same bed's P2 field. Neither question is evidence of a symptom.
fn lines(id: CaseId) -> Script {
    use CaseId::*;
    match id {
        Demo01 => Script {
            ask: "中午之後還會咳、有痰嗎？休息的時候會喘嗎？",
            reply: "還是會咳，有一點白痰，休息時不會喘。",
            changed_reply: "還是會咳，有一點白痰，休息時會喘。",
            problem: "漏聽否定詞，將不會喘寫成會喘",
            observation: "胸部 X 光做完了，報告還沒回來。",
            first_fact: "午間仍咳嗽、有少量白痰，病人表示休息時沒有喘。",
            last_fact: "胸部 X 光已完成，報告尚未回傳。",
            doctor: "請問這班的影像檢查進度如何？",
            handoff: "護理紀錄顯示檢查做完了，報告還在等。",
        },
        Demo02 => Script {
            ask: "下午從床邊坐起來時怎麼樣？這一班有腹痛嗎？",
            reply: "坐起來有一點暈，坐穩就好了，肚子沒有痛。",
            changed_reply: "坐起來有一點暈，坐穩就好了，肚子有痛。",
            problem: "漏聽否定詞，腹痛描述相反",
            observation: "本班記下病人說沒有腹痛。",
            first_fact: "下午在床邊坐起時仍短暫頭暈，坐定後緩解；",
            last_fact: "病人表示本班沒有腹痛。",
            doctor: "班內待辦有沒有列出待回覆結果？還要追蹤什麼？",
            handoff: "清單沒列待回報結果，小夜班還要追蹤過敏欄核對。",
        },
        Demo03 => Script {
            ask: "跟上午比起來，下午上廁所的情況如何？",
            reply: "還是一直跑廁所，尿尿的時候還是會灼熱。",
            changed_reply: "已經不用一直跑廁所，尿尿的時候還是會灼熱。",
            problem: "頻尿持續的描述遭改寫",
            observation: "這班尿液已送驗，結果還沒收到。",
            first_fact: "相較上午，下午仍頻繁如廁並訴排尿灼熱；",
            last_fact: "本班尿液檢體已送驗，結果待回報。",
            doctor: "這班排定的檢體送出了嗎？",
            handoff: "護理紀錄寫已送出，檢驗結果還在等。",
        },
        Eval01 => Script {
            ask: "深吸氣時哪裡會痛？零到十分大約幾分？",
            reply: "深呼吸時右邊胸口會痛，差不多 3 分。",
            changed_reply: "深呼吸時左邊胸口會痛，差不多 3 分。",
            problem: "將右側聽成左側",
            observation: "坐著和我說話時，可以把整句說完。",
            first_fact: "右胸深呼吸時痛 3 分（0–10 分）；",
            last_fact: "坐著交談時可說完整句子。",
            doctor: "複查的胸部 X 光有正式報告了嗎？",
            handoff: "放射檢查紀錄寫已完成，正式報告還沒回來。",
        },
        Eval02 => Script {
            ask: "請看這張問題卡，咳嗽時痛在哪一邊？零到十分有幾分？",
            reply: "咳的時候左胸痛，大概 4 分。",
            changed_reply: "咳的時候左胸痛，大概 7 分。",
            problem: "痛分由 4 誤記為 7",
            observation: "病人坐起來後，可以繼續和我交談。",
            first_fact: "左胸咳嗽時痛 4 分（0–10 分）；",
            last_fact: "坐起後可與護理師持續交談。",
            doctor: "複查胸片的正式判讀簽發了嗎？",
            handoff: "胸片已拍完，正式報告還沒簽發。",
        },
        Eval03 => Script {
            ask: "午餐後哪裡不舒服？零到十分大約幾分？",
            reply: "上腹部悶悶痛痛的，差不多 2 分。",
            changed_reply: "上腹部悶悶痛痛的，差不多 8 分。",
            problem: "痛分由 2 誤記為 8",
            observation: "本班沒有查到嘔吐的紀錄。",
            first_fact: "午餐後上腹悶痛 2 分（0–10 分），",
            last_fact: "本班無嘔吐紀錄。",
            doctor: "內視鏡室收到胃鏡申請了嗎？",
            handoff: "已收件，暫排明天，報到時段還沒回覆。",
        },
        Eval04 => Script {
            ask: "下午上腹部的感覺如何？零到十分有幾分？中午吃了多少？",
            reply: "上腹部熱熱燒燒的，約 3 分，中午吃了半碗飯。",
            changed_reply: "上腹部熱熱燒燒的，約 3 分，中午吃了兩碗飯。",
            problem: "把半碗飯記成兩碗飯",
            observation: "這一班沒有嘔吐。",
            first_fact: "下午自述上腹灼熱 3 分（0–10 分），午餐約吃半碗飯；",
            last_fact: "本班未嘔吐。",
            doctor: "明天的胃鏡有確定報到時間嗎？",
            handoff: "內視鏡室已登記，正式時間仍要等通知。",
        },
        Eval05 => Script {
            ask: "這一班排便的次數和情況如何？下午覺得怎麼樣？",
            reply: "有一次稀便，到下午還是很累。",
            changed_reply: "有三次稀便，到下午還是很累。",
            problem: "把一次稀便記成三次",
            observation: "病人能自己喝水。",
            first_fact: "本班解稀便一次，下午仍感疲倦，",
            last_fact: "能自行飲水。",
            doctor: "血鉀複驗有數值了嗎？",
            handoff: "檢體已到檢驗科，複驗數值還沒回來。",
        },
        Eval06 => Script {
            ask: "下午兩條腿還有不舒服嗎？這一班有解便嗎？",
            reply: "兩條腿還是沒力，解了一次軟便。",
            changed_reply: "兩條腿已經有力，解了一次軟便。",
            problem: "把持續無力誤寫成已有力",
            observation: "這班看到病人可以自行喝水。",
            first_fact: "下午仍感雙腿無力，本班解軟便一次，",
            last_fact: "能自行飲水。",
            doctor: "追蹤血鉀的檢體送到了嗎？",
            handoff: "檢驗科已收件，報告還在等。",
        },
        Eval07 => Script {
            ask: "請用右手指一下溝通板上零到十分的選項，坐起來時切口有多痛？",
            reply: "在溝通板指認切口痛 3 分。",
            changed_reply: "在溝通板指認切口痛 8 分。",
            problem: "溝通板指認 3 分，轉錄誤記為 8 分",
            observation: "這班已吃半碗稀飯，我沒有看到嘔吐。",
            first_fact: "坐起時切口痛 3 分（0–10 分），",
            last_fact: "本班已進食半碗稀飯，未見嘔吐。",
            doctor: "腹部敷料評估和畫記進度如何？",
            handoff: "白班已完成評估及畫記，下一班複查結果還沒記錄。",
        },
        Eval08 => Script {
            ask: "翻身時傷口痛到幾分？零到十分選一個數字。下午吃了什麼？",
            reply: "翻身時切口痛 4 分，下午吃了幾口麵。",
            changed_reply: "翻身時切口痛 4 分，下午吃了幾口飯。",
            problem: "將麵條誤記成飯",
            observation: "病人沒有說噁心。",
            first_fact: "翻身時切口痛 4 分（0–10 分），下午進食少量麵條，",
            last_fact: "未訴噁心。",
            doctor: "右上腹的敷料還要複查嗎？",
            handoff: "這班已畫記滲液外緣，小夜班複查結果尚未登錄。",
        },
        Eval09 => Script {
            ask: "您希望怎麼知道這一班的尿量？",
            reply: "請護理師在床邊用華語跟我說。",
            changed_reply: "請護理師在床邊用臺語跟我說。",
            problem: "將華語誤記成臺語",
            observation: "我核對到下午兩點，已記錄喝水 550 mL、尿量 400 mL。",
            first_fact: "截至 14:00 已登錄飲水 550 mL、尿量 400 mL；",
            last_fact: "14:30 另有一杯尿尚未登錄。",
            doctor: "後來收的那杯尿有量過了嗎？",
            handoff: "14:30 收集的尿液還要讀量杯刻度。",
        },
        Eval10 => Script {
            ask: "尿量紀錄希望用什麼語言說明？",
            reply: "我想請會講臺語的人向我說明。",
            changed_reply: "我想請會講華語的人向我說明。",
            problem: "將臺語誤記成華語",
            observation: "下午兩點前已記錄喝水 600 mL、尿量 450 mL。",
            first_fact: "截至 14:00 已登錄飲水 600 mL、尿量 450 mL；",
            last_fact: "14:25 留存的一杯尿尚未計入。",
            doctor: "留存的尿液都已經量讀了嗎？",
            handoff: "14:25 留存的那杯還在等量讀。",
        },
    }
}

// These tokens only exist in the in-memory classroom script, so no identity
// value enters a form, the database, a diagnostic, an export or the model.
const NAME: &str = "{教學姓名甲}";
const NUMBER: &str = "{教學識別碼000}";
fn mask(text: &str, counter: &mut usize) -> String {
    *counter += text.matches(NAME).count() + text.matches(NUMBER).count();
    text.replace(NAME, "〔姓名已遮罩〕")
        .replace(NUMBER, "〔識別碼已遮罩〕")
}

pub(super) fn build(
    id: CaseId,
    p2: &SourceRecord,
    anchor: &SourceRecord,
    noisy: bool,
) -> Result<(Vec<Turn>, usize), AppError> {
    let s = lines(id);
    let balance = matches!(id, CaseId::Eval09 | CaseId::Eval10);
    let mut turns = Vec::new();
    let mut masked_count = 0;
    // Seconds mark the order of the *script*. They are not measurements.
    let mut add = |who: &str,
                   to: &str,
                   kind: &str,
                   text: &str,
                   source: &SourceRecord,
                   fact: &str,
                   err: Option<(&str, &str, &str)>| {
        let text = mask(text, &mut masked_count);
        let (heard_role, heard, reason) = if let Some((role, heard, reason)) = err.filter(|_| noisy)
        {
            (
                role.to_string(),
                if heard == "=" {
                    text.clone()
                } else {
                    mask(heard, &mut masked_count)
                },
                reason,
            )
        } else {
            (who.into(), text.clone(), "")
        };
        let codes = check_turn(who, &text, &heard_role, &heard);
        let (choice, issue) = if kind == "未獲答覆的提問" {
            ("exclude", "沒有回答，問題本身不能登錄成症狀或結果")
        } else if codes.is_empty() {
            ("accept", "")
        } else {
            ("correct", reason)
        };
        let n = turns.len() + 1;
        let minute = std::cmp::max(source.time.as_ref(), p2.time.as_ref());
        turns.push(Turn {
            n,
            at: format!("{minute}:{:02}", n * 6),
            role: who.into(),
            to: to.into(),
            kind: kind.into(),
            text,
            heard_role,
            heard,
            source: source.id.to_string(),
            version: source.version.to_string(),
            source_time: source.time.to_string(),
            issue: issue.into(),
            choice: choice.into(),
            selected: String::new(),
            fact: fact.into(),
        });
    };
    add(
        "護理師",
        "病人",
        "教學提問",
        &format!("{NAME}，{}", s.ask),
        p2,
        "",
        Some(("醫師", "=", "護理師的提問被標成醫師")),
    );
    add(
        "病人",
        "護理師",
        match id {
            CaseId::Eval07 => "溝通板指認，非口述",
            CaseId::Eval03 | CaseId::Eval10 => "教學回答，中文轉述",
            _ => "教學回答",
        },
        s.reply,
        p2,
        if balance { "" } else { s.first_fact },
        Some(("病人", s.changed_reply, s.problem)),
    );
    add(
        "護理師",
        "交班紀錄",
        "觀察與紀錄核對",
        s.observation,
        p2,
        if balance { s.first_fact } else { s.last_fact },
        Some(("護理師", "", "漏掉整句，請回查原始依據")),
    );
    if balance {
        let extra = if id == CaseId::Eval09 {
            "14:30 還有一杯尿，尚未登錄。"
        } else {
            "14:25 那杯尿尚未計入。"
        };
        add(
            "護理師",
            "交班紀錄",
            "觀察與紀錄核對",
            extra,
            p2,
            s.last_fact,
            None,
        );
    }
    add(
        "醫師",
        "護理師",
        "教學提問",
        &format!("{NUMBER}，{}", s.doctor),
        anchor,
        "",
        None,
    );
    add(
        "護理師",
        "醫師",
        "依書面資料回答",
        s.handoff,
        anchor,
        "",
        None,
    );
    add(
        "書面紀錄",
        "交班紀錄",
        "僅供查證，非口述",
        anchor.text.as_ref(),
        anchor,
        "",
        None,
    );
    if id == CaseId::Eval03 {
        add(
            "病人",
            "護理師",
            "未獲答覆的提問",
            "明天到底幾點到內視鏡室報到？",
            anchor,
            "",
            None,
        );
    }
    if turns
        .iter()
        .any(|t| t.choice == "correct" && t.issue.is_empty())
        || masked_count != 2
    {
        return Err(super::invalid());
    }
    Ok((turns, masked_count))
}
