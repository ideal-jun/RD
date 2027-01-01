//! Per-target navigation data. Never serialize a Redis value, result or a Secrets object.
use super::*;
use desk_core::i18n::tr;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Item {
    Key(Vec<u8>),
    Folder(Vec<u8>),
    Query(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Visit {
    pub item: Item,
    pub at: i64,
}
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub favorites: Vec<Item>,
    pub searches: Vec<String>,
    pub recent: Vec<Visit>,
}
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
impl Library {
    pub fn toggle(&mut self, item: Item) -> bool {
        if let Some(i) = self.favorites.iter().position(|old| old == &item) {
            self.favorites.remove(i);
            false
        } else {
            self.favorites.insert(0, item);
            true
        }
    }
    pub fn remember_search(&mut self, query: &str) -> bool {
        if query.is_empty()
            || query == "*"
            || query.len() > 1024
            || query.chars().any(char::is_control)
            || self.searches.first().is_some_and(|v| v == query)
        {
            return false;
        }
        self.searches.retain(|v| v != query);
        self.searches.insert(0, query.into());
        self.searches.truncate(20);
        true
    }
    pub fn visit(&mut self, item: Item) {
        self.recent.retain(|x| x.item != item);
        self.recent.insert(0, Visit { item, at: now_ms() });
        self.recent.truncate(100);
    }
    pub fn rename(&mut self, from: &[u8], to: &[u8]) {
        let old = Item::Key(from.to_vec());
        let new = Item::Key(to.to_vec());
        if self.favorites.contains(&old) {
            self.favorites.retain(|x| x != &old && x != &new);
            self.favorites.insert(0, new.clone());
        }
        self.recent.retain(|x| x.item != old);
        self.visit(new);
    }
    pub fn delete_key(&mut self, key: &[u8]) {
        let item = Item::Key(key.to_vec());
        self.favorites.retain(|x| x != &item);
        self.recent.retain(|x| x.item != item);
    }
}
#[derive(Debug, Default, Clone, Copy)]
pub struct ProfileState {
    pub favorite: bool,
    pub opened: i64,
}

// Profile names may be changed. Reusing an id for another server, DB or
// account must never bring old entries into the new context.
#[derive(Serialize, PartialEq)]
struct Target<'a> {
    mode: desk_core::Mode,
    address: &'a str,
    db: u32,
    user: &'a str,
    tls: bool,
    ssh: Option<(&'a str, &'a str)>,
    sentinel: Option<(&'a str, &'a str)>,
}

fn target(p: &Profile) -> Target<'_> {
    Target {
        mode: p.mode,
        address: &p.address,
        db: p.db,
        user: &p.user,
        tls: p.tls,
        ssh: p.ssh.then_some((&p.jump, &p.ssh_user)),
        sentinel: (p.mode == desk_core::Mode::Sentinel).then_some((&p.service, &p.sentinel_user)),
    }
}

pub fn same_target(a: &Profile, b: &Profile) -> bool {
    a.id == b.id && target(a) == target(b)
}
/// A saved default DB may change while a workspace is still open. This
/// comparison is only for finding its configuration, never a DB's library.
pub fn same_connection(a: &Profile, b: &Profile) -> bool {
    let mut left = target(a);
    left.db = b.db;
    a.id == b.id && left == target(b)
}
impl Store {
    // Versioned learning metadata is independent of connection profiles.
    pub fn learning_progress(&self) -> Result<desk_learning::Progress> {
        let saved: Option<String> = self
            .0
            .query_row(
                "SELECT value FROM preferences WHERE name='learning.v1'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(saved
            .as_deref()
            .map(serde_json::from_str)
            .transpose()?
            .unwrap_or_default())
    }

    pub fn save_learning_progress(&self, progress: &desk_learning::Progress) -> Result<()> {
        self.0.execute(
            "INSERT OR REPLACE INTO preferences(name,value) VALUES ('learning.v1',?1)",
            [serde_json::to_string(progress)?],
        )?;
        Ok(())
    }

