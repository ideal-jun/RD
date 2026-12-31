use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::{
    Archive, ExpirationFilter, KeyFilter, Operation, Outcome, Progress, Report, Target,
};
use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

#[derive(Default)]
pub struct DataTools {
    pub selecting: bool,
    pub show_searches: bool,
    pub stale_keys: bool,
    pub anchor: Option<Vec<u8>>,
    pub selected: BTreeSet<Vec<u8>>,
    pub sheet: Option<Sheet>,
    pub error: Option<String>,
}
pub struct FilterForm {
    pub kinds: Vec<String>,
    pub expiration: ExpirationFilter,
    pub pattern: Field,
    pub min: Field,
    pub max: Field,
}
#[derive(Clone, Copy, PartialEq)]
pub enum TaskKind {
    Delete,
    CheckCopy,
    Transfer,
    Copy,
    Ttl,
    Export,
    Import,
}
impl TaskKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::CheckCopy => tr("正在检查源数据和目标库"),
            Self::Transfer => tr("跨实例复制"),
            Self::Copy => tr("批量跨库复制"),
            Self::Delete => tr("批量删除"),
            Self::Ttl => tr("批量设置 TTL"),
            Self::Export => tr("导出备份"),
            Self::Import => tr("导入备份"),
        }
    }
}
pub struct Review {
    pub kind: TaskKind,
    pub targets: Vec<Target>,
    pub archive: Option<(Arc<Archive>, PathBuf)>,
    pub field: Field,
    pub permanent: bool,
}
impl Review {
    pub fn count(&self) -> usize {
        self.archive
            .as_ref()
            .map_or(self.targets.len(), |(a, _)| a.count())
    }
}
pub struct Results {
    pub title: &'static str,
    pub total: usize,
    pub ok: usize,
    pub skipped: usize,
    pub failed: usize,
    pub issues: Vec<(Vec<u8>, String, bool)>,
    pub file: Option<PathBuf>,
}
pub enum Sheet {
    Destination(views::DestinationForm),
    Ready(Box<desk_session::Transfer>, bool),
    Filters(FilterForm),
    Review(Review),
    Loading,
    Working(TaskKind, usize, Arc<Progress>, Option<u32>),
    Done(Results),
    Failed(String),
}
impl DataTools {
    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
        self.selecting = false;
    }
    pub fn running(&self) -> bool {
        matches!(self.sheet, Some(Sheet::Working(..) | Sheet::Loading))
    }
    pub fn background_error(&mut self, error: String) {
        if self.running() {
            self.sheet = Some(Sheet::Failed(error));
        }
    }
    pub fn select_key(&mut self, browser: &key_tree::Browser, key: &[u8], range: bool) {
        if range && let Some(anchor) = &self.anchor {
            let rows = browser.rows();
            let at = |name: &[u8]| {
                rows.iter()
                    .position(|row| row.count == 0 && browser.key(row) == name)
            };
            if let (Some(a), Some(b)) = (at(anchor), at(key)) {
                self.selecting = true;
                self.selected.extend(
                    rows[a.min(b)..=a.max(b)]
                        .iter()
                        .filter(|r| r.count == 0)
                        .map(|r| browser.key(r).to_vec()),
                );
                return;
            }
        }
        self.toggle(&[key.to_vec()]);
        self.anchor = Some(key.to_vec());
    }
    pub fn toggle(&mut self, keys: &[Vec<u8>]) {
        self.anchor = None;
        self.selecting = true;
        if !keys.is_empty() && keys.iter().all(|k| self.selected.contains(k)) {
            for k in keys {
                self.selected.remove(k);
            }
        } else {
            self.selected.extend(keys.iter().cloned());
        }
    }
}
fn parse_bounds(min: &str, max: &str) -> Result<ExpirationFilter> {
    let parse = |s: &str| -> Result<Option<u64>> {
        if s.trim().is_empty() {
            return Ok(None);
        }
        let n = s
            .trim()
            .parse::<u64>()
            .context(tr("剩余秒数应为非负整数"))?;
        ensure!(n <= i64::MAX as u64, tr("剩余秒数过大"));
        Ok(Some(n))
    };
    let (min, max) = (parse(min)?, parse(max)?);
    ensure!(
        !matches!((min,max),(Some(a),Some(b)) if a>b),
        tr("最短时间不能大于最长时间")
    );
    Ok(ExpirationFilter::Timed { min, max })
}
fn review_input(start: &str, hint: &str, w: &mut Window, cx: &mut Cx) -> Field {
    let field = input(start, hint, false, w, cx);
    cx.subscribe(&field, |s, _, event: &InputEvent, c| {
        if matches!(event, InputEvent::Change) {
            s.tools.error = None;
            c.notify();
        }
    })
    .detach();
    field
}
impl Desk {
    pub fn dismiss_sheet(&mut self, w: &mut Window, cx: &mut Cx) {
        if !self.tools.running() {
            self.tools.sheet = None;
            self.tools.error = None;
            w.focus(&self.focus, cx);
        }
    }
    pub fn show_filters(&mut self, w: &mut Window, cx: &mut Cx) {
        let f = self.search.filter.clone();
        let (min, max) = match f.expiration {
            ExpirationFilter::Timed { min, max } => (min, max),
            _ => (None, None),
        };
        let bound = |n: Option<u64>| n.map(|s| s.to_string()).unwrap_or_default();
        let pattern = input(
            &val(&self.pattern, cx),
            tr("留空显示全部，如 order:*"),
            false,
            w,
            cx,
        );
        pattern.update(cx, |field, c| field.focus(w, c));
        self.tools.error = None;
        self.tools.sheet = Some(Sheet::Filters(FilterForm {
            kinds: f.kinds.clone(),
            expiration: f.expiration.clone(),
            pattern,
            min: input(&bound(min), tr("最短秒数"), false, w, cx),
            max: input(&bound(max), tr("最长秒数"), false, w, cx),
        }));
    }
    pub fn apply_filters(&mut self, reset: bool, w: &mut Window, cx: &mut Cx) {
        let Some(Sheet::Filters(f)) = &self.tools.sheet else {
            return;
        };
        let (filter, pattern) = if reset {
            (KeyFilter::default(), String::new())
        } else {
            let expiration = if matches!(f.expiration, ExpirationFilter::Timed { .. }) {
                match parse_bounds(&val(&f.min, cx), &val(&f.max, cx)) {
                    Ok(v) => v,
                    Err(e) => {
                        self.tools.error = Some(e.to_string());
                        return;
                    }
                }
            } else {
                f.expiration.clone()
            };
            (
                KeyFilter {
                    kinds: f.kinds.clone(),
                    expiration,
                },
                val(&f.pattern, cx),
            )
        };
        self.dismiss_sheet(w, cx);
        if self.search.filter != filter {
            self.keys.clear(true);
        }
        self.search.filter = filter;
        set(&self.pattern, pattern, w, cx);
        self.submit_search(cx);
    }
    pub fn choose_import(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.locked || self.active.is_none() {
            self.fail(tr("请先连接并解锁只读会话"));
            return;
        }
        if self.pending.is_some() {
            self.fail(tr("请等待当前写入完成"));
            return;
        }
        let session = (
            self.uid,
            self.worker.current(),
            self.active.as_ref().map(|p| p.db),
        );
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("选择 RD 备份").into()),
        });
        cx.spawn_in(w, async move |view, cx| {
            let paths = picker.await;
            let _ = view.update_in(cx, |s, w, c| {
                if s.db_picker.is_some()
                    || (s.uid, s.worker.current(), s.active.as_ref().map(|p| p.db)) != session
                {
                    return;
                }
                match paths {
                    Ok(Ok(Some(files))) if !files.is_empty() => {
                        w.focus(&s.focus, c);
                        s.tools.sheet = Some(Sheet::Loading);
                        s.tools.error = None;
                        s.send(Req::Inspect(files[0].clone()));
                    }
                    Ok(Err(e)) => s.fail(tf!("无法选择文件 · {e}", "Cannot select file · {e}")),
                    _ => {}
                }
                c.notify();
            });
        })
        .detach();
    }
    pub fn review_import(
        &mut self,
        file: Arc<Archive>,
        path: PathBuf,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let field = review_input("", tr("可选，例如 staging:"), w, cx);
        self.tools.sheet = Some(Sheet::Review(Review {
            kind: TaskKind::Import,
            targets: vec![],
            archive: Some((file, path)),
            field,
            permanent: false,
        }));
    }
    pub fn review_bulk(&mut self, kind: TaskKind, w: &mut Window, cx: &mut Cx) {
        if self.active.is_none() || (self.locked && kind != TaskKind::Export) {
            self.fail(tr("请先连接并解锁只读会话"));
            return;
        }
        if self.pending.is_some() {
            self.fail(tr("请等待当前写入完成"));
            return;
        }
        if self.tools.selected.is_empty() {
            self.fail(tr("请先勾选需要操作的 Key"));
            return;
        }
        if kind == TaskKind::Delete
            && self.all_pages().any(|p| {
                p.key
                    .as_ref()
                    .is_some_and(|k| self.tools.selected.contains(k))
                    && p.dirty(cx)
            })
        {
            self.fail(tr("选中的 Key 有未保存草稿，请先保存或取消勾选"));
            return;
        }
        let targets = self
            .tools
            .selected
            .iter()
            .map(|key| Target {
                key: key.clone(),
                kind: self.keys.kind(key).to_owned(),
            })
            .collect();
        w.focus(&self.focus, cx);
        self.tools.error = None;
        self.tools.sheet = Some(Sheet::Review(Review {
            kind,
            targets,
            archive: None,
            field: if kind == TaskKind::Copy {
                review_input("", tr("目标 DB 编号"), w, cx)
            } else {
                review_input("3600", tr("自定义秒数"), w, cx)
            },
            permanent: false,
        }));
    }
    pub fn confirm_bulk(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(Sheet::Review(r)) = &self.tools.sheet else {
            return;
        };
        if r.kind == TaskKind::Export {
            let session = (
                self.uid,
                self.worker.current(),
                self.active.as_ref().map(|p| p.db),
            );
            let dir = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
            let name = chrono::Local::now()
                .format("RD-%Y%m%d-%H%M%S.json")
                .to_string();
            let picker = cx.prompt_for_new_path(&dir, Some(&name));
            cx.spawn_in(w, async move |view, cx| {
                let path = picker.await;
                let _ = view.update_in(cx, |s, w, c| {
                    if s.db_picker.is_some()
                        || (s.uid, s.worker.current(), s.active.as_ref().map(|p| p.db)) != session
                    {
                        return;
                    }
                    if let Some(Sheet::Review(r)) = &s.tools.sheet
                        && r.kind == TaskKind::Export
                    {
                        match path {
                            Ok(Ok(Some(path))) => s.start_bulk(Some(path), w, c),
                            Ok(Err(e)) => {
                                s.tools.error =
                                    Some(tf!("无法选择路径 · {e}", "Cannot select path · {e}"))
                            }
                            _ => {}
                        }
                        c.notify();
                    }
                });
            })
            .detach();
        } else {
            self.start_bulk(None, w, cx);
        }
    }
    fn start_bulk(&mut self, path: Option<PathBuf>, w: &mut Window, cx: &mut Cx) {
        let Some(Sheet::Review(r)) = &self.tools.sheet else {
            return;
        };
        let copy_db = if r.kind == TaskKind::Copy {
            match key_ops::database(&val(&r.field, cx)) {
                Ok(db)
                    if self
                        .active
                        .as_ref()
                        .is_some_and(|p| p.mode != Mode::Cluster && p.db != db) =>
                {
                    Some(db)
                }
                _ => {
                    self.tools.error = Some(tr("请输入同一实例的其他 DB 编号").into());
                    return;
                }
            }
        } else {
            None
        };
        let ttl = if r.kind == TaskKind::Ttl && !r.permanent {
            match create::parse_ttl(val(&r.field, cx).trim()) {
                Ok(Some(n)) => Some(n),
                _ => {
                    self.tools.error =
                        Some(tr("请输入 1 到 2147483647 之间的整数秒，或选择永久").into());
                    return;
                }
            }
        } else {
            None
        };
        if self.busy > 0 {
            self.tools.error = Some(tr("请等待读取完成后再操作").into());
            return;
        }
        let Some(Sheet::Review(r)) = self.tools.sheet.take() else {
            return;
        };
        let operation = match r.kind {
            TaskKind::CheckCopy | TaskKind::Transfer => {
                unreachable!("{}", tr("跨实例复制使用独立预览"))
            }
            TaskKind::Copy => {
                Operation::CopyToDb(r.targets, copy_db.expect("validated destination"))
            }
            TaskKind::Delete => Operation::Delete(r.targets),
            TaskKind::Ttl => Operation::Ttl(r.targets, ttl),
            TaskKind::Import => {
                Operation::Import(r.archive.expect("validated preview").0, val(&r.field, cx))
            }
            TaskKind::Export => Operation::Export(r.targets, path.expect("confirmed output")),
        };
        let progress = Arc::new(Progress::default());
        w.focus(&self.focus, cx);
        self.tools.error = None;
        self.tools.sheet = Some(Sheet::Working(
            r.kind,
            operation.count(),
            progress.clone(),
            copy_db,
        ));
        self.send(Req::Bulk(operation, progress, true));
    }
    pub fn finish_bulk(&mut self, report: Report, w: &mut Window, cx: &mut Cx) {
        let Some(Sheet::Working(kind, _, _, copy_db)) = self.tools.sheet.take() else {
            return;
        };
        let mut results = Results {
            title: kind.title(),
            total: report.total,
            ok: 0,
            skipped: 0,
            failed: 0,
            issues: vec![],
            file: report.file,
        };
        let mut deleted = BTreeSet::new();
        for (key, outcome) in report.items {
            match outcome {
                Outcome::Deleted => {
                    deleted.insert(key);
                }
                Outcome::Ttl(ms) => self.received_ttl(&key, ms),
                Outcome::Copied | Outcome::Exported | Outcome::Imported => {}
                Outcome::Skipped(msg) => {
                    results.skipped += 1;
                    results.issues.push((key, msg, false));
                    continue;
                }
                Outcome::Failed(msg) => {
                    results.failed += 1;
                    results.issues.push((key, msg, true));
                    continue;
                }
            }
            results.ok += 1;
        }
        if !deleted.is_empty() {
            for key in &deleted {
                self.shelf.library.delete_key(key);
            }
            self.persist_library();
            self.background
                .retain(|_, p| p.key.as_ref().is_none_or(|k| !deleted.contains(k)));
            if self.page.key.as_ref().is_some_and(|k| deleted.contains(k)) {
                self.close_page(self.page.id, w, cx);
            }
        }
        if results.ok > 0 {
            if let Some(db) = copy_db {
                self.invalidate_db(db);
            } else if !matches!(kind, TaskKind::Export | TaskKind::Transfer) {
                self.refresh_keys();
            }
        }
        self.tools.sheet = Some(Sheet::Done(results));
    }
}
#[cfg(test)]
mod tests {
    use super::{DataTools, parse_bounds};
    use desk_redis_client::ExpirationFilter;
    #[test]
    fn ttl_bounds_are_inclusive_and_optional() {
        assert!(parse_bounds("2", "1").is_err());
        assert!(parse_bounds("", "-1").is_err());
        assert!(parse_bounds("", "1.5").is_err());
        assert!(matches!(
            parse_bounds(" 0 ", "").unwrap(),
            ExpirationFilter::Timed {
                min: Some(0),
                max: None
            }
        ));
    }
    #[test]
    fn shift_skips_collapsed_directories_and_follows_sort_order() {
        let mut b = crate::key_tree::Browser::default();
        b.extend(
            ["a", "b:hidden", "c", "d"]
                .map(|k| k.as_bytes().to_vec())
                .into(),
            Default::default(),
        );
        let mut t = DataTools::default();
        t.select_key(&b, b"a", false);
        t.select_key(&b, b"d", true);
        assert_eq!(t.selected.len(), 3);
        assert!(!t.selected.contains(b"b:hidden".as_slice()));
        b.reverse();
        t.clear_selection();
        t.select_key(&b, b"d", false);
        t.select_key(&b, b"c", true);
        assert_eq!(t.selected.len(), 2);
    }
    #[test]
    fn selection_never_adds_unseen_keys_or_similar_prefixes() {
        let mut tools = DataTools::default();
        let keys = [b"a:x".to_vec(), b"a:y".to_vec(), b"ab:x".to_vec()];
        tools.toggle(&keys[..1]);
        tools.toggle(&keys[..2]);
        assert_eq!(tools.selected.len(), 2);
        tools.toggle(&keys[2..]);
        tools.toggle(&keys[..2]);
        assert_eq!(tools.selected.into_iter().collect::<Vec<_>>(), keys[2..]);
    }
}
