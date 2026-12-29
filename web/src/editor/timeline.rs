//! An edit checkpoint is the five text fields only. Signatures, approval
//! flags, publication records and review comments never enter the undo stack.
use serde_json::{json, Value};

pub(super) type Fields = [String; 5];
pub(super) const LIMIT: usize = 20;
const TEXT_BUDGET: usize = 512 * 1024;
const WIRE_BUDGET: usize = 1024 * 1024;
const GROUP_MS: i64 = 1_200;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Kind {
    Open,
    Type,
    Source,
    Buffer,
    Clear,
    Restore,
}

impl Kind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Open => "開啟草稿",
            Self::Type => "修改欄位",
            Self::Source => "加入來源",
            Self::Buffer => "載入暫存",
            Self::Clear => "清空草稿",
            Self::Restore => "選回舊稿",
        }
    }
    fn parse(raw: &str) -> Option<Self> {
        [
            Self::Open,
            Self::Type,
            Self::Source,
            Self::Buffer,
            Self::Clear,
            Self::Restore,
        ]
        .into_iter()
        .find(|kind| kind.label() == raw)
    }
}

#[derive(Debug)]
pub(super) struct Entry {
    pub(super) fields: Fields,
    pub(super) at: i64,
    pub(super) kind: Kind,
}

#[derive(Debug)]
pub(super) struct Timeline {
    versions: Vec<Entry>,
    cursor: usize,
    group: Option<usize>,
}

fn one_field(a: &Fields, b: &Fields) -> Option<usize> {
    let mut changed = (0..5).filter(|&i| a[i] != b[i]);
    let index = changed.next()?;
    changed.next().is_none().then_some(index)
}

