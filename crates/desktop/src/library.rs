use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_storage::{now_ms, same_connection};

#[derive(Clone, Copy, PartialEq)]
pub enum Section {
    Keys,
    Favorites,
    Recent,
}
pub struct Shelf {
    pub loaded: bool,
    pub library: Library,
    pub section: Section,
    pub filter: Field,
    pub kind: usize,
}
impl Shelf {
    pub fn new(w: &mut Window, c: &mut Cx) -> Self {
        let filter = input("", tr("搜索名称或命令"), false, w, c);
        c.subscribe(&filter, |_, _, event: &InputEvent, c| {
            if matches!(event, InputEvent::Change) {
                c.notify()
            }
        })
        .detach();
        Self {
            loaded: false,
            library: Library::default(),
            section: Section::Keys,
            filter,
            kind: 0,
        }
    }
}

// Retain only parsed lookups with well-defined arguments. Drop comments,
// writes, scripts, administrative commands, arbitrary payloads and passwords.
pub fn query(text: &str) -> Option<Item> {
    if text.len() > 4096 || text.contains(['\r', '\n', '\0']) {
        return None;
    }
    let mut parts = desk_session::parse(text).ok()?;
    let verb = parts[0].to_ascii_uppercase();
    let allowed = match verb.as_str() {
        "PING" | "DBSIZE" | "TIME" | "ROLE" => parts.len() == 1,
        "GET" | "TTL" | "PTTL" | "TYPE" | "STRLEN" | "HGETALL" | "HLEN" | "HKEYS" | "HVALS"
        | "LLEN" | "SCARD" | "SMEMBERS" | "ZCARD" | "XLEN" => parts.len() == 2,
        "HGET" | "LINDEX" => parts.len() == 3,
        "MGET" | "EXISTS" | "HMGET" | "LRANGE" | "ZRANGE" | "ZREVRANGE" | "XRANGE"
        | "XREVRANGE" | "SCAN" | "HSCAN" | "SSCAN" | "ZSCAN" | "GETRANGE" | "JSON.GET"
        | "JSON.TYPE" => parts.len() > 1,
        "INFO" => parts.len() <= 2,
        _ => false,
    };
    if !allowed || desk_core::risk(&parts) != Risk::Read {
        return None;
    }
    parts[0] = verb;
    Some(Item::Query(
        shlex::try_join(parts.iter().map(String::as_str)).ok()?,
    ))
}
impl Desk {
    pub fn update_catalog(&mut self, profiles: Vec<Profile>) {
        // A connection opened before its first save can already have stars
        // and recent visits. Transfer those once when it becomes persistent.
        if let Some(db) = &self.store {
            let mut failure = None;
            for ws in self.sessions().filter(|s| s.shelf.loaded) {
                let Some(p) = &ws.target else { continue };
                if !self.profiles.iter().any(|old| old.id == p.id)
                    && let Some(config) = profiles.iter().find(|new| same_connection(p, new))
                {
                    let current = ws.active.as_ref().map(|a| (a.db, &ws.database));
                    for (index, view) in current
                        .into_iter()
                        .chain(ws.other_dbs.iter().map(|(&i, v)| (i, v)))
                    {
                        if let Err(e) = db.save_db_library(config, index, &view.shelf.library) {
                            failure = Some(tf!(
                                "无法保存收藏与历史 · {e}",
                                "Cannot save favorites and history · {e}"
                            ));
                        }
                    }
                }
            }
            if failure.is_some() {
                self.storage_error = failure;
            }
        }
        for ws in std::iter::once(&mut self.live).chain(self.parked.values_mut()) {
            let Some(target) = &mut ws.target else {
                continue;
            };
            if let Some(profile) = profiles.iter().find(|p| p.id == target.id) {
                // A label follows the profile ID. Never change the network
                // destination, DB or production guard of an open session.
                target.name.clone_from(&profile.name);
                if let Some(active) = &mut ws.active {
                    active.name.clone_from(&profile.name);
                }
            } else if self.profiles.iter().any(|p| p.id == target.id) {
                // Detach the session without reviving deleted credentials or
                // navigation if the temporary connection is saved again.
                target.remember = false;
                if let Some(active) = &mut ws.active {
                    active.remember = false;
                }
                for view in std::iter::once(&mut ws.database).chain(ws.other_dbs.values_mut()) {
                    view.shelf.library = Library::default();
                    view.console.recall = Default::default();
                    view.console.clear_screen();
                }
            }
        }
        self.profiles = profiles;
        self.reload_states();
    }
    fn reload_states(&mut self) {
        if let Some(store) = &self.store {
            match store.profile_states() {
                Ok(states) => self.states = states,
                Err(e) => {
                    self.storage_error =
                        Some(tf!("无法读取工作区 · {e}", "Cannot load workspace · {e}"))
                }
            }
        }
    }
    fn saved_profile(&self) -> Option<&Profile> {
        let target = self.target.as_ref()?;
        self.profiles.iter().find(|p| same_connection(target, p))
    }
    pub fn is_saved(&self) -> bool {
        self.saved_profile().is_some()
    }
    fn write_state(&mut self, id: &str, state: ProfileState) {
        if let Some(store) = &self.store
            && let Err(e) = store.set_profile_state(id, state)
        {
            self.storage_error = Some(tf!(
                "无法保存连接状态 · {e}",
                "Cannot save connection state · {e}"
            ));
            return;
        }
        self.states.insert(id.to_owned(), state);
    }
    pub fn favorite_profile(&mut self, id: &str) {
        let mut state = self.states.get(id).copied().unwrap_or_default();
        state.favorite = !state.favorite;
        self.write_state(id, state);
    }
    // Only opening a session affects the catalog order. Loading another DB's
    // favorites and history must leave the switcher in the same order.
    pub fn record_connection_open(&mut self) {
        if self.is_saved()
            && let Some(p) = &self.target
        {
            let id = p.id.clone();
            let mut state = self.states.get(&id).copied().unwrap_or_default();
            state.opened = now_ms();
            self.write_state(&id, state);
        }
    }
    pub fn load_library(&mut self) {
        self.shelf.loaded = true;
        if self.is_saved()
            && let (Some(store), Some(p)) = (&self.store, &self.active)
        {
            match store.library(p) {
                Ok(lib) => self.shelf.library = lib,
                Err(e) => {
                    self.storage_error = Some(tf!(
                        "无法读取收藏与历史 · {e}",
                        "Cannot load favorites and history · {e}"
                    ))
                }
            }
        }
    }
    pub fn persist_library(&mut self) {
        if let (Some(db), Some(p), Some(a)) = (&self.store, self.saved_profile(), &self.active)
            && let Err(e) = db.save_db_library(p, a.db, &self.shelf.library)
        {
            self.storage_error = Some(tf!("工作区未保存 · {e}", "Workspace not saved · {e}"));
        }
    }
    pub fn record(&mut self, item: Item) {
        self.shelf.library.visit(item);
        self.persist_library();
    }
    pub fn favorite(&mut self, item: Item) {
        let added = self.shelf.library.toggle(item);
        self.persist_library();
        self.note(if added {
            tr("已添加到收藏")
        } else {
            tr("已取消收藏")
        });
    }
    pub fn clear_recent(&mut self) {
        self.shelf.library.recent.clear();
        self.shelf.library.searches.clear();
        self.console.recall = Default::default();
        self.console.clear_screen();
        self.persist_library();
        self.note(tr("已清空当前 DB 的历史记录"));
    }
}
#[cfg(test)]
mod tests {
    use super::{Item, query};
    #[test]
    fn saved_queries_are_canonical_lookups_only() {
        for s in [
            "AUTH secret",
            "CONFIG SET requirepass secret",
            "SET token secret",
            "ECHO secret",
            "SISMEMBER members secret",
            "ZSCORE scores secret",
            "hello 3 auth me token",
            "EVAL script 0",
            "get x\nSET k v",
            "PING secret",
        ] {
            assert!(query(s).is_none(), "{s}");
        }
        let Some(Item::Query(q)) = query("get 'a b' # secret") else {
            panic!()
        };
        assert_eq!(desk_session::parse(&q).unwrap(), ["GET", "a b"]);
        assert!(!q.contains("secret"));
    }
}
