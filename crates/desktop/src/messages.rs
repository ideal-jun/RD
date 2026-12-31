//! Pub/Sub is scoped to a Redis connection. Stream inspection lives in DatabaseView.
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::{Packet, Publication, Subscription, Topic};
use gpui_kit::component::input::TextareaState;

pub struct Message {
    pub id: u64,
    pub time: String,
    pub channel: String,
    pub pattern: Option<String>,
    pub text: String,
    pub bytes: usize,
    pub binary: bool,
    pub truncated: bool,
}
impl Message {
    fn new(id: u64, p: Packet) -> Self {
        let time: chrono::DateTime<chrono::Local> = p.at.into();
        let binary = p.data.contains(&0) || std::str::from_utf8(&p.data).is_err();
        let truncated = p.length != p.data.len() || (binary && p.length > 16384);
        let text = if binary {
            desk_redis_client::hex(&p.data)
        } else {
            String::from_utf8_lossy(&p.data).into_owned()
        };
        let channel = match String::from_utf8(p.channel) {
            Ok(name) => name,
            Err(b) => views::display_key(b.as_bytes()),
        };
        Self {
            id,
            time: time.format("%H:%M:%S%.3f").to_string(),
            channel,
            pattern: p.pattern,
            text,
            bytes: p.length,
            binary,
            truncated,
        }
    }
    fn size(&self) -> usize {
        self.text.len() + self.channel.len() + self.pattern.as_ref().map_or(0, String::len)
    }
    fn matches(&self, q: &str) -> bool {
        q.is_empty()
            || self.channel.contains(q)
            || self.text.contains(q)
            || self.pattern.as_ref().is_some_and(|p| p.contains(q))
    }
}
pub struct Messages {
    pub stream: bool,
    pub pattern: bool,
    pub topic: Field,
    pub publish_to: Field,
    pub body: Entity<TextareaState>,
    pub filter: Field,
    pub editor: Entity<EditorState>,
    pub subscription: Option<Subscription>,
    pub pending: bool,
    pub paused: bool,
    pub waiting: u64,
    pub seen: u64,
    pub dropped: u64,
    pub history: VecDeque<Message>,
    bytes: usize,
    pub visible: Vec<usize>,
    pub selected: Option<u64>,
    pub pretty: bool,
    pub json: bool,
    pub error: Option<String>,
    pub receipt: Option<String>,
    pub scroll: UniformListScrollHandle,
}
impl Messages {
    pub fn new(uid: u64, w: &mut Window, c: &mut Cx) -> Self {
        let topic = input("", tr("输入频道名称或模式"), false, w, c);
        c.subscribe_in(&topic, w, move |s, field, event: &InputEvent, w, c| {
            if s.uid == uid
                && s.messages.topic == *field
                && matches!(event, InputEvent::PressEnter { .. })
                && s.tab == Tab::Messages
                && s.confirm.is_none()
            {
                s.subscribe_topic(w, c);
                c.notify()
            }
        })
        .detach();
        let filter = input("", tr("筛选频道或消息内容"), false, w, c);
        c.subscribe_in(&filter, w, move |s, field, event: &InputEvent, w, c| {
            if s.uid == uid && s.messages.filter == *field && matches!(event, InputEvent::Change) {
                s.messages.scroll = UniformListScrollHandle::new();
                s.messages.filter_rows(w, c);
                c.notify();
            }
        })
        .detach();
        let body = c.new(|cx| {
            crate::language::watch_hint!(cx, w, TextareaState);
            TextareaState::new(w, cx)
                .rows(4)
                .soft_wrap(true)
                .placeholder(tr("消息内容，支持多行文本和 JSON"))
        });
        Self {
            stream: false,
            pattern: false,
            topic,
            filter,
            body,
            publish_to: input("", tr("目标频道"), false, w, c),
            editor: value_editor(w, c),
            subscription: None,
            pending: false,
            paused: false,
            waiting: 0,
            seen: 0,
            dropped: 0,
            history: VecDeque::new(),
            bytes: 0,
            visible: vec![],
            selected: None,
            pretty: true,
            json: false,
            error: None,
            receipt: None,
            scroll: UniformListScrollHandle::new(),
        }
    }
    pub fn clear(&mut self, w: &mut Window, c: &mut Cx) {
        if let Some(sub) = &self.subscription {
            sub.inbox.drain();
        }
        self.history.clear();
        self.selected = None;
        self.visible.clear();
        self.waiting = 0;
        self.seen = 0;
        self.dropped = 0;
        self.bytes = 0;
        self.json = false;
        self.editor
            .update(c, |e, c| e.set_value(String::new(), w, c));
    }
    fn filter_rows(&mut self, w: &mut Window, c: &mut Cx) {
        let q = val(&self.filter, c);
        self.visible = self
            .history
            .iter()
            .enumerate()
            .filter_map(|(i, m)| m.matches(&q).then_some(i))
            .collect();
        if self
            .selected
            .is_some_and(|id| !self.visible.iter().any(|i| self.history[*i].id == id))
        {
            self.selected = None;
        }
        if self.selected.is_none()
            && let Some(i) = self.visible.first()
        {
            self.select(self.history[*i].id, self.pretty, w, c);
        }
    }
    pub fn current(&self) -> Option<&Message> {
        let id = self.selected?;
        self.history.iter().find(|m| m.id == id)
    }
    pub fn select(&mut self, id: u64, pretty: bool, w: &mut Window, c: &mut Cx) {
        let Some(m) = self.history.iter().find(|m| m.id == id) else {
            return;
        };
        let formatted = (!m.binary && !m.truncated && m.text.trim_start().starts_with(['{', '[']))
            .then(|| json::Presentation::new(m.text.clone()).ok())
            .flatten();
        self.pretty = pretty;
        self.json = formatted.is_some();
        let body = if pretty && let Some(p) = formatted {
            p.pretty
        } else {
            m.text.clone()
        };
        self.selected = Some(id);
        self.editor.update(c, |e, c| {
            e.set_highlighter(if self.json { "json" } else { "plaintext" }, c);
            e.set_value(body, w, c);
        });
    }
    fn drain(&mut self, w: &mut Window, c: &mut Cx) {
        let Some(subscription) = &self.subscription else {
            return;
        };
        let (n, closed) = subscription.inbox.pending();
        if self.paused && !closed {
            if n != self.waiting {
                self.waiting = n;
                c.notify();
            }
            return;
        }
        if n == 0 && !closed {
            return;
        }
        let (items, lost, closed) = subscription.inbox.drain();
        self.waiting = 0;
        self.dropped += lost;
        self.seen += lost;
        for packet in items {
            self.seen += 1;
            let m = Message::new(self.seen, packet);
            self.bytes += m.size();
            self.history.push_front(m);
            while self.history.len() > 500 || self.bytes > 4 * 1024 * 1024 {
                let Some(old) = self.history.pop_back() else {
                    break;
                };
                self.bytes -= old.size();
            }
        }
        self.filter_rows(w, c);
        if closed {
            self.subscription = None;
            self.paused = false;
            self.error = Some(tr("订阅连接已断开，请重新订阅").into());
        }
        c.notify();
    }
}
impl Desk {
    pub fn message_request(&mut self, r: Req) -> Result<()> {
        ensure!(
            self.active.is_some() && self.db_picker.is_none() && !self.connecting,
            tr("请等待连接或切库完成")
        );
        self.worker.send(r, None)?;
        self.busy += 1;
        Ok(())
    }
    pub fn subscribe_topic(&mut self, w: &mut Window, c: &mut Cx) {
        let name = val(&self.messages.topic, c);
        if name.trim().is_empty() {
            self.messages.error = Some(tr("请输入频道名称或模式").into());
            return;
        }
        let topic = Topic {
            name,
            pattern: self.messages.pattern,
        };
        if !topic.pattern && val(&self.messages.publish_to, c).is_empty() {
            set(&self.messages.publish_to, topic.name.clone(), w, c);
        }
        self.listen(topic, true);
    }
    pub fn listen(&mut self, t: Topic, add: bool) {
        if self.messages.pending {
            return;
        }
        self.messages.error = None;
        match self.message_request(Req::Listen(t, add)) {
            Ok(()) => self.messages.pending = true,
            Err(e) => self.messages.error = Some(e.to_string()),
        }
    }
    pub fn listened(&mut self, reply: Result<Option<Subscription>>, w: &mut Window, c: &mut Cx) {
        self.messages.pending = false;
        let next = match reply {
            Ok(s) => s,
            Err(e) => {
                self.messages.error = Some(format!("{e:#}"));
                return;
            }
        };
        self.messages.error = None;
        if let (Some(prev), Some(new)) = (&self.messages.subscription, &next)
            && prev.inbox.same_channel(&new.inbox)
        {
            self.messages.subscription = next;
            return;
        }
        self.messages.paused = false;
        self.messages.drain(w, c);
        self.messages.subscription = next;
        self.messages.error = None;
        let Some(inbox) = self
            .messages
            .subscription
            .as_ref()
            .map(|sub| sub.inbox.clone())
        else {
            return;
        };
        let uid = self.uid;
        let epoch = self.worker.current();
        // Batch UI work, never render once per packet or route to another workspace.
        c.spawn_in(w, async move |weak, c| {
            loop {
                c.background_executor()
                    .timer(Duration::from_millis(140))
                    .await;
                if !weak
                    .update_in(c, |s, w, c| {
                        let foreground = s.uid == uid;
                        let ws = if foreground {
                            &mut s.live
                        } else if let Some(ws) = s.parked.get_mut(&uid) {
                            ws
                        } else {
                            return false;
                        };
                        if ws.worker.current() != epoch
                            || ws
                                .messages
                                .subscription
                                .as_ref()
                                .is_none_or(|s| !inbox.same_channel(&s.inbox))
                        {
                            return false;
                        }
                        if (foreground && ws.tab == Tab::Messages && !ws.messages.stream)
                            || inbox.pending().1
                        {
                            ws.messages.drain(w, c);
                        }
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
    }
    pub fn review_publish(&mut self, w: &mut Window, c: &mut Cx) {
        if self.messages.pending {
            return;
        }
        self.messages.receipt = None;
        if self.locked {
            self.messages.error = Some(tr("生产环境只读，请先从顶部临时解锁").into());
            return;
        }
        let message = Publication {
            channel: val(&self.messages.publish_to, c),
            body: self.messages.body.read(c).value().to_string(),
        };
        if let Err(e) = message.validate() {
            self.messages.error = Some(e.to_string());
            return;
        }
        self.messages.error = None;
        self.confirm = Some(Confirm::Publish(message));
        w.focus(&self.focus, c);
    }
    pub fn publish(&mut self, p: Publication) {
        match self.message_request(Req::Publish(p, true)) {
            Ok(()) => self.messages.pending = true,
            Err(e) => self.messages.error = Some(e.to_string()),
        }
    }
    pub fn published(&mut self, result: Result<u64>) {
        self.messages.pending = false;
        match result {
            Ok(n) => {
                self.messages.receipt = Some(tf!(
                    "已发布 · Redis 返回 {n} 个接收者",
                    "Published · {n} recipients"
                ));
                self.note(tf!(
                    "发布成功 · Redis 返回 {n} 个接收者",
                    "Published · Redis reported {n} recipients"
                ));
            }
            Err(e) => {
                self.messages.error =
                    Some(tf!("发布未获确认 · {e:#}", "Publish unconfirmed · {e:#}"))
            }
        }
    }
}
