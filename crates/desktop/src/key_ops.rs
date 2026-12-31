use super::*;
use chrono::{Local, NaiveDateTime};
use desk_core::i18n::tr;
use desk_core::tf;
use std::time::Instant;

#[derive(Clone, Copy)]
pub struct ExpiryClock {
    pub ms: i64,
    sampled: Instant,
}
impl ExpiryClock {
    pub fn new(ms: i64) -> Self {
        Self {
            ms,
            sampled: Instant::now(),
        }
    }
    pub fn ticking(self) -> bool {
        self.ms > 0 && self.sampled.elapsed().as_millis() <= self.ms as u128 + 1000
    }
    fn seconds(self) -> i64 {
        if self.ms < 0 {
            return self.ms;
        }
        let left = (self.ms - self.sampled.elapsed().as_millis() as i64).max(0);
        left / 1000 + i64::from(left % 1000 != 0)
    }
    pub fn urgent(self) -> bool {
        matches!(self.seconds(), -2 | 0..=60)
    }
    pub fn label(self) -> String {
        let s = self.seconds();
        match s {
            -1 => tr("永久").into(),
            -2 => tr("Key 已不存在").into(),
            0 => tr("已到期 · 请刷新").into(),
            1..=59 => tf!("{s} 秒", "{s} s"),
            _ => {
                let clock = format!("{:02}:{:02}:{:02}", s / 3600 % 24, s / 60 % 60, s % 60);
                if s >= 86400 {
                    tf!("{} 天 {clock}", "{}d {clock}", s / 86400)
                } else {
                    clock
                }
            }
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
pub enum PopupKind {
    Key,
    Folder,
    Preview,
    Browser,
    Document,
}
pub struct Popup {
    pub position: Point<Pixels>,
    pub target: Vec<u8>,
    pub kind: PopupKind,
}
#[derive(Clone, Copy, PartialEq)]
pub enum MenuAction {
    TreeView,
    FlatView,
    QuickOpen,
    StartSelection,
    ImportKeys,
    ReverseSort,
    ExpandAll,
    CollapseAll,
    Reveal,
    DeleteDocument,
    Open,
    Decode(inspect::Mode),
    Pin,
    Unpin,
    Compare,
    Favorite(bool),
    CopyName,
    Rename,
    Clone,
    Transfer(bool),
    Ttl,
    Delete,
    NewHere,
    SelectFolder,
    Filter,
    Expand,
    Collapse,
}
#[derive(Clone, Copy, PartialEq)]
pub enum TimeMode {
    After,
    Extend,
    At,
    Persist,
}
pub struct KeyDialog {
    pub key: Vec<u8>,
    pub action: MenuAction,
    pub input: Field,
    pub db: Option<Field>,
    pub source_db: u32,
    pub mode: TimeMode,
    pub time: Option<ExpiryClock>,
    pub error: Option<String>,
}

// This belongs to one DB. The text field can contain an unsubmitted edit,
// and DataTools is discarded when the transport reconnects.
#[derive(Default)]
pub(super) struct KeySearch {
    pub query: String,
    pub filter: desk_redis_client::KeyFilter,
}

impl KeySearch {
    pub fn scan(&self, cursor: Scan) -> Req {
        if let Some(literal) = self.literal() {
            return Req::Lookup(literal.as_bytes().to_vec(), self.filter.clone());
        }
        Req::Scan(key_pattern(&self.query), cursor, self.filter.clone())
    }

    pub fn literal(&self) -> Option<&str> {
        self.query.strip_prefix('=').filter(|key| !key.is_empty())
    }

    pub fn has_pending_input(&self, input: &str) -> bool {
        self.query != input
    }
}

pub fn key_pattern(input: &str) -> String {
    if input.is_empty() || input.contains(['*', '?', '[', '\\']) {
        input.to_owned()
    } else {
        format!("*{input}*")
    }
}
fn directory_pattern(prefix: &str) -> String {
    let mut out = String::new();
    for ch in prefix.chars() {
        if matches!(ch, '*' | '?' | '[' | ']' | '\\') || (out.is_empty() && ch == '=') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('*');
    out
}
fn target_timestamp(text: &str, now: i64) -> Result<i64> {
    let date = NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%d %H:%M:%S")
        .context(tr("请按 年-月-日 时:分:秒 输入本地时间"))?;
    let target = date
        .and_local_timezone(Local)
        .single()
        .context(tr("该本地时间不存在或不唯一"))?;
    let seconds = target.timestamp() - now;
    ensure!(
        (1..=i32::MAX as i64).contains(&seconds),
        tr("请选择未来的时间，且不超过 2147483647 秒")
    );
    Ok(target.timestamp())
}
pub fn database(value: &str) -> Result<u32> {
    let db = value
        .trim()
        .parse::<u32>()
        .context(tr("DB 编号应为非负整数"))?;
    ensure!(db <= i32::MAX as u32, tr("DB 编号过大"));
    Ok(db)
}
impl KeyDialog {
    fn edit(&self, cx: &App) -> Result<Edit> {
        let value = val(&self.input, cx);
        if self.action == MenuAction::Ttl {
            let time = self.time.context(tr("正在读取剩余时间，请稍后重试"))?;
            ensure!(time.ms != -2, tr("Key 已不存在"));
            let seconds = || create::parse_ttl(value.trim())?.context(tr("请填写正整数秒数"));
            return Ok(Edit::Expire(match self.mode {
                TimeMode::After => Expiry::After(seconds()?),
                TimeMode::Extend => Expiry::Extend(seconds()?),
                TimeMode::At => Expiry::At(target_timestamp(&value, Local::now().timestamp())?),
                TimeMode::Persist => Expiry::Persist,
            }));
        }
        if let Some(field) = &self.db {
            let db = database(&val(field, cx))?;
            if db != self.source_db {
                ensure!(!value.is_empty(), tr("请填写目标 Key 名称"));
                return Ok(Edit::CopyToDb(value.into_bytes(), db));
            }
        }
        ensure!(
            !value.is_empty() && value.as_bytes() != self.key,
            tr("请输入不同的目标 Key 名称")
        );
        Ok(if self.action == MenuAction::Clone {
            Edit::CloneKey(value)
        } else {
            Edit::RenameKey(value)
        })
    }
}
impl Desk {
    pub fn open_popup(
        &mut self,
        target: Vec<u8>,
        kind: PopupKind,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        if self.confirm.is_some() || self.dialog.is_some() || self.pending.is_some() {
            return;
        }
        w.focus(&self.focus, cx);
        self.popup = Some(Popup {
            target,
            kind,
            position,
        });
        cx.stop_propagation();
        cx.notify();
    }
    pub fn menu_action(&mut self, action: MenuAction, key: Vec<u8>, w: &mut Window, cx: &mut Cx) {
        use MenuAction::*;
        if self
            .popup
            .as_ref()
            .is_some_and(|p| p.kind == PopupKind::Browser)
            && self.shelf.section != library::Section::Keys
            && action != QuickOpen
        {
            self.open_section(library::Section::Keys, 0, w, cx);
        }
        self.popup = None;
        let text = std::str::from_utf8(&key)
            .ok()
            .filter(|s| !s.chars().any(char::is_control));
        match action {
            TreeView => self.keys.set_layout(key_tree::Layout::Tree),
            FlatView => self.keys.set_layout(key_tree::Layout::Flat),
            QuickOpen => self.open_quick(w, cx),
            StartSelection => self.tools.selecting = true,
            ImportKeys => self.choose_import(w, cx),
            ReverseSort => self.keys.reverse(),
            ExpandAll | CollapseAll => self.keys.expand(action == ExpandAll),
            Reveal => self.reveal_key(w, cx),
            DeleteDocument if self.page.key.as_ref() == Some(&key) => self.submit(Edit::Delete, cx),
            DeleteDocument => {}
            Favorite(true) if text.is_none() => self.fail(tr("目录名称含非文本字符，无法用于筛选")),
            Favorite(true) => self.favorite(Item::Folder(key)),
            Favorite(false) => self.favorite(Item::Key(key)),
            Transfer(folder) => {
                let keys = if folder {
                    self.keys
                        .keys()
                        .iter()
                        .filter(|k| k.starts_with(&key))
                        .cloned()
                        .collect()
                } else {
                    vec![key]
                };
                self.copy_to_instance(keys, w, cx);
            }
            SelectFolder => {
                self.tools.selecting = true;
                self.live.database.tools.selected.extend(
                    self.live
                        .database
                        .keys
                        .keys()
                        .iter()
                        .filter(|k| k.starts_with(&key))
                        .cloned(),
                );
            }
            Pin => self.pin_value(cx),
            Unpin => {
                self.pinned = None;
                self.note(tr("已取消固定"));
            }
            Compare => self.compare_value(w, cx),
            Decode(mode) => self.preview_value(mode, w, cx),
            Open => self.intent(Intent::Key(key), w, cx),
            Expand | Collapse => self.keys.expand_under(&key, action == Expand),
            CopyName | NewHere | Filter => {
                let Some(text) = text else {
                    self.fail(tr("名称含二进制或控制字符，无法作为文本使用"));
                    return;
                };
                match action {
                    CopyName => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
                        self.note(tr("已复制到剪贴板"));
                    }
                    NewHere => self.intent(Intent::New(text.to_owned()), w, cx),
                    _ => {
                        self.record(Item::Folder(key.clone()));
                        set(&self.pattern, directory_pattern(text), w, cx);
                        self.apply_search(cx);
                        self.keys.expand(true);
                    }
                }
            }
            _ if self.active.is_none() || self.locked => self.fail(tr("请先连接并解锁只读会话")),
            Delete => {
                let kind = self.key_kind(&key);
                self.confirm = Some(Confirm::Save(Change::for_key(key, kind, Edit::Delete)));
                w.focus(&self.focus, cx);
            }
            Rename | Clone | Ttl => {
                let initial = match action {
                    Rename => text.unwrap_or_default().to_owned(),
                    Clone => text.map(|s| format!("{s}:copy")).unwrap_or_default(),
                    _ => "3600".to_owned(),
                };
                let field = input(&initial, "", false, w, cx);
                cx.subscribe(&field, |s, _, event: &InputEvent, c| {
                    if matches!(event, InputEvent::Change) {
                        if let Some(d) = &mut s.dialog {
                            d.error = None;
                        }
                        c.notify();
                    }
                })
                .detach();
                field.update(cx, |f, c| {
                    f.focus(w, c);
                    f.set_selected_range(0..initial.len(), c);
                });
                if action == Ttl {
                    self.send(Req::Ttl(key.clone()));
                }
                let source_db = self.active.as_ref().unwrap().db;
                let db = (action == Clone && self.active.as_ref().unwrap().mode != Mode::Cluster)
                    .then(|| {
                        let db = input(&source_db.to_string(), tr("目标 DB"), false, w, cx);
                        cx.subscribe(&db, |s, _, event: &InputEvent, c| {
                            if matches!(event, InputEvent::Change) {
                                if let Some(d) = &mut s.dialog {
                                    d.error = None;
                                }
                                c.notify();
                            }
                        })
                        .detach();
                        db
                    });
                self.dialog = Some(KeyDialog {
                    db,
                    source_db,
                    key,
                    action,
                    input: field,
                    mode: TimeMode::After,
                    time: None,
                    error: None,
                });
                w.defer(cx, |w, c| w.draw(c).clear(c));
            }
        }
    }
    fn key_kind(&self, key: &[u8]) -> String {
        self.all_pages()
            .find_map(|p| p.doc.as_ref().filter(|d| d.key == key))
            .map(|d| d.kind.as_str())
            .unwrap_or_else(|| self.keys.kind(key))
            .to_owned()
    }
    pub fn submit_dialog(&mut self, cx: &App) {
        let Some(dialog) = &self.dialog else { return };
        if self.pending.is_some() {
            return;
        }
        let key = dialog.key.clone();
        let edit = dialog.edit(cx).and_then(|op| {
            if let Edit::RenameKey(name) | Edit::CloneKey(name) = &op {
                ensure!(
                    self.page_for(name.as_bytes()).is_none(),
                    tr("目标 Key 已在标签页中打开，请核对名称")
                );
            }
            ensure!(self.busy == 0, tr("请等待读取完成后再提交"));
            Ok(op)
        });
        match edit {
            Ok(op) => {
                let kind = self.key_kind(&key);
                self.commit(Change::for_key(key, kind, op), true);
            }
            Err(e) => {
                if let Some(dialog) = &mut self.dialog {
                    dialog.error = Some(e.to_string());
                }
            }
        }
    }
    pub fn received_ttl(&mut self, key: &[u8], ms: i64) {
        let clock = ExpiryClock::new(ms);
        if let Some(page) = self.page_for_mut(key) {
            page.expiry = Some(clock);
        }
        if let Some(d) = &mut self.dialog
            && d.key == key
            && d.action == MenuAction::Ttl
        {
            d.time = Some(clock);
        }
    }
    pub fn remove_deleted_key(&mut self, key: &[u8], w: &mut Window, cx: &mut Cx) {
        if let Some(id) = self.page_for(key) {
            self.close_page(id, w, cx);
        }
        self.shelf.library.delete_key(key);
        self.persist_library();
        self.keys.remove(key);
        self.tools.selected.remove(key);
    }
    pub fn key_saved(&mut self, m: Change, saved: Saved, w: &mut Window, cx: &mut Cx) {
        let key = m.key;
        match saved {
            Saved::Ttl(ms) => {
                self.received_ttl(&key, ms);
                if self.search.filter.expiration != desk_redis_client::ExpirationFilter::Any {
                    self.refresh_keys();
                }
                self.note(tr("已更新 TTL"));
            }
            Saved::Done => {
                match m.action {
                    Edit::RenameKey(to) => {
                        self.shelf.library.rename(&key, to.as_bytes());
                        self.persist_library();
                        if let Some(page) = self.page_for_mut(&key) {
                            page.key = Some(to.as_bytes().to_vec());
                            if let Some(doc) = &mut page.doc {
                                doc.key = to.into_bytes();
                            }
                        }
                        self.note(tr("已重命名 Key"));
                    }
                    Edit::CopyToDb(to, db) => {
                        self.invalidate_db(db);
                        self.note(tf!(
                            "已复制到 DB {db} · {}，源数据未变",
                            "Copied to DB {db} · {}. Source unchanged.",
                            String::from_utf8_lossy(&to)
                        ));
                        self.dialog = None;
                        w.focus(&self.focus, cx);
                        return;
                    }
                    Edit::CloneKey(to) => {
                        self.open_key(to.into_bytes(), w, cx);
                        self.note(tr("已克隆服务器上的 Key"));
                    }
                    Edit::Delete => {
                        self.remove_deleted_key(&key, w, cx);
                        self.note(tr("已删除 Key"));
                    }
                    _ => return,
                }
                self.refresh_keys();
            }
            Saved::Missing => {
                self.keys.remove(&key);
                self.tools.selected.remove(&key);
                self.received_ttl(&key, -2);
                self.fail(tr("Key 已不存在，未执行操作，已保留打开的草稿"));
            }
            Saved::Conflict(msg) => {
                if let Some(dialog) = &mut self.dialog {
                    dialog.error = Some(msg.clone());
                }
                self.fail(msg);
                return;
            }
            _ => return,
        }
        self.dialog = None;
        w.focus(&self.focus, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{ExpiryClock, KeySearch, Req, Scan, directory_pattern, target_timestamp};
    use desk_redis_client::{ExpirationFilter, KeyFilter};

    #[test]
    fn refreshing_and_paging_use_the_applied_query_and_filters() {
        let active = KeySearch {
            query: "z-*-alpha1".into(),
            filter: KeyFilter {
                kinds: vec!["hash".into()],
                expiration: ExpirationFilter::Permanent,
            },
        };
        assert!(active.has_pending_input("pending-a1"));
        assert!(!active.has_pending_input("z-*-alpha1"));
        for cursor in [0, 42] {
            let Req::Scan(pattern, page, filter) = active.scan(Scan { node: 0, cursor }) else {
                panic!("expected SCAN")
            };
            assert_eq!(pattern, "z-*-alpha1");
            assert_eq!(page.cursor, cursor);
            assert!(filter.accepts("hash", Some(-1)));
            assert!(!filter.accepts("string", Some(-1)));
            assert!(!filter.accepts("hash", Some(200)));
        }
    }

    #[test]
    fn restoring_search_text_keeps_literal_and_substring_syntax() {
        for (query, expected) in [("order", "*order*"), ("", "")] {
            let search = KeySearch {
                query: query.into(),
                ..Default::default()
            };
            let Req::Scan(pattern, _, _) = search.scan(Scan::default()) else {
                panic!("expected SCAN")
            };
            assert_eq!(query, search.query);
            assert_eq!(expected, pattern);
        }
    }

    #[test]
    fn searches_support_substrings_literal_names_and_redis_patterns() {
        use super::key_pattern;
        assert_eq!(key_pattern("订单"), "*订单*");
        let literal = KeySearch {
            query: "=a[*]?".into(),
            ..Default::default()
        };
        assert!(matches!(literal.scan(Scan::default()), Req::Lookup(k, _) if k == b"a[*]?"));
        assert_eq!(key_pattern("ord??:*"), "ord??:*");
        assert_eq!(key_pattern(""), "");
        assert_eq!(key_pattern(&directory_pattern("=foo:")), r"\=foo:*");
    }
    #[test]
    fn prefix_has_only_one_unescaped_wildcard() {
        assert_eq!(directory_pattern("用户::*?[]\\:"), r"用户::\*\?\[\]\\:*");
    }
    #[test]
    fn local_deadline_rejects_past_and_invalid_times() {
        let now = chrono::Local::now();
        let stamp = now.format("%Y-%m-%d %H:%M:%S").to_string();
        assert!(target_timestamp(&stamp, now.timestamp()).is_err());
        assert!(target_timestamp("2028-02-30 00:00:00", now.timestamp()).is_err());
        assert_eq!(
            target_timestamp(&stamp, now.timestamp() - 100).unwrap(),
            now.timestamp()
        );
    }
    #[test]
    fn expiry_clock_keeps_sentinels_and_never_goes_negative() {
        assert_eq!(ExpiryClock::new(-1).label(), "永久");
        assert!(!ExpiryClock::new(-1).ticking());
        assert!(ExpiryClock::new(-2).urgent());
        let mut clock = ExpiryClock::new(90_061_800);
        assert_eq!(clock.label(), "1 天 01:01:02");
        clock.sampled -= std::time::Duration::from_secs(90_070);
        assert_eq!(clock.seconds(), 0);
        assert!(!clock.ticking());
    }
}
