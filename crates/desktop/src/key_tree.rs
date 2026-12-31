//! Virtual list projection of complete Redis keys. Rows reference the original
//! bytes, including empty segments and non-UTF-8 key names.
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    Tree,
    Flat,
}

#[derive(Clone, Debug)]
pub struct Row {
    index: usize,
    pub depth: usize,
    segment: Range<usize>,
    // A folder always has at least one loaded descendant. Zero denotes a key.
    pub count: usize,
    pub open: bool,
    descendants_open: bool,
}

#[derive(Default)]
pub struct Browser {
    keys: Vec<Vec<u8>>,
    kinds: HashMap<Vec<u8>, String>,
    rows: Vec<Row>,
    pub visible: Range<usize>,
    pub stats: HashMap<Vec<u8>, (desk_redis_client::KeyStats, std::time::Instant)>,
    layout: Layout,
    descending: bool,
    // Only store user overrides. Prefixes include the trailing colon.
    expand_all: bool,
    toggled: HashSet<Vec<u8>>,
    subtrees: HashMap<Vec<u8>, bool>,
}

impl Browser {
    pub fn missing_stats(&self) -> Vec<Vec<u8>> {
        self.rows
            .get(self.visible.clone())
            .unwrap_or_default()
            .iter()
            .filter(|row| row.count == 0)
            .map(|row| self.key(row))
            .filter(|k| {
                k.len() <= 4096
                    && self
                        .stats
                        .get(*k)
                        .is_none_or(|(_, at)| at.elapsed().as_secs() >= 30)
            })
            .take(64)
            .map(<[u8]>::to_vec)
            .collect()
    }
    pub fn keys(&self) -> &[Vec<u8>] {
        &self.keys
    }
    pub fn members(&self, row: &Row) -> &[Vec<u8>] {
        &self.keys[row.index..row.index + row.count.max(1)]
    }
    pub fn len(&self) -> usize {
        self.keys.len()
    }
    pub fn layout(&self) -> Layout {
        self.layout
    }
    pub fn descending(&self) -> bool {
        self.descending
    }
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }
    pub fn key(&self, row: &Row) -> &[u8] {
        &self.keys[row.index]
    }
    pub fn label(&self, row: &Row) -> &[u8] {
        &self.key(row)[row.segment.clone()]
    }
    pub fn prefix(&self, row: &Row) -> &[u8] {
        debug_assert!(row.count > 0);
        &self.key(row)[..=row.segment.end]
    }
    pub fn kind(&self, key: &[u8]) -> &str {
        self.kinds.get(key).map(String::as_str).unwrap_or("")
    }
    pub fn set_kind(&mut self, key: &[u8], kind: &str) {
        if let Some(old) = self.kinds.get_mut(key) {
            kind.clone_into(old);
        }
    }

    pub fn remove(&mut self, key: &[u8]) {
        if let Ok(index) = self.keys.binary_search_by(|k| k.as_slice().cmp(key)) {
            self.stats.remove(key);
            self.kinds.remove(key);
            self.keys.remove(index);
            self.rebuild();
        }
    }

    // An inactive DB only needs the layout and folder expansion preferences.
    pub fn release_results(&mut self) {
        self.stats = HashMap::new();
        self.visible = 0..0;
        self.keys = Vec::new();
        self.kinds = HashMap::new();
        self.rows = Vec::new();
    }

    pub fn clear(&mut self, reset_folders: bool) {
        self.stats.clear();
        self.visible = 0..0;
        self.keys.clear();
        self.kinds.clear();
        self.rows.clear();
        if reset_folders {
            self.toggled.clear();
            self.subtrees.clear();
            self.expand_all = false;
        }
    }

    pub fn extend(&mut self, keys: Vec<Vec<u8>>, mut types: HashMap<Vec<u8>, String>) {
        let mut added = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(old) = self.kinds.get_mut(&key) {
                if let Some(kind) = types.remove(&key) {
                    *old = kind;
                }
            } else {
                let kind = types.remove(&key).unwrap_or_default();
                self.kinds.insert(key.clone(), kind);
                added.push(key);
            }
        }
        if added.is_empty() {
            return;
        }

        // SCAN returns unordered batches. Merge the new run into the sorted
        // prefix from the back without reallocating or cloning old key bytes.
        added.sort_unstable();
        let mut prior = self.keys.len();
        self.keys.resize_with(prior + added.len(), Vec::new);
        while let Some(last) = added.last() {
            let dest = prior + added.len() - 1;
            if prior > 0 && self.keys[prior - 1] > *last {
                prior -= 1;
                self.keys.swap(prior, dest);
            } else {
                self.keys[dest] = added.pop().unwrap();
            }
        }
        self.rebuild();
    }

    pub fn set_layout(&mut self, layout: Layout) {
        if self.layout != layout {
            self.layout = layout;
            self.rebuild();
        }
    }
    pub fn reverse(&mut self) {
        self.descending = !self.descending;
        self.rebuild();
    }
    /// Reveal only the ancestors of a loaded key, preserving subtree overrides.
    /// Bound the total cost of storing prefix overrides for pathological keys.
    pub fn reveal(&mut self, key: &[u8]) -> Result<usize, &'static str> {
        use desk_core::i18n::tr;
        let index = self
            .keys
            .binary_search_by(|k| k.as_slice().cmp(key))
            .map_err(|_| tr("当前列表未加载此 Key，请检查筛选条件或加载更多"))?;
        if self.layout == Layout::Flat {
            return Ok(if self.descending {
                self.keys.len() - 1 - index
            } else {
                index
            });
        }
        let mut inherited = self.expand_all;
        let mut changes = Vec::new();
        let mut budget = 1024usize * 1024;
        for (i, _) in key.iter().enumerate().filter(|(_, b)| **b == b':') {
            let prefix = &key[..=i];
            budget = budget
                .checked_sub(prefix.len())
                .ok_or_else(|| tr("路径过长，请使用平铺模式定位"))?;
            inherited = self.subtrees.get(prefix).copied().unwrap_or(inherited);
            if inherited == self.toggled.contains(prefix) {
                changes.push(prefix);
            }
        }
        if !changes.is_empty() {
            for prefix in changes {
                if !self.toggled.remove(prefix) {
                    self.toggled.insert(prefix.to_vec());
                }
            }
            self.rebuild();
        }
        self.rows
            .iter()
            .position(|r| r.index == index && r.count == 0)
            .ok_or_else(|| tr("当前列表未加载此 Key，请检查筛选条件或加载更多"))
    }

    pub fn toggle(&mut self, prefix: &[u8]) {
        if !self.toggled.remove(prefix) {
            self.toggled.insert(prefix.to_vec());
        }
        self.rebuild();
    }
    pub fn expand(&mut self, open: bool) {
        self.toggled.clear();
        self.subtrees.clear();
        self.expand_all = open;
        self.rebuild();
    }

    pub fn expand_under(&mut self, prefix: &[u8], open: bool) {
        // One override covers hidden folders as well as future SCAN batches.
        self.toggled.retain(|p| !p.starts_with(prefix));
        self.subtrees.retain(|p, _| !p.starts_with(prefix));
        self.subtrees.insert(prefix.to_vec(), open);
        self.rebuild();
    }
    fn rebuild(&mut self) {
        self.rows.clear();
        if self.layout == Layout::Flat {
            self.rows
                .extend(self.keys.iter().enumerate().map(|(index, k)| Row {
                    index,
                    depth: 0,
                    segment: 0..k.len(),
                    count: 0,
                    open: false,
                    descendants_open: false,
                }));
            if self.descending {
                self.rows.reverse();
            }
            return;
        }
        // Iterate instead of recursing on untrusted, arbitrarily deep Redis names.
        let mut stack = Vec::new();
        self.push_level(&mut stack, 0..self.keys.len(), 0, 0, self.expand_all);
        while let Some(row) = stack.pop() {
            if row.open {
                self.push_level(
                    &mut stack,
                    row.index..row.index + row.count,
                    row.segment.end + 1,
                    row.depth + 1,
                    row.descendants_open,
                );
            }
            self.rows.push(row);
        }
    }

    fn push_level(
        &self,
        stack: &mut Vec<Row>,
        range: Range<usize>,
        start: usize,
        depth: usize,
        inherited: bool,
    ) {
        let base = stack.len();
        let mut i = range.start;
        while i < range.end {
            let key = &self.keys[i];
            let Some(colon) = key[start..]
                .iter()
                .position(|&b| b == b':')
                .map(|n| start + n)
            else {
                stack.push(Row {
                    index: i,
                    depth,
                    segment: start..key.len(),
                    count: 0,
                    open: false,
                    descendants_open: false,
                });
                i += 1;
                continue;
            };
            // In byte order every key under this prefix lies in one contiguous run.
            let segment = &key[start..=colon];
            // Skip large collapsed subtrees in logarithmic time; keep the
            // common single-child case cheap.
            let mut end = i + 1;
            if end < range.end && self.keys[end][start..].starts_with(segment) {
                end += self.keys[end..range.end]
                    .partition_point(|other| other[start..].starts_with(segment));
            }
            let descendants_open = if self.subtrees.is_empty() {
                inherited
            } else {
                self.subtrees
                    .get(&key[..=colon])
                    .copied()
                    .unwrap_or(inherited)
            };
            let open = descendants_open
                ^ (!self.toggled.is_empty() && self.toggled.contains(&key[..=colon]));
            stack.push(Row {
                index: i,
                depth,
                segment: start..colon,
                count: end - i,
                open,
                descendants_open,
            });
            i = end;
        }
        // The stack pops folders first, then leaves, both in the chosen name order.
        stack[base..].sort_unstable_by(|a, b| {
            (a.count > 0).cmp(&(b.count > 0)).then_with(|| {
                let order = self.label(a).cmp(self.label(b));
                if self.descending {
                    order
                } else {
                    order.reverse()
                }
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(b: &mut Browser, names: &[&str]) {
        b.extend(
            names.iter().map(|s| s.as_bytes().to_vec()).collect(),
            HashMap::new(),
        );
    }
    fn rows(b: &Browser) -> Vec<(usize, String, usize)> {
        b.rows()
            .iter()
            .map(|r| {
                (
                    r.depth,
                    String::from_utf8_lossy(b.label(r)).into_owned(),
                    r.count,
                )
            })
            .collect()
    }
    #[test]
    fn metadata_is_limited_to_visible_keys_and_cleared_with_db() {
        let mut b = Browser::default();
        add(&mut b, &["user:1", "other", "third"]);
        b.visible = 0..b.rows().len();
        assert_eq!(
            b.missing_stats(),
            vec![b"other".to_vec(), b"third".to_vec()]
        );
        b.stats.insert(
            b"other".to_vec(),
            (Default::default(), std::time::Instant::now()),
        );
        assert_eq!(b.missing_stats(), vec![b"third".to_vec()]);
        b.release_results();
        assert!(b.stats.is_empty() && b.missing_stats().is_empty());
        b.set_layout(Layout::Flat);
        b.extend(
            (0..100).map(|i| format!("key{i}").into_bytes()).collect(),
            HashMap::new(),
        );
        b.visible = 0..100;
        assert_eq!(b.missing_stats().len(), 64);
        b.visible = 5..9;
        assert_eq!(b.missing_stats().len(), 4);
    }
    #[test]
    fn unordered_overlapping_batches_merge_and_count_distinct_keys() {
        let mut browser = Browser::default();
        let mut unique = std::collections::BTreeSet::new();
        for chunk in 0..100 {
            let keys = (0..256)
                .map(|i| {
                    let n = ((chunk * 213 + i) * 97) % 20000;
                    format!("user:{n}:value").into_bytes()
                })
                .collect::<Vec<_>>();
            unique.extend(keys.iter().cloned());
            browser.extend(keys, HashMap::new());
            assert_eq!(browser.rows().len(), 1);
            assert_eq!(browser.rows()[0].count, unique.len());
        }
        assert!(browser.keys().iter().eq(unique.iter()));
        browser.extend(vec![], HashMap::new());
        assert_eq!(browser.len(), 20000);
        browser.toggle(b"user:");
        assert_eq!(browser.rows().len(), 20001);
        assert!(browser.rows()[1..].iter().all(|r| r.count == 1));
    }

    #[test]
    fn subtree_actions_preserve_similarly_named_siblings() {
        let mut b = Browser::default();
        add(&mut b, &["a:b::one", "a:b:c:two", "ab:c:other"]);
        b.expand_under(b"a:", true);
        assert_eq!(b.rows.iter().filter(|r| r.open).count(), 4);
        assert_eq!(b.rows.iter().filter(|r| r.count == 0).count(), 2);
        b.expand(true);
        b.expand_under(b"a:b:", false);
        assert_eq!(b.rows.iter().filter(|r| r.count == 0).count(), 1);
        b.toggle(b"a:b:");
        assert_eq!(b.rows.iter().filter(|r| r.count == 0).count(), 1);
        b.expand_under(b"a:b:", true);
        assert_eq!(b.rows.iter().filter(|r| r.count == 0).count(), 3);
        b.expand(false);
        b.expand_under(b"a:", true);
        add(&mut b, &["a:x:y:z", "ab:new:one"]);
        assert_eq!(b.rows.iter().filter(|r| r.count == 0).count(), 3);
    }

    #[test]
    fn missing_key_updates_counts_without_collapsing_other_folders() {
        let mut b = Browser::default();
        add(&mut b, &["a:b:x", "a:y", "b:z"]);
        b.toggle(b"a:");
        b.set_kind(b"a:b:x", "hash");
        b.remove(b"a:b:x");
        b.remove(b"a:b:x");
        assert_eq!(b.len(), 2);
        assert_eq!(b.kind(b"a:b:x"), "");
        assert_eq!(
            rows(&b),
            [(0, "a".into(), 1), (1, "y".into(), 0), (0, "b".into(), 1)]
        );
        b.set_layout(Layout::Flat);
        b.remove(b"a:y");
        assert_eq!(rows(&b), [(0, "b:z".into(), 0)]);
    }
    #[test]
    fn reveal_preserves_siblings_and_works_after_reverse() {
        let mut b = Browser::default();
        add(&mut b, &["a", "a::1", "a:b:2", "z:3"]);
        b.expand_under(b"a:", false);
        b.toggle(b"z:");
        b.reverse();
        let i = b.reveal(b"a::1").unwrap();
        assert_eq!(b.key(&b.rows()[i]), b"a::1");
        assert_eq!(b.rows()[i].count, 0);
        assert!(b.rows().iter().any(|r| r.open && b.prefix(r) == b"z:"));
        assert!(
            b.rows()
                .iter()
                .any(|r| r.count > 0 && !r.open && b.prefix(r) == b"a:b:")
        );
        let before = rows(&b);
        assert!(b.reveal(b"missing:key").is_err());
        assert_eq!(before, rows(&b));
        b.set_layout(Layout::Flat);
        assert_eq!(b.reveal(b"a").unwrap(), 3);
    }

    #[test]
    fn small_results_start_collapsed_at_every_level() {
        let mut b = Browser::default();
        add(
            &mut b,
            &["order:pending:1044", "order:pending:1045", "currency"],
        );
        assert_eq!(
            rows(&b),
            [(0, "order".into(), 2), (0, "currency".into(), 0)]
        );
        b.toggle(b"order:");
        assert_eq!(b.rows().len(), 3);
        assert_eq!(b.label(&b.rows()[1]), b"pending");
        assert!(!b.rows()[1].open);
        b.expand(true);
        assert_eq!(b.rows().len(), 5);
        b.clear(true);
        add(&mut b, &["order:pending:1044"]);
        assert_eq!(rows(&b), [(0, "order".into(), 1)]);
    }
    #[test]
    fn count_descendant_keys_and_keep_prefix_key_separate() {
        let mut b = Browser::default();
        assert!(b.layout() == Layout::Tree);
        add(
            &mut b,
            &[
                "order",
                "order:1042",
                "order:1042:city",
                "order:1043",
                "order:1042",
                "x",
            ],
        );
        b.expand(true);
        assert_eq!(b.len(), 5);
        assert_eq!(
            rows(&b),
            [
                (0, "order".into(), 3),
                (1, "1042".into(), 1),
                (2, "city".into(), 0),
                (1, "1042".into(), 0),
                (1, "1043".into(), 0),
                (0, "order".into(), 0),
                (0, "x".into(), 0)
            ]
        );
        assert_eq!(b.key(&b.rows()[2]), b"order:1042:city");
        b.toggle(b"order:1042:");
        b.set_layout(Layout::Flat);
        assert_eq!(b.rows().len(), 5);
        assert_eq!(b.label(&b.rows()[2]), b"order:1042:city");
        b.set_layout(Layout::Tree);
        assert_eq!(b.rows().len(), 6);
        b.expand(false);
        assert_eq!(b.rows().len(), 3);
        b.reverse();
        assert_eq!(b.label(&b.rows()[1]), b"x");
        b.expand(true);
        assert_eq!(b.rows().len(), 7);
        assert_eq!(b.label(&b.rows()[3]), b"1043");
    }
    #[test]
    fn paging_and_refresh_preserve_expansion_and_types() {
        let mut b = Browser::default();
        b.extend(
            vec![b"a:1".to_vec()],
            HashMap::from([(b"a:1".to_vec(), "hash".into())]),
        );
        b.toggle(b"a:");
        add(&mut b, &["a:1", "a:2", "ab:1"]);
        assert_eq!(b.kind(b"a:1"), "hash");
        assert_eq!(b.rows()[0].count, 2);
        assert!(b.rows()[0].open && !b.rows()[3].open);
        b.clear(false);
        add(&mut b, &["a:2", "ab:1"]);
        assert!(b.rows()[0].open && !b.rows()[2].open);
        b.clear(true);
        add(&mut b, &["a:2"]);
        assert!(!b.rows()[0].open);
    }
    #[test]
    fn empty_unicode_and_binary_segments_roundtrip() {
        let mut b = Browser::default();
        let mut keys = vec![
            vec![],
            b":".to_vec(),
            b":a::".to_vec(),
            b"a:".to_vec(),
            b"\xff:\0:\xfe".to_vec(),
            "缓存:用户:小王".as_bytes().to_vec(),
        ];
        b.extend(keys.clone(), HashMap::new());
        b.expand(true);
        let mut leaves: Vec<_> = b
            .rows()
            .iter()
            .filter(|r| r.count == 0)
            .map(|r| b.key(r).to_vec())
            .collect();
        keys.sort();
        leaves.sort();
        assert_eq!(leaves, keys);
        assert_eq!(b.prefix(&b.rows()[0]), b":");
    }
}
