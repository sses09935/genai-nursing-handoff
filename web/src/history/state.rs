//! 只記錄不可逆的事件識別字與批次順序，絕不保存紀錄內文或人名。
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default)]
pub(super) struct Mask {
    groups: Vec<Vec<String>>,
    keys: BTreeSet<String>,
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
impl Mask {
    pub(super) fn load(input: &str, existing: &BTreeSet<String>) -> Self {
        let mut result = Self::default();
        if input.len() > 4 * 1024 * 1024 {
            return result;
        }
        if let Ok(groups) = serde_json::from_str::<Vec<Vec<String>>>(input) {
            for group in groups {
                result.hide(group.into_iter().filter(|x| existing.contains(x)));
            }
        }
        result
    }
    pub(super) fn hide(&mut self, ids: impl IntoIterator<Item = String>) -> usize {
        let added: Vec<_> = ids
            .into_iter()
            .filter(|id| valid_id(id) && self.keys.insert(id.clone()))
            .collect();
        let count = added.len();
        if count > 0 {
            self.groups.push(added)
        }
        count
    }
    pub(super) fn undo(&mut self) -> usize {
        let Some(last) = self.groups.pop() else {
            return 0;
        };
        for key in &last {
            self.keys.remove(key);
        }
        last.len()
    }
    pub(super) fn count(&self) -> usize {
        self.keys.len()
    }
    pub(super) fn visible(&self, id: &str, bed: &str, filter: &str) -> bool {
        !self.keys.contains(id) && (filter == "all" || bed == filter)
    }
    pub(super) fn serialize(&self) -> String {
        serde_json::to_string(&self.groups).unwrap_or_default()
    }
    pub(super) fn last_size(&self) -> usize {
        self.groups.last().map_or(0, Vec::len)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn id(n: u32) -> String {
        format!("{n:032x}")
    }
    #[test]
    fn undo_by_batch_never_hides_new_events() {
        let mut m = Mask::default();
        assert_eq!(m.hide([id(1), id(2), id(1)]), 2);
        assert!(!m.visible(&id(2), "A", "all"));
        assert_eq!(m.hide([id(1), id(3)]), 1);
        assert_eq!(m.count(), 3);
        assert!(m.visible(&id(4), "A", "A"));
        assert!(!m.visible(&id(4), "B", "A"));
        assert_eq!(m.undo(), 1);
        assert!(m.visible(&id(3), "B", "all"));
        assert!(!m.visible(&id(2), "A", "A"));
        assert_eq!(m.undo(), 2);
        assert_eq!(m.undo(), 0);
    }
    #[test]
    fn restore_only_markers_still_in_this_list() {
        let mut m = Mask::default();
        m.hide([id(10)]);
        m.hide([id(11), id(12)]);
        let rows = [id(10), id(12), id(15)].into_iter().collect();
        let mut r = Mask::load(&m.serialize(), &rows);
        assert_eq!(r.count(), 2);
        assert_eq!(r.last_size(), 1);
        assert_eq!(r.undo(), 1);
        assert!(r.visible(&id(15), "A", "all"));
        assert!(!r.visible(&id(10), "B", "B"));
        assert!(r.visible(&id(12), "B", "all"));
        assert_eq!(r.undo(), 1);
    }
    #[test]
    fn malformed_cache_never_hides_the_record() {
        let mut m = Mask::load("invalid", &[id(1)].into_iter().collect());
        assert!(m.visible(&id(1), "A", "all"));
        assert_eq!(m.hide(["../../".into(), String::new()]), 0);
        assert_eq!(m.serialize(), "[]");
        assert_eq!(m.last_size(), 0);
    }
}
