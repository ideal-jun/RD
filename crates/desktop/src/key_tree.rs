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

impl Row {
    fn leaf(index: usize, depth: usize, segment: Range<usize>) -> Self {
        Self {
            index,
            depth,
            segment,
            count: 0,
            open: false,
            descendants_open: false,
        }
    }
}

// A run groups sorted keys by the offset after their last colon. A folder's
// own bounds clip the run, so unrelated prefixes of equal length can share it.
struct Run {
    parent: usize,
    end: usize,
}

fn append_run(runs: &mut Vec<Run>, parent: usize, len: usize) {
    let end = runs.last().map_or(0, |r| r.end) + len;
    if let Some(last) = runs.last_mut()
        && last.parent == parent
    {
        last.end = end;
    } else {
        runs.push(Run { parent, end });
    }
}
fn parent(key: &[u8]) -> usize {
    key.iter().rposition(|&b| b == b':').map_or(0, |i| i + 1)
}

// One folder or a contiguous interval of leaves in display order.
struct Span {
    start: usize,
    row: Row,
}

#[derive(Default)]
pub struct Browser {
    keys: Vec<Vec<u8>>,
    kinds: Vec<u32>,
    kind_names: Vec<String>,
    runs: Vec<Run>,
    spans: Vec<Span>,
    row_count: usize,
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
        self.rows()
            .skip(self.visible.start)
            .take(self.visible.len())
            .filter(|row| row.count == 0)
            .map(|row| self.key(&row))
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
    pub fn rows(&self) -> impl ExactSizeIterator<Item = Row> + '_ {
        (0..self.row_count).map(|i| self.row(i))
    }
    pub fn row(&self, i: usize) -> Row {
        assert!(i < self.row_count);
        let at = self.spans.partition_point(|s| s.start <= i) - 1;
        let span = &self.spans[at];
        let mut row = span.row.clone();
        if row.count == 0 {
            row.index += if self.descending {
                self.spans.get(at + 1).map_or(self.row_count, |s| s.start) - 1 - i
            } else {
                i - span.start
            };
            row.segment.end = self.keys[row.index].len();
        }
        row
    }
    pub fn position(&self, key: &[u8]) -> Option<usize> {
        let index = self.find(key).ok()?;
        self.spans.iter().enumerate().find_map(|(i, span)| {
            if span.row.count != 0 {
                return None;
            }
            let end = self.spans.get(i + 1).map_or(self.row_count, |s| s.start);
            let offset = index.checked_sub(span.row.index)?;
            (offset < end - span.start).then(|| {
                if self.descending {
                    end - 1 - offset
                } else {
                    span.start + offset
                }
            })
        })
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
    fn find(&self, key: &[u8]) -> Result<usize, usize> {
        self.keys.binary_search_by(|k| k.as_slice().cmp(key))
    }
    fn intern(&mut self, kind: &str) -> u32 {
        if let Some(i) = self.kind_names.iter().position(|name| name == kind) {
            return i as u32;
        }
        let id = self.kind_names.len() as u32;
        self.kind_names.push(kind.to_owned());
        id
    }
    pub fn kind(&self, key: &[u8]) -> &str {
        self.find(key)
            .map_or("", |i| &self.kind_names[self.kinds[i] as usize])
    }
    pub fn set_kind(&mut self, key: &[u8], kind: &str) {
        if let Ok(i) = self.find(key) {
            self.kinds[i] = self.intern(kind);
        }
    }

    pub fn remove(&mut self, key: &[u8]) {
        if let Ok(index) = self.find(key) {
            self.stats.remove(key);
            self.kinds.remove(index);
            self.keys.remove(index);
            let at = self.runs.partition_point(|run| run.end <= index);
            for run in &mut self.runs[at..] {
                run.end -= 1;
            }
            if self.runs[at].end == at.checked_sub(1).map_or(0, |i| self.runs[i].end) {
                self.runs.remove(at);
            }
            self.rebuild();
        }
    }

    // An inactive DB only needs the layout and folder expansion preferences.
    pub fn release_results(&mut self) {
        self.stats = HashMap::new();
        self.visible = 0..0;
        self.keys = Vec::new();
        self.kinds = Vec::new();
        self.kind_names.clear();
        self.runs = Vec::new();
        self.spans = Vec::new();
        self.row_count = 0;
    }

    pub fn clear(&mut self, reset_folders: bool) {
        self.release_results();
        if reset_folders {
            self.toggled.clear();
            self.subtrees.clear();
            self.expand_all = false;
        }
    }

    pub fn extend(&mut self, mut keys: Vec<Vec<u8>>, mut types: HashMap<Vec<u8>, String>) {
        keys.sort_unstable();
        keys.dedup();
        if self.keys.is_empty() {
            self.kinds.reserve(keys.len());
            for key in &keys {
                let id = self.intern(&types.remove(key).unwrap_or_default());
                self.kinds.push(id);
                append_run(&mut self.runs, parent(key), 1);
            }
            self.keys = keys;
            self.rebuild();
            return;
        }

        // Locate just the new page. Move existing entries in blocks without
        // comparing their bytes again or cloning them into a type table.
        let mut added = Vec::with_capacity(keys.len());
        for key in keys {
            let kind = types.remove(&key);
            match self.find(&key) {
                Ok(i) => {
                    if let Some(name) = kind {
                        self.kinds[i] = self.intern(&name);
                    }
                }
                Err(at) => added.push((at, key, self.intern(&kind.unwrap_or_default()))),
            }
        }
        if added.is_empty() {
            return;
        }

        let updated = self.grow_spans(&added);
        // Split existing runs only at insertion points, coalescing neighbors.
        let mut old = std::mem::take(&mut self.runs).into_iter().peekable();
        let mut cursor = 0;
        for (at, key, _) in &added {
            while cursor < *at {
                let run = old.peek().unwrap();
                let end = run.end.min(*at);
                append_run(&mut self.runs, run.parent, end - cursor);
                cursor = end;
                if cursor == run.end {
                    old.next();
                }
            }
            append_run(&mut self.runs, parent(key), 1);
        }
        for run in old {
            append_run(&mut self.runs, run.parent, run.end - cursor);
            cursor = run.end;
        }

        let mut end = self.keys.len();
        // Keep geometric growth, but avoid doubling multi-megabyte buffers.
        if end >= 65536 {
            let extra = (end / 8).max(added.len());
            if end + added.len() > self.keys.capacity() {
                self.keys.reserve_exact(extra);
            }
            if end + added.len() > self.kinds.capacity() {
                self.kinds.reserve_exact(extra);
            }
        }
        self.keys.resize_with(end + added.len(), Vec::new);
        self.kinds.resize(self.keys.len(), 0);
        while let Some((at, key, kind)) = added.pop() {
            let shift = added.len() + 1;
            for src in (at..end).rev() {
                self.keys.swap(src, src + shift);
            }
            self.kinds.copy_within(at..end, at + shift);
            self.keys[at + shift - 1] = key;
            self.kinds[at + shift - 1] = kind;
            end = at;
        }
        if !updated {
            self.rebuild();
        }
    }

    // If each insertion borders a leaf of the same parent, no folders or
    // leaf intervals change shape. Count insertions against those siblings
    // in the old index space, even when their folder is currently hidden.
    fn grow_spans(&mut self, added: &[(usize, Vec<u8>, u32)]) -> bool {
        if self.layout == Layout::Flat {
            self.row_count += added.len();
            return true;
        }
        let mut siblings = Vec::with_capacity(added.len());
        for (at, key, _) in added {
            let prefix = &key[..parent(key)];
            let matches = |k: &Vec<u8>| k.starts_with(prefix) && parent(k) == prefix.len();
            if self.keys.get(*at).is_some_and(matches) {
                siblings.push(*at);
            } else if *at > 0 && matches(&self.keys[at - 1]) {
                siblings.push(at - 1);
            } else {
                return false;
            }
        }
        siblings.sort_unstable();
        let before = |i| siblings.partition_point(|&s| s < i);
        let mut shift = 0;
        for i in 0..self.spans.len() {
            let end = self.spans.get(i + 1).map_or(self.row_count, |s| s.start);
            let span = &mut self.spans[i];
            let row = &mut span.row;
            let offset = before(row.index);
            span.start += shift;
            if row.count == 0 {
                let len = end - (span.start - shift);
                shift += before(row.index + len) - offset;
            } else {
                row.count += before(row.index + row.count) - offset;
            }
            row.index += offset;
        }
        self.row_count += shift;
        true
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
        self.position(key)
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
        self.spans.clear();
        self.row_count = 0;
        if self.layout == Layout::Flat {
            self.row_count = self.keys.len();
            if self.row_count > 0 {
                self.spans.push(Span {
                    start: 0,
                    row: Row::leaf(0, 0, 0..self.keys[0].len()),
                });
            }
            return;
        }
        // Iterate instead of recursing on untrusted, arbitrarily deep Redis names.
        let mut stack = Vec::new();
        self.push_level(&mut stack, 0..self.keys.len(), 0, 0, self.expand_all);
        while let Some((row, len)) = stack.pop() {
            if row.open {
                self.push_level(
                    &mut stack,
                    row.index..row.index + row.count,
                    row.segment.end + 1,
                    row.depth + 1,
                    row.descendants_open,
                );
            }
            self.spans.push(Span {
                start: self.row_count,
                row,
            });
            self.row_count += len;
        }
    }

    fn push_level(
        &self,
        stack: &mut Vec<(Row, usize)>,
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
                let run = &self.runs[self.runs.partition_point(|r| r.end <= i)];
                debug_assert_eq!(run.parent, start);
                let end = run.end.min(range.end);
                stack.push((Row::leaf(i, depth, start..key.len()), end - i));
                i = end;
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
            stack.push((
                Row {
                    index: i,
                    depth,
                    segment: start..colon,
                    count: end - i,
                    open,
                    descendants_open,
                },
                1,
            ));
            i = end;
        }
        // The stack pops folders first, then leaves, both in the chosen name order.
        stack[base..].sort_unstable_by(|(a, _), (b, _)| {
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
            .map(|r| {
                (
                    r.depth,
                    String::from_utf8_lossy(b.label(&r)).into_owned(),
                    r.count,
                )
            })
            .collect()
    }
    #[test]
    fn pages_split_leaf_runs_and_preserve_reverse_positions_and_types() {
        let mut b = Browser::default();
        add(&mut b, &["a:a", "a:z", "b:", "plain"]);
        b.expand(true);
        b.reverse();
        b.set_kind(b"a:z", "string");
        b.extend(
            ["a:m:x", "a:b", "a:a", "a:m:", "a:y", "b:q", "a:b"]
                .map(|s| s.as_bytes().to_vec())
                .into(),
            HashMap::from([
                (b"a:a".to_vec(), "list".into()),
                (b"a:b".to_vec(), "hash".into()),
            ]),
        );
        let leaves = |b: &Browser| {
            b.rows()
                .enumerate()
                .filter(|(_, r)| r.count == 0)
                .map(|(i, r)| {
                    let key = b.key(&r);
                    assert_eq!(b.position(key), Some(i));
                    String::from_utf8_lossy(key).into_owned()
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            leaves(&b),
            [
                "b:q", "b:", "a:m:x", "a:m:", "a:z", "a:y", "a:b", "a:a", "plain"
            ]
        );
        b.remove(b"a:m:x");
        b.remove(b"a:m:");
        add(&mut b, &["a:c"]);
        assert_eq!(
            leaves(&b),
            ["b:q", "b:", "a:z", "a:y", "a:c", "a:b", "a:a", "plain"]
        );
        assert_eq!(b.kind(b"a:z"), "string");
        assert_eq!(b.kind(b"a:a"), "list");
        assert_eq!(b.kind(b"a:b"), "hash");
        b.toggle(b"a:");
        assert_eq!(b.position(b"a:z"), None);
        b.set_layout(Layout::Flat);
        assert_eq!(leaves(&b)[0], "plain");
    }

    #[test]
    fn growing_existing_folders_matches_a_fresh_projection() {
        let mut b = Browser::default();
        add(&mut b, &["", "a:5", "a:b:5", "a:z", "b:5", "z"]);
        b.expand(true);
        b.toggle(b"b:");
        for layout in [Layout::Tree, Layout::Flat] {
            b.set_layout(layout);
            for page in 0..4 {
                b.reverse();
                let keys = ["a:", "a:b:", "a:y", "b:", "c", "zz"]
                    .map(|s| format!("{s}{page}{}", b.len()).into_bytes());
                b.extend(keys.into(), HashMap::new());
                let snapshot = |b: &Browser| {
                    b.rows()
                        .map(|r| {
                            (
                                r.depth,
                                r.count,
                                r.open,
                                b.label(&r).to_vec(),
                                b.members(&r).to_vec(),
                            )
                        })
                        .collect::<Vec<_>>()
                };
                let incremental = snapshot(&b);
                b.rebuild();
                assert_eq!(incremental, snapshot(&b));
            }
        }
    }

    #[test]
    fn large_sibling_lists_share_one_leaf_span_and_release_storage() {
        let mut b = Browser::default();
        b.expand(true);
        for page in 0..8 {
            b.extend(
                (0..256)
                    .map(|i| format!("order:{}", i * 8 + page).into_bytes())
                    .collect(),
                HashMap::new(),
            );
            assert_eq!(b.spans.len(), 2);
            assert_eq!(b.runs.len(), 1);
            assert_eq!(b.row(0).count, 256 * (page + 1));
        }
        b.clear(false);
        assert_eq!(
            b.keys.capacity() + b.kinds.capacity() + b.spans.capacity() + b.runs.capacity(),
            0
        );
    }

    #[test]
    fn metadata_is_limited_to_visible_keys_and_cleared_with_db() {
        let mut b = Browser::default();
        add(&mut b, &["user:1", "other", "third"]);
        b.visible = 0..b.row_count;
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
            assert_eq!(browser.row(0).count, unique.len());
        }
        assert!(browser.keys().iter().eq(unique.iter()));
        browser.extend(vec![], HashMap::new());
        assert_eq!(browser.len(), 20000);
        browser.toggle(b"user:");
        assert_eq!(browser.rows().len(), 20001);
        assert!(browser.rows().skip(1).all(|r| r.count == 1));
    }

    #[test]
    fn subtree_actions_preserve_similarly_named_siblings() {
        let mut b = Browser::default();
        add(&mut b, &["a:b::one", "a:b:c:two", "ab:c:other"]);
        b.expand_under(b"a:", true);
        assert_eq!(b.rows().filter(|r| r.open).count(), 4);
        assert_eq!(b.rows().filter(|r| r.count == 0).count(), 2);
        b.expand(true);
        b.expand_under(b"a:b:", false);
        assert_eq!(b.rows().filter(|r| r.count == 0).count(), 1);
        b.toggle(b"a:b:");
        assert_eq!(b.rows().filter(|r| r.count == 0).count(), 1);
        b.expand_under(b"a:b:", true);
        assert_eq!(b.rows().filter(|r| r.count == 0).count(), 3);
        b.expand(false);
        b.expand_under(b"a:", true);
        add(&mut b, &["a:x:y:z", "ab:new:one"]);
        assert_eq!(b.rows().filter(|r| r.count == 0).count(), 3);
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
        assert_eq!(b.key(&b.row(i)), b"a::1");
        assert_eq!(b.row(i).count, 0);
        assert!(b.rows().any(|r| r.open && b.prefix(&r) == b"z:"));
        assert!(
            b.rows()
                .any(|r| r.count > 0 && !r.open && b.prefix(&r) == b"a:b:")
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
        assert_eq!(b.label(&b.row(1)), b"pending");
        assert!(!b.row(1).open);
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
        assert_eq!(b.key(&b.row(2)), b"order:1042:city");
        b.toggle(b"order:1042:");
        b.set_layout(Layout::Flat);
        assert_eq!(b.rows().len(), 5);
        assert_eq!(b.label(&b.row(2)), b"order:1042:city");
        b.set_layout(Layout::Tree);
        assert_eq!(b.rows().len(), 6);
        b.expand(false);
        assert_eq!(b.rows().len(), 3);
        b.reverse();
        assert_eq!(b.label(&b.row(1)), b"x");
        b.expand(true);
        assert_eq!(b.rows().len(), 7);
        assert_eq!(b.label(&b.row(3)), b"1043");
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
        assert_eq!(b.row(0).count, 2);
        assert!(b.row(0).open && !b.row(3).open);
        b.clear(false);
        add(&mut b, &["a:2", "ab:1"]);
        assert!(b.row(0).open && !b.row(2).open);
        b.clear(true);
        add(&mut b, &["a:2"]);
        assert!(!b.row(0).open);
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
            .filter(|r| r.count == 0)
            .map(|r| b.key(&r).to_vec())
            .collect();
        keys.sort();
        leaves.sort();
        assert_eq!(leaves, keys);
        assert_eq!(b.prefix(&b.row(0)), b":");
    }
}