    pub fn update_preferences(&self) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT value FROM preferences WHERE name='update.v1'",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_update_preferences(&self, value: &str) -> Result<()> {
        self.0.execute(
            "INSERT OR REPLACE INTO preferences(name,value) VALUES ('update.v1',?1)",
            [value],
        )?;
        Ok(())
    }

    pub fn language(&self) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT value FROM preferences WHERE name='language'",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }
    pub fn set_language(&self, language: &str) -> Result<()> {
        self.0.execute(
            "INSERT OR REPLACE INTO preferences(name,value) VALUES ('language',?1)",
            [language],
        )?;
        Ok(())
    }
    pub fn theme(&self) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row(
                "SELECT value FROM preferences WHERE name='theme'",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }
    pub fn set_theme(&self, theme: &str) -> Result<()> {
        self.0.execute(
            "INSERT OR REPLACE INTO preferences(name,value) VALUES ('theme',?1)",
            [theme],
        )?;
        Ok(())
    }
    pub fn profile_states(&self) -> Result<std::collections::HashMap<String, ProfileState>> {
        let mut stmt = self.0.prepare("SELECT id,favorite,opened FROM workspace")?;
        Ok(stmt
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    ProfileState {
                        favorite: r.get(1)?,
                        opened: r.get(2)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn set_profile_state(&self, id: &str, state: ProfileState) -> Result<()> {
        self.0.execute(
            "INSERT INTO workspace(id,favorite,opened) VALUES(?1,?2,?3)
            ON CONFLICT(id) DO UPDATE SET favorite=excluded.favorite, opened=excluded.opened",
            params![id, state.favorite, state.opened],
        )?;
        Ok(())
    }
    pub fn library(&self, profile: &Profile) -> Result<Library> {
        let data: Option<Vec<u8>> = self
            .0
            .query_row(
                "SELECT library FROM navigation WHERE id=?1 AND target=?2",
                params![profile.id, serde_json::to_vec(&target(profile))?],
                |r| r.get(0),
            )
            .optional()?;
        Ok(match data {
            None => Library::default(),
            Some(bytes) => serde_json::from_slice(&bytes)?,
        })
    }
    pub fn save_library(&self, profile: &Profile, library: &Library) -> Result<()> {
        self.save_db_library(profile, profile.db, library)
    }
    // Validate the saved connection, including its configured default DB.
    // Only the navigation record uses the session's selected DB.
    pub fn save_db_library(&self, profile: &Profile, db: u32, library: &Library) -> Result<()> {
        let mut selected = target(profile);
        selected.db = db;
        let tx = self.0.unchecked_transaction()?;
        let data: String = tx.query_row(
            "SELECT config FROM profiles WHERE id=?1",
            [&profile.id],
            |r| r.get(0),
        )?;
        ensure!(
            same_target(profile, &serde_json::from_str(&data)?),
            tr("连接目标已更改，未保存旧工作区")
        );
        tx.execute(
            "INSERT INTO navigation(id,target,library) VALUES(?1,?2,?3)
            ON CONFLICT(id,target) DO UPDATE SET library=excluded.library",
            params![
                profile.id,
                serde_json::to_vec(&selected)?,
                serde_json::to_vec(library)?
            ],
        )?;
        tx.commit()?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn language_is_independent_of_theme() -> Result<()> {
        let db = Store::init(Connection::open_in_memory()?)?;
        assert_eq!(db.language()?, None);
        db.set_theme("light")?;
        for locale in ["en", "zh-CN"] {
            db.set_language(locale)?;
            assert_eq!(db.language()?.as_deref(), Some(locale));
            assert_eq!(db.theme()?.as_deref(), Some("light"));
        }
        Ok(())
    }
    use super::*;
    #[test]
    fn learning_persists_catalog_ids_without_key_names_values_or_history() -> Result<()> {
        let db = Store::init(Connection::open_in_memory()?)?;
        let mut course = desk_learning::Course::new(db.learning_progress()?);
        course.submit("SET private-key private-value");
        course.progress.favorites.insert("GET".into());
        course.progress.completed.insert(2);
        db.save_learning_progress(&course.progress)?;
        assert_eq!(db.learning_progress()?, course.progress);
        let json: String = db.0.query_row(
            "SELECT value FROM preferences WHERE name='learning.v1'",
            [],
            |r| r.get(0),
        )?;
        assert!(!json.contains("private"));
        Ok(())
    }

    #[test]
    fn search_history_is_bounded_unique_and_backward_compatible() {
        let mut b: Library = serde_json::from_str(r#"{"recent":[],"favorites":[]}"#).unwrap();
        assert!(b.searches.is_empty());
        for i in 0..30 {
            assert!(b.remember_search(&format!("项目{i}")));
        }
        assert!(b.remember_search("项目21"));
        assert!(!b.remember_search("项目21"));
        assert!(!b.remember_search("*"));
        assert!(!b.remember_search("abc\n"));
        assert_eq!(b.searches.len(), 20);
        assert_eq!(b.searches[0], "项目21");
        assert_eq!(b.searches[1], "项目29");
    }
    #[test]
    fn favorites_survive_rename_and_history_clear() {
        let mut b = Library::default();
        let key = Item::Key(vec![0, 255]);
        assert!(b.toggle(key.clone()));
        b.toggle(Item::Folder(b"a:".to_vec()));
        for i in 0..120 {
            b.visit(Item::Key(vec![i]));
        }
        b.visit(key.clone());
        b.visit(key);
        assert_eq!(b.recent.len(), 100);
        b.rename(&[0, 255], b"a:x");
        assert_eq!(b.recent[0].item, Item::Key(b"a:x".to_vec()));
        b.recent.clear();
        assert_eq!(b.favorites.len(), 2);
        b.delete_key(b"a:x");
        assert_eq!(b.favorites, [Item::Folder(b"a:".to_vec())]);
    }
    #[test]
    fn search_history_is_independent_for_shared_endpoints_and_database_numbers() -> Result<()> {
        let store = Store::init(Connection::open_in_memory()?)?;
        let profiles = ["a", "b"].map(|id| Profile {
            id: id.into(),
            ..Profile::local()
        });
        for p in &profiles {
            store.save(p, &Secrets::default())?;
            for index in [0, 1] {
                let mut lib = Library::default();
                lib.remember_search(&format!("{}-{index}*", p.id));
                store.save_db_library(p, index, &lib)?;
            }
        }
        for p in profiles.iter().rev() {
            for db in [1, 0] {
                let view = Profile { db, ..p.clone() };
                assert_eq!(store.library(&view)?.searches, [format!("{}-{db}*", p.id)]);
            }
        }
        Ok(())
    }

    #[test]
    fn changed_default_keeps_navigation_in_the_selected_db() -> Result<()> {
        let store = Store::init(Connection::open_in_memory()?)?;
        let initial = Profile {
            id: "a".into(),
            ..Profile::local()
        };
        let active = Profile {
            db: 2,
            ..initial.clone()
        };
        let edited = Profile {
            db: 1,
            ..initial.clone()
        };
        store.save(&edited, &Secrets::default())?;
        assert!(same_connection(&initial, &edited));
        assert!(!same_target(&initial, &edited));
        for unrelated in [
            Profile {
                id: "b".into(),
                ..edited.clone()
            },
            Profile {
                user: "other".into(),
                ..edited.clone()
            },
            Profile {
                address: "127.0.0.1:6380".into(),
                ..edited.clone()
            },
            Profile {
                tls: true,
                ..edited.clone()
            },
        ] {
            assert!(!same_connection(&initial, &unrelated));
        }
        let mut lib = Library::default();
        lib.toggle(Item::Key(b"key".to_vec()));
        store.save_db_library(&edited, active.db, &lib)?;
        assert_eq!(store.library(&active)?.favorites, lib.favorites);
        assert!(store.library(&initial)?.favorites.is_empty());
        assert!(store.library(&edited)?.favorites.is_empty());
        Ok(())
    }

    #[test]
    fn saved_workspace_is_scoped_and_removed_with_profile() -> Result<()> {
        let db = Store::init(Connection::open_in_memory()?)?;
        let mut p = Profile::local();
        p.id = "one".into();
        db.save(&p, &Secrets::default())?;
        let mut b = Library::default();
        b.visit(Item::Key(vec![0, 255]));
        b.toggle(Item::Folder(b"orders:".to_vec()));
        db.save_library(&p, &b)?;
        db.set_profile_state(
            "one",
            ProfileState {
                favorite: true,
                opened: 4,
            },
        )?;
        db.set_theme("light")?;
        p.name = "new".into();
        db.save(&p, &Secrets::default())?;
        assert!(db.profile_states()?["one"].favorite);
        assert_eq!(db.library(&p)?.recent[0].item, b.recent[0].item);
        assert!(
            db.library(&Profile {
                id: "two".into(),
                ..p.clone()
            })?
            .recent
            .is_empty()
        );
        let mut second = Library::default();
        second.remember_search("events");
        db.save_db_library(&p, 2, &second)?;
        let switched = Profile { db: 2, ..p.clone() };
        assert_eq!(db.library(&switched)?.searches, ["events"]);
        assert!(db.library(&p)?.searches.is_empty());
        assert_eq!(db.list()?[0].db, 0);
        let old = p.clone();
        p.db = 1;
        db.save(&p, &Secrets::default())?;
        assert!(db.library(&p)?.recent.is_empty());
        assert!(db.save_library(&old, &b).is_err());
        let mut other = Library::default();
        other.visit(Item::Query("GET currency".into()));
        db.save_library(&p, &other)?;
        db.save(&old, &Secrets::default())?;
        assert_eq!(db.library(&old)?.favorites, b.favorites);
        assert_eq!(db.library(&old)?.recent[0].item, b.recent[0].item);
        assert_eq!(db.library(&p)?.recent[0].item, other.recent[0].item);
        assert!(db.profile_states()?["one"].favorite);
        db.delete(&old)?;
        assert!(db.library(&old)?.favorites.is_empty());
        assert!(db.library(&p)?.recent.is_empty());
        assert!(db.profile_states()?.is_empty());
        assert_eq!(db.theme()?.as_deref(), Some("light"));
        Ok(())
    }
}

// This is the complete on-disk schema of a write receipt. Command arguments,
// Redis replies, error strings, values and undo payloads never enter this type.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum WriteState {
    Success,
    Failed,
    Unknown,
    Partial,
}
impl WriteState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Success => tr("成功"),
            Self::Failed => tr("失败"),
            Self::Unknown => tr("结果未知"),
            Self::Partial => tr("部分完成"),
        }
    }
}
pub const HISTORY_LIMIT: usize = 200;
const KEEP_MS: i64 = 30 * 86_400_000;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Receipt {
    pub id: i64,
    pub at: i64,
    pub db: u32,
    pub operation: String,
    pub scope: String,
    pub state: WriteState,
    pub outcome: String,
}
impl Store {
    pub fn write_receipt(&self, p: &Profile, r: &Receipt) -> Result<()> {
        ensure!(p.db == r.db, tr("记录的数据库不一致"));
        let tx = self.0.unchecked_transaction()?;
        let target = serde_json::to_vec(&target(p))?;
        tx.execute("INSERT OR REPLACE INTO operations(profile,target,seq,at,summary) VALUES(?1,?2,?3,?4,?5)",
           params![p.id,target,r.id,r.at,serde_json::to_vec(r)?])?;
        tx.execute("DELETE FROM operations WHERE profile=?1 AND target=?2 AND seq IN
          (SELECT seq FROM operations WHERE profile=?1 AND target=?2 ORDER BY seq DESC LIMIT -1 OFFSET ?3)",
          params![p.id,target,HISTORY_LIMIT as i64])?;
        tx.commit()?;
        Ok(())
    }
    pub(super) fn expire_receipts(&self) -> Result<()> {
        self.0
            .execute("DELETE FROM operations WHERE at<?1", [now_ms() - KEEP_MS])?;
        Ok(())
    }
    pub fn receipts(&self, p: &Profile) -> Result<Vec<Receipt>> {
        self.expire_receipts()?;
        let mut q=self.0.prepare("SELECT summary FROM operations WHERE profile=?1 AND target=?2 ORDER BY seq DESC LIMIT ?3")?;
        let data = q.query_map(
            params![p.id, serde_json::to_vec(&target(p))?, HISTORY_LIMIT as i64],
            |row| row.get::<_, Vec<u8>>(0),
        )?;
        data.map(|row| Ok(serde_json::from_slice(&row?)?)).collect()
    }
    pub fn clear_receipts(&self, p: &Profile) -> Result<()> {
        self.0.execute(
            "DELETE FROM operations WHERE profile=?1 AND target=?2",
            params![p.id, serde_json::to_vec(&target(p))?],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod receipt_tests {
    use super::*;
    #[test]
    fn receipt_retention_and_scope() -> Result<()> {
        let db = Store::init(Connection::open_in_memory()?)?;
        let mut p = Profile::local();
        p.id = "qa".into();
        db.save(&p, &Secrets::default())?;
        let mut r = Receipt {
            id: 0,
            at: now_ms(),
            db: 0,
            operation: "修改".into(),
            scope: "key".into(),
            state: WriteState::Unknown,
            outcome: String::new(),
        };
        for i in 0..205 {
            r.id = i;
            db.write_receipt(&p, &r)?;
        }
        r.state = WriteState::Success;
        db.write_receipt(&p, &r)?;
        let rows = db.receipts(&p)?;
        assert_eq!(rows.len(), 200);
        assert_eq!(rows[0].state, WriteState::Success);
        assert_eq!(rows[199].id, 5);
        let mut other = p.clone();
        other.user = "different".into();
        assert!(db.receipts(&other)?.is_empty());
        other = p.clone();
        other.db = 1;
        r.db = 1;
        db.write_receipt(&other, &r)?;
        db.clear_receipts(&p)?;
        assert!(db.receipts(&p)?.is_empty());
        assert_eq!(db.receipts(&other)?.len(), 1);
        r.at -= KEEP_MS + 10;
        db.write_receipt(&other, &r)?;
        assert!(db.receipts(&other)?.is_empty());
        db.write_receipt(&p, &rows[0])?;
        db.delete(&p)?;
        assert!(db.receipts(&p)?.is_empty());
        Ok(())
    }
}
