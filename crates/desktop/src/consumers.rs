//! Stream management is local to one logical DB. Every mutation consumes
//! an immutable snapshot of the selected rows, including their owners.
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::{Settlement, StreamChange, StreamPage, StreamQuery};
use std::collections::BTreeSet;

pub struct Consumers {
    pub key: Field,
    pub target: Field,
    pub seconds: Field,
    pub page: Option<Box<StreamPage>>,
    pub back: Vec<Option<String>>,
    pub selected: BTreeSet<usize>,
    pub running: bool,
    pub error: Option<String>,
    pub result: Option<String>,
    pub detail: Option<String>,
    pub viewer: Entity<EditorState>,
    pub scroll: UniformListScrollHandle,
    pub updated: String,
    pub claiming: bool,
    pub source: Option<Vec<u8>>,
}
impl Consumers {
    pub fn new(w: &mut Window, c: &mut Cx) -> Self {
        let key = input("", tr("输入完整的 Stream Key"), false, w, c);
        c.subscribe(&key, |s, field, ev: &InputEvent, c| {
            if s.consumers.key != field || s.tab != Tab::Messages || s.confirm.is_some() {
                return;
            }
            if matches!(ev, InputEvent::Change)
                && s.consumers
                    .source
                    .as_ref()
                    .is_some_and(|k| val(&field, c) != views::display_key(k))
            {
                s.consumers.source = None;
            }
            if matches!(ev, InputEvent::PressEnter { .. }) {
                s.query_stream(c);
            }
            if matches!(ev, InputEvent::Change | InputEvent::PressEnter { .. }) {
                c.notify();
            }
        })
        .detach();
        Self {
            key,
            target: input("", tr("目标消费者"), false, w, c),
            seconds: input("60", tr("秒"), false, w, c),
            page: None,
            back: vec![],
            selected: Default::default(),
            running: false,
            error: None,
            result: None,
            detail: None,
            viewer: value_editor(w, c),
            scroll: UniformListScrollHandle::new(),
            updated: String::new(),
            claiming: false,
            source: None,
        }
    }
    pub fn key_bytes(&self, c: &App) -> Vec<u8> {
        let field = val(&self.key, c);
        if let Some(raw) = &self.source
            && field == views::display_key(raw)
        {
            return raw.clone();
        }
        field.into_bytes()
    }
    pub fn matching(&self, c: &App) -> bool {
        self.page
            .as_ref()
            .is_some_and(|p| p.query.key == self.key_bytes(c))
    }
    pub fn select(&mut self, i: usize) {
        if !self.selected.insert(i) {
            self.selected.remove(&i);
        }
    }
    fn change(&self, db: u32, claim: bool, c: &App) -> Result<StreamChange> {
        ensure!(self.matching(c), tr("请先查询当前 Key"));
        let page = self.page.as_ref().context(tr("请先查询 Stream"))?;
        let action = if claim {
            let seconds = val(&self.seconds, c)
                .trim()
                .parse::<u64>()
                .context(tr("请输入非负整数秒数"))?;
            Settlement::Claim {
                target: val(&self.target, c),
                min_idle_ms: seconds.checked_mul(1000).context(tr("秒数过大"))?,
            }
        } else {
            Settlement::Ack
        };
        let change = StreamChange {
            db,
            key: page.query.key.clone(),
            group: page.query.group.clone().context(tr("请选择消费组"))?,
            entries: self
                .selected
                .iter()
                .filter_map(|i| page.entries.get(*i).cloned())
                .collect(),
            action,
        };
        change.validate()?;
        Ok(change)
    }
}
impl Desk {
    pub fn open_stream(&mut self, key: Vec<u8>, w: &mut Window, c: &mut Cx) {
        if self.consumers.running {
            return;
        }
        self.tab = Tab::Messages;
        self.messages.stream = true;
        self.consumers.source = Some(key.clone());
        set(&self.consumers.key, views::display_key(&key), w, c);
        self.query_stream(c);
        w.focus(&self.focus, c);
    }
    pub fn query_stream(&mut self, c: &App) {
        let key = self.consumers.key_bytes(c);
        if key.is_empty() && self.consumers.source.as_deref() != Some(&[]) {
            self.consumers.error = Some(tr("请输入 Stream Key").into());
            return;
        }
        self.load_stream(StreamQuery {
            key,
            ..Default::default()
        });
    }
    pub fn load_stream(&mut self, q: StreamQuery) {
        if self.consumers.running {
            return;
        }
        self.consumers.result = None;
        self.request_stream(q)
    }
    fn request_stream(&mut self, q: StreamQuery) {
        self.consumers.error = None;
        self.consumers.detail = None;
        match self.message_request(Req::Stream(q)) {
            Ok(()) => self.consumers.running = true,
            Err(e) => self.consumers.error = Some(e.to_string()),
        }
    }
    pub fn stream_loaded(&mut self, result: Result<Box<StreamPage>>, w: &mut Window, c: &mut Cx) {
        if let Ok(page) = &result
            && let Some(doc) = self
                .page_for_mut(&page.query.key)
                .and_then(|tab| tab.doc.as_mut())
            && doc.kind == "stream"
        {
            doc.groups = page.groups.iter().map(|g| g.summary()).collect();
        }
        let v = &mut self.consumers;
        v.running = false;
        v.selected.clear();
        v.scroll = UniformListScrollHandle::new();
        match result {
            Ok(page) => {
                if v.page.as_ref().is_none_or(|old| {
                    old.query.key != page.query.key || old.query.group != page.query.group
                }) {
                    set(&v.target, "", w, c);
                    set(&v.seconds, "60", w, c);
                    v.back.clear();
                } else if let Some(old) = &v.page
                    && page.query.start.is_some()
                    && old.next == page.query.start
                {
                    v.back.push(old.query.start.clone());
                } else if page.query.start.is_none() {
                    v.back.clear();
                } else if v.back.last() == Some(&page.query.start) {
                    v.back.pop();
                }
                v.updated = chrono::Local::now().format("%H:%M:%S").to_string();
                v.page = Some(page);
            }
            Err(e) => {
                v.page = None;
                v.back.clear();
                v.error = Some(format!("{e:#}"));
            }
        }
    }
    pub fn entry_detail(&mut self, i: usize) {
        let v = &self.consumers;
        if v.running {
            return;
        }
        let Some(p) = &v.page else { return };
        let Some(row) = p.entries.get(i) else { return };
        let req = Req::Entry(p.query.key.clone(), row.id.clone());
        self.consumers.error = None;
        match self.message_request(req) {
            Ok(()) => self.consumers.running = true,
            Err(e) => self.consumers.error = Some(e.to_string()),
        }
    }
    pub fn entry_loaded(&mut self, id: String, result: Result<String>, w: &mut Window, c: &mut Cx) {
        let v = &mut self.consumers;
        v.running = false;
        match result {
            Ok(text) => {
                v.detail = Some(id);
                v.viewer.update(c, |e, c| {
                    e.set_highlighter("json", c);
                    e.set_value(text, w, c);
                });
            }
            Err(e) => v.error = Some(format!("{e:#}")),
        }
    }
    pub fn review_stream(&mut self, claim: bool, w: &mut Window, c: &mut Cx) {
        if self.consumers.running {
            return;
        }
        if self.locked {
            self.consumers.error = Some(tr("生产环境只读，请先从顶部临时解锁").into());
            return;
        }
        let Some(p) = &self.active else { return };
        match self.consumers.change(p.db, claim, c) {
            Ok(m) => {
                self.consumers.error = None;
                self.confirm = Some(Confirm::Settle(m));
                w.focus(&self.focus, c);
            }
            Err(e) => self.consumers.error = Some(e.to_string()),
        }
    }
    pub fn settle_stream(&mut self, m: StreamChange) {
        if self.active.as_ref().is_none_or(|a| a.db != m.db)
            || self.consumers.running
            || self.locked
        {
            self.fail(tr("连接状态已变更，请刷新"));
            return;
        }
        self.consumers.claiming = matches!(m.action, Settlement::Claim { .. });
        self.consumers.result = None;
        match self.message_request(Req::Settle(m, true)) {
            Ok(()) => self.consumers.running = true,
            Err(e) => self.consumers.error = Some(e.to_string()),
        }
    }
    pub fn stream_settled(&mut self, result: Result<usize>) {
        self.consumers.running = false;
        match result {
            Ok(n) => {
                let what = if self.consumers.claiming {
                    tr("重新分配")
                } else {
                    tr("确认")
                };
                let expected = self.consumers.selected.len();
                self.consumers.result = Some(tf!(
                    "已{what} {n} / {expected} 条",
                    "{what} · {n} / {expected}"
                ));
                if let Some(p) = &self.consumers.page {
                    let mut query = p.query.clone();
                    query.start = None;
                    self.request_stream(query);
                }
            }
            Err(e) => self.consumers.error = Some(format!("{e:#}")),
        }
    }
}