/// Merge short consecutive text edits, never a wholesale replacement.
fn small_delta(a: &str, b: &str) -> bool {
    let prefix = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    let left = &a.as_bytes()[prefix..];
    let right = &b.as_bytes()[prefix..];
    let suffix = left
        .iter()
        .rev()
        .zip(right.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    left.len().max(right.len()) - suffix <= 12
}

pub(super) fn fields_from(raw: &Value) -> Option<Fields> {
    let arr = raw.as_array()?;
    if arr.len() != 5 || !arr.iter().all(Value::is_string) {
        return None;
    }
    let items = std::array::from_fn(|i| arr[i].as_str().unwrap_or_default().to_owned());
    Some(items)
}

impl Timeline {
    pub(super) fn new(fields: Fields, at: i64) -> Self {
        Self {
            versions: vec![Entry {
                fields,
                at,
                kind: Kind::Open,
            }],
            cursor: 0,
            group: None,
        }
    }
    pub(super) fn pos(&self) -> usize {
        self.cursor
    }
    pub(super) fn entries(&self) -> &[Entry] {
        &self.versions
    }
    pub(super) fn current(&self) -> &Fields {
        &self.versions[self.cursor].fields
    }
    pub(super) fn can_undo(&self) -> bool {
        self.cursor != 0
    }
    pub(super) fn can_redo(&self) -> bool {
        self.cursor + 1 < self.versions.len()
    }
    pub(super) fn can_clear(&self) -> bool {
        self.current().iter().any(|s| !s.is_empty())
    }
    pub(super) fn can_restore(&self, i: usize) -> bool {
        self.versions
            .get(i)
            .is_some_and(|e| &e.fields != self.current())
    }
    pub(super) fn amend(&mut self, fields: Fields) {
        self.versions[self.cursor].fields = fields;
    }
    pub(super) fn end_group(&mut self) {
        self.group = None;
    }
    fn cost(&self) -> usize {
        self.versions
            .iter()
            .flat_map(|x| &x.fields)
            .map(String::len)
            .sum()
    }

    pub(super) fn record(&mut self, fields: Fields, at: i64, kind: Kind) {
        if &fields == self.current() {
            return;
        }
        let changed = one_field(self.current(), &fields);
        let last = &self.versions[self.cursor];
        let incremental =
            changed.filter(|&i| kind == Kind::Type && small_delta(&last.fields[i], &fields[i]));
        let merge = incremental.is_some()
            && incremental == self.group
            && last.kind == Kind::Type
            && (0..=GROUP_MS).contains(&at.saturating_sub(last.at))
            && !self.can_redo();
        let entry = Entry { fields, at, kind };
        self.versions.truncate(self.cursor + 1);
        if merge {
            if self.cursor > 0 && self.versions[self.cursor - 1].fields == entry.fields {
                self.versions.pop();
                self.cursor -= 1;
                self.end_group();
                return;
            }
            self.versions[self.cursor] = entry;
        } else {
            self.versions.push(entry);
            self.cursor += 1;
        }
        self.group = incremental;
        // Keep one step available even for an unusually long paste. If that
        // pair cannot fit sessionStorage it stays only in the current tab.
        while self.versions.len() > LIMIT || self.versions.len() > 2 && self.cost() > TEXT_BUDGET {
            self.versions.remove(0);
            self.cursor -= 1;
        }
    }

    pub(super) fn navigate(
        &mut self,
        command: &str,
        version: Option<usize>,
        at: i64,
    ) -> Option<Fields> {
        match command {
            "undo" if self.can_undo() => self.cursor -= 1,
            "redo" if self.can_redo() => self.cursor += 1,
            "confirm-clear" if self.can_clear() => self.record(Fields::default(), at, Kind::Clear),
            "restore" => {
                let i = version.filter(|&i| self.can_restore(i))?;
                let selected = self.versions[i].fields.clone();
                self.record(selected, at, Kind::Restore);
            }
            _ => return None,
        }
        self.end_group();
        Some(self.current().clone())
    }

    pub(super) fn encode(&self, scope: &str, revision: i64) -> Option<String> {
        if self.cost() > TEXT_BUDGET {
            return None;
        }
        let entries: Vec<_> = self
            .entries()
            .iter()
            .map(|v| json!([v.at, v.kind.label(), v.fields]))
            .collect();
        let text = json!({
            "schema":1,
            "scope":scope,
            "revision":revision,
            "position":self.cursor,
            "entries":entries
        })
        .to_string();
        (text.len() <= WIRE_BUDGET).then_some(text)
    }
    pub(super) fn restore(raw: &str, scope: &str, revision: i64, fields: &Fields) -> Option<Self> {
        if raw.len() > WIRE_BUDGET || scope.is_empty() {
            return None;
        }
        let v: Value = serde_json::from_str(raw).ok()?;
        // 計時、回覆疑點也會換修訂號。稿件的字相同就能接著用，字不同由最後一行擋下。
        if v["schema"] != 1 || v["scope"] != scope || v["revision"].as_i64()? > revision {
            return None;
        }
        let cursor = usize::try_from(v["position"].as_u64()?).ok()?;
        let arr = v["entries"].as_array()?;
        if arr.len() > LIMIT || cursor >= arr.len() {
            return None;
        }
        let versions = arr
            .iter()
            .map(|row| {
                if row.as_array()?.len() != 3 {
                    return None;
                }
                let at = row[0].as_i64()?;
                if !(0..=8_640_000_000_000_000).contains(&at) {
                    return None;
                }
                let kind = Kind::parse(row[1].as_str()?)?;
                let fields = fields_from(&row[2])?;
                Some(Entry { fields, at, kind })
            })
            .collect::<Option<Vec<_>>>()?;
        let t = Self {
            versions,
            cursor,
            group: None,
        };
        (t.current() == fields && t.cost() <= TEXT_BUDGET).then_some(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(r: &str) -> Fields {
        ["11 床", "無", "已查", "量測", r].map(str::to_owned)
    }

    #[test]
    fn clear_replaces_only_draft_text_and_can_be_undone() {
        let f = sample("核對［EVAL-01-S3・v1.0］");
        let mut t = Timeline::new(f.clone(), 1);
        assert_eq!(t.navigate("clear", None, 2), None);
        assert_eq!(
            t.navigate("confirm-clear", None, 3),
            Some(Fields::default())
        );
        assert!(!t.can_clear());
        assert_eq!(t.navigate("confirm-clear", None, 4), None);
        assert_eq!(t.navigate("undo", None, 5), Some(f));
        assert_eq!(t.navigate("redo", None, 6), Some(Fields::default()));
        assert_eq!(t.navigate("redo", None, 7), None);
    }

    #[test]
    fn groups_typing_in_one_field_but_keeps_source_insert_and_distinct_paste() {
        let mut t = Timeline::new(sample(""), 1);
        for (i, s) in ["已", "已核", "已核對"].iter().enumerate() {
            t.record(sample(s), i as i64 + 2, Kind::Type);
        }
        assert_eq!(t.entries().len(), 2);
        t.record(sample("已核對"), 8, Kind::Type);
        t.record(sample("已核對［來源］"), 9, Kind::Source);
        t.record(sample("已核對［來源］\n請接班者回讀交辦"), 12, Kind::Type);
        assert_eq!(t.navigate("undo", None, 16), Some(sample("已核對［來源］")));
        assert_eq!(t.navigate("undo", None, 17), Some(sample("已核對")));
        assert_eq!(t.navigate("undo", None, 19), Some(sample("")));
    }

    #[test]
    fn field_change_pause_and_return_to_original_are_distinct() {
        let mut t = Timeline::new(sample("A"), 0);
        t.record(sample("AB"), 100, Kind::Type);
        t.record(sample("A"), 420, Kind::Type);
        assert_eq!(t.entries().len(), 1);
        t.record(sample("AB"), 1000, Kind::Type);
        t.record(sample("ABC"), 3500, Kind::Type);
        let mut f = sample("ABC");
        f[0].push('床');
        t.record(f.clone(), 3800, Kind::Type);
        assert_eq!(t.entries().len(), 4);
        t.navigate("undo", None, 3900);
        t.record(sample("X"), 4000, Kind::Type);
        assert!(!t.can_redo());
        assert_ne!(t.current(), &f);
    }

    #[test]
    fn selecting_prior_version_is_itself_reversible() {
        let mut t = Timeline::new(sample("一"), 1);
        t.record(sample("二"), 2, Kind::Buffer);
        t.record(sample("三"), 3, Kind::Source);
        for ix in [None, Some(2), Some(99)] {
            assert!(t.navigate("restore", ix, 4).is_none())
        }
        assert_eq!(t.navigate("restore", Some(0), 5), Some(sample("一")));
        assert_eq!(t.navigate("undo", None, 6), Some(sample("三")));
        assert_eq!(t.navigate("redo", None, 7), Some(sample("一")));
    }

    #[test]
    fn session_restore_checks_bed_user_round_revision_reset_and_real_values() {
        let scope = "outgoing.User.01.round1.epoch1";
        let mut t = Timeline::new(sample("A"), 0);
        t.record(sample("B"), 1, Kind::Source);
        t.record(sample("C"), 2, Kind::Source);
        t.navigate("undo", None, 3);
        let saved = t.encode(scope, 42).unwrap();
        let loaded = Timeline::restore(&saved, scope, 42, &sample("B")).unwrap();
        assert_eq!(loaded.pos(), 1);
        assert!(loaded.can_redo() && loaded.can_undo());
        for bad in [
            "incoming.User.01.round1.epoch1",
            "outgoing.User.02.round1.epoch1",
            "outgoing.User.01.round2.epoch1",
            "outgoing.User.01.round1.epoch2",
            "outgoing.Other.01.round1.epoch1",
        ] {
            assert!(Timeline::restore(&saved, bad, 42, &sample("B")).is_none());
        }
        assert!(Timeline::restore(&saved, scope, 43, &sample("B")).is_some());
        assert!(Timeline::restore(&saved, scope, 41, &sample("B")).is_none());
        assert!(Timeline::restore(&saved, scope, 43, &sample("C")).is_none());
    }

    #[test]
    fn corrupt_or_overlarge_storage_is_not_accepted() {
        let t = Timeline::new(sample("測試"), 1);
        let text = t.encode("scope", 1).unwrap();
        for bad in [
            "",
            "{}",
            &text.replace("測試", "另一床"),
            &text.replace("\"position\":0", "\"position\":99"),
            &text.replace("\"測試\"", "null"),
        ] {
            assert!(Timeline::restore(bad, "scope", 1, &sample("測試")).is_none());
        }
        let mut t = Timeline::new(sample("開啟"), 1);
        for i in 1..=(LIMIT + 25) {
            t.record(sample(&i.to_string()), i as i64, Kind::Source);
        }
        assert_eq!(t.entries().len(), LIMIT);
        assert_eq!(t.pos(), LIMIT - 1);
        t.record(sample(&"a".repeat(TEXT_BUDGET + 1)), 20000, Kind::Buffer);
        assert!(t.encode("scope", 6).is_none());
        assert!(t.can_undo());
    }
}
