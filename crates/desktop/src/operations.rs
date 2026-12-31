//! Key samples follow their DB. Client lists describe the entire node.
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::{Peer, PeerList, Survey, SurveyOptions, SurveyProgress};
use std::sync::Arc;
#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Large,
    Memory,
    Clients,
}

pub struct Operations {
    pub page: Page,
    pub peers: PeerList,
    pub filter: Field,
    pub peer_order: usize,
    pub visible: Vec<usize>,
    pub selected: Option<(String, u64)>,
    pub client_scroll: UniformListScrollHandle,
    pub auto: bool,
    pub fetching: bool,
    pub closing: bool,
    pub client_error: String,
    pub refreshed_at: String,
}
fn time() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}
pub struct Analysis {
    pub pattern: Field,
    pub min_kib: Field,
    pub members: Field,
    pub limit: Field,
    pub progress: Option<Arc<SurveyProgress>>,
    pub running_options: Option<SurveyOptions>,
    pub report: Option<Box<Survey>>,
    pub scan_error: String,
    pub scanned_at: String,
    pub by_members: bool,
    pub hits_only: bool,
    pub ranked: Vec<usize>,
    pub key_scroll: UniformListScrollHandle,
    pub group: usize,
}
impl Drop for Analysis {
    fn drop(&mut self) {
        if let Some(job) = &self.progress {
            job.cancel();
        }
    }
}
impl Analysis {
    pub fn new(w: &mut Window, c: &mut Cx) -> Self {
        Self {
            pattern: input("*", tr("全部 Key"), false, w, c),
            min_kib: input("1024", "KiB", false, w, c),
            members: input("10000", tr("元素数"), false, w, c),
            limit: input("10000", tr("上限"), false, w, c),
            progress: None,
            running_options: None,
            report: None,
            scan_error: String::new(),
            scanned_at: String::new(),
            by_members: false,
            hits_only: false,
            ranked: vec![],
            key_scroll: UniformListScrollHandle::new(),
            group: 0,
        }
    }
    pub fn discard_report(&mut self) {
        self.report = None;
        self.ranked = Vec::new();
        self.scanned_at.clear();
        self.key_scroll = UniformListScrollHandle::new();
    }
    pub fn reset_session(&mut self) {
        if let Some(job) = self.progress.take() {
            job.cancel();
        }
        self.running_options = None;
        self.scan_error.clear();
        self.discard_report();
    }
    fn parameters(&self, c: &App) -> Result<SurveyOptions> {
        let min = val(&self.min_kib, c)
            .trim()
            .parse::<u64>()
            .context(tr("内存阈值应为非负整数"))?;
        let o = SurveyOptions {
            pattern: val(&self.pattern, c),
            min_bytes: min.checked_mul(1024).context(tr("内存阈值过大"))?,
            min_members: val(&self.members, c)
                .trim()
                .parse()
                .context(tr("元素阈值应为非负整数"))?,
            limit: val(&self.limit, c)
                .trim()
                .parse()
                .context(tr("扫描上限应为正整数"))?,
        };
        o.validate()?;
        Ok(o)
    }
    pub fn rank(&mut self) {
        self.key_scroll = UniformListScrollHandle::new();
        let Some(report) = &self.report else { return };
        self.ranked = (0..report.rows.len())
            .filter(|&i| !self.hits_only || report.rows[i].exceeds(&report.options))
            .collect();
        if self.by_members {
            self.ranked
                .sort_by_key(|&i| std::cmp::Reverse(report.rows[i].members()));
        }
    }
    fn finish(&mut self, result: Result<Box<Survey>>) {
        self.progress = None;
        self.running_options = None;
        match result {
            Ok(report) => {
                self.report = Some(report);
                self.scanned_at = time();
                self.hits_only = false;
                self.rank();
            }
            Err(e) => self.scan_error = format!("{e:#}"),
        }
    }
}
impl Operations {
    pub fn new(uid: u64, w: &mut Window, c: &mut Cx) -> Self {
        let filter = input("", tr("搜索地址、用户、名称、命令或节点"), false, w, c);
        c.subscribe(&filter, move |d, field, ev: &InputEvent, c| {
            if d.uid == uid && d.ops.filter == field && matches!(ev, InputEvent::Change) {
                d.ops.client_scroll = UniformListScrollHandle::new();
                d.ops.filter_peers(c);
                c.notify();
            }
        })
        .detach();
        Self {
            page: Page::Large,
            peers: Default::default(),
            filter,
            peer_order: 0,
            visible: vec![],
            selected: None,
            client_scroll: UniformListScrollHandle::new(),
            auto: false,
            fetching: false,
            closing: false,
            client_error: String::new(),
            refreshed_at: String::new(),
        }
    }
    pub fn clear_peers(&mut self) {
        self.peers = PeerList::default();
        self.visible.clear();
        self.selected = None;
        self.refreshed_at.clear();
        self.client_error.clear();
        self.client_scroll = UniformListScrollHandle::new();
    }
    pub fn filter_peers(&mut self, c: &App) {
        let q = val(&self.filter, c).trim().to_lowercase();
        let peers = &self.peers.rows;
        self.visible = (0..peers.len())
            .filter(|&i| {
                let p = &peers[i];
                q.is_empty()
                    || [&p.node, &p.addr, &p.name, &p.user, &p.command]
                        .into_iter()
                        .any(|s| s.to_lowercase().contains(&q))
                    || p.id.to_string() == q
                    || p.category().contains(&q)
                    || p.db.is_some_and(|db| format!("db {db}") == q)
            })
            .collect();
        self.visible.sort_unstable_by_key(|&i| {
            let p = &peers[i];
            let priority = match self.peer_order {
                1 => p.idle,
                2 => p.memory,
                _ => Some(p.id),
            };
            (std::cmp::Reverse(priority), &p.node, p.id)
        });
        if self.selection().is_none() {
            self.selected = None;
        }
    }
    pub fn selection(&self) -> Option<&Peer> {
        let (node, id) = self.selected.as_ref()?;
        self.visible
            .iter()
            .map(|&i| &self.peers.rows[i])
            .find(|p| p.id == *id && p.node == *node)
    }
}
impl Desk {
    // These snapshots belong to all DBs on the connected nodes. On returning
    // to a workspace never offer an action on a stale client selection.
    pub fn refresh_instance_panel(&mut self) {
        match self.tab {
            Tab::Slow => self.fetch_logs(),
            Tab::Data if self.dock == Some(Dock::Journal) => self.load_history(),
            Tab::Journal => self.load_history(),
            Tab::Operations if self.ops.page == Page::Clients => {
                self.ops.clear_peers();
                self.fetch_clients();
            }
            _ => {}
        }
    }
    pub fn fetch_logs(&mut self) {
        if self.active.is_none() || self.logs_loading {
            return;
        }
        self.logs.clear();
        match self.worker.send(Req::Logs, None) {
            Ok(()) => {
                self.logs_loading = true;
                self.busy += 1;
            }
            Err(e) => self.fail(e.to_string()),
        }
    }
    pub fn open_ops(&mut self, page: Page, w: &mut Window, c: &mut Cx) {
        self.tab = Tab::Operations;
        self.ops.page = page;
        w.focus(&self.focus, c);
        if page == Page::Clients {
            self.refresh_instance_panel();
        }
        if page == Page::Memory && self.busy == 0 {
            self.send(Req::Tick(None));
        }
    }
    pub fn survey(&mut self, c: &App) {
        if self.db_picker.is_some() || self.active.is_none() {
            return;
        }
        if let Some(p) = &self.analysis.progress {
            p.cancel();
            return;
        }
        let opts = match self.analysis.parameters(c) {
            Ok(o) => o,
            Err(e) => {
                self.analysis.scan_error = e.to_string();
                return;
            }
        };
        let progress = Arc::new(SurveyProgress::default());
        match self
            .worker
            .send(Req::Survey(opts.clone(), progress.clone()), None)
        {
            Ok(_) => {
                self.analysis.scan_error.clear();
                self.analysis.progress = Some(progress);
                self.analysis.running_options = Some(opts);
                self.analysis.discard_report();
            }
            Err(e) => self.analysis.scan_error = e.to_string(),
        }
    }
    pub fn finish_survey(&mut self, result: Result<Box<Survey>>) {
        self.analysis.finish(result);
        if let Some(report) = &self.analysis.report {
            self.note(tf!(
                "{} · 检查 {} 个 Key，命中 {} 个",
                "{} · {} scanned, {} matched",
                report.partial.unwrap_or(tr("检测完成")),
                report.scanned,
                report.hits
            ));
        }
    }
    pub fn fetch_clients(&mut self) {
        if self.active.is_none() || self.ops.fetching || self.ops.closing || self.confirm.is_some()
        {
            return;
        }
        match self.worker.send(Req::Clients, None) {
            Ok(_) => {
                self.ops.fetching = true;
                self.busy += 1;
            }
            Err(e) => self.ops.client_error = e.to_string(),
        }
    }
    pub fn receive_clients(&mut self, list: PeerList, c: &App) {
        self.ops.peers = list;
        self.ops.fetching = false;
        self.ops.refreshed_at = time();
        self.ops.filter_peers(c);
    }
    pub fn review_close(&mut self) {
        let Some(peer) = self.ops.selection() else {
            return;
        };
        if peer.protected().is_none() && !self.locked && !self.ops.fetching && !self.ops.closing {
            self.confirm = Some(Confirm::Client(peer.clone()));
        }
    }
    pub fn close_client(&mut self, peer: Peer) {
        if self.locked || self.ops.closing || self.active.is_none() {
            return;
        }
        self.ops.client_error.clear();
        match self.worker.send(Req::CloseClient(peer, true), None) {
            Ok(_) => {
                self.busy += 1;
                self.ops.closing = true;
            }
            Err(e) => self.ops.client_error = e.to_string(),
        }
    }
    pub fn after_close(&mut self, result: Result<u64>) {
        self.ops.closing = false;
        match result {
            Ok(id) => {
                self.ops.selected = None;
                self.note(tf!("已断开客户端 #{id}", "Disconnected client #{id}"));
            }
            Err(e) => self.ops.client_error = format!("{e:#}"),
        }
        self.fetch_clients();
    }
}
