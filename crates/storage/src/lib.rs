//! Profile metadata and workspace navigation go to SQLite. Passwords are stored in one OS entry per profile.
use anyhow::{Context, Result, ensure};
use desk_core::i18n::tr;
use desk_core::{Profile, Secrets};
use keyring::{Entry, Error};
use rusqlite::{Connection, params};

mod workspace;
pub use workspace::*;

pub struct Store(Connection);
impl Store {
    pub fn open() -> Result<Self> {
        let dir = dirs::data_local_dir()
            .context(tr("找不到用户数据目录"))?
            .join("RedisDesk");
        std::fs::create_dir_all(&dir)?;
        Self::init(Connection::open(dir.join("profiles.sqlite3"))?)
    }
    fn init(db: Connection) -> Result<Self> {
        db.execute_batch(
            "PRAGMA foreign_keys=ON;
             CREATE TABLE IF NOT EXISTS profiles(id TEXT PRIMARY KEY, config TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS preferences(name TEXT PRIMARY KEY,value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS workspace(
                id TEXT PRIMARY KEY REFERENCES profiles(id) ON DELETE CASCADE,
                favorite INTEGER NOT NULL DEFAULT 0, opened INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS operations(
                profile TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
                target BLOB NOT NULL, seq INTEGER NOT NULL, at INTEGER NOT NULL,
                summary BLOB NOT NULL, PRIMARY KEY(profile,target,seq)
             );
             CREATE TABLE IF NOT EXISTS navigation(
                id TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
                target BLOB NOT NULL, library BLOB NOT NULL, PRIMARY KEY(id,target)
             );",
        )?;
        let store = Self(db);
        store.expire_receipts()?;
        Ok(store)
    }
    pub fn list(&self) -> Result<Vec<Profile>> {
        let mut stmt = self
            .0
            .prepare("SELECT config FROM profiles ORDER BY rowid")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|r| Ok(serde_json::from_str(&r?)?)).collect()
    }
    pub fn save(&self, p: &Profile, s: &Secrets) -> Result<()> {
        p.validate()?;
        ensure!(!p.id.is_empty(), tr("缺少配置 ID"));
        let old = self.list()?.into_iter().find(|x| x.id == p.id);
        if p.remember {
            let encoded = serde_json::to_string(&[
                s.password.as_str(),
                if p.ssh { &s.ssh } else { "" },
                if p.mode == desk_core::Mode::Sentinel {
                    &s.sentinel
                } else {
                    ""
                },
            ])?;
            Self::entry(p)?
                .set_password(&encoded)
                .context(tr("系统凭据库写入失败，可取消记住密码后再试"))?;
        } else if old.as_ref().is_some_and(|x| x.remember) {
            Self::forget(p)?;
        }
        self.0.execute("INSERT INTO profiles(id,config) VALUES (?1,?2) ON CONFLICT(id) DO UPDATE SET config=excluded.config",params![p.id,serde_json::to_string(p)?])?;
        Ok(())
    }
    fn entry(p: &Profile) -> Result<Entry> {
        Ok(Entry::new("RedisDesk", &p.id)?)
    }
    pub fn read(p: &Profile) -> Result<Secrets> {
        if !p.remember {
            return Ok(Secrets::default());
        }
        let raw = Self::entry(p)?
            .get_password()
            .context(tr("系统凭据不可用，请重新输入密码"))?;
        let [password, ssh, sentinel]: [String; 3] = serde_json::from_str(&raw)?;
        Ok(Secrets {
            password,
            ssh,
            sentinel,
        })
    }
    fn forget(p: &Profile) -> Result<()> {
        match Self::entry(p)?.delete_credential() {
            Ok(()) | Err(Error::NoEntry) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
    pub fn delete(&self, p: &Profile) -> Result<()> {
        if p.remember {
            Self::forget(p)?;
        }
        self.0
            .execute("DELETE FROM profiles WHERE id=?1", [&p.id])?;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_roundtrip() -> Result<()> {
        let store = Store::init(Connection::open_in_memory()?)?;
        let mut p = Profile::local();
        p.id = "test".into();
        store.save(
            &p,
            &Secrets {
                password: "do-not-save".into(),
                ..Default::default()
            },
        )?;
        let raw: String = store
            .0
            .query_row("SELECT config FROM profiles", [], |r| r.get(0))?;
        assert!(!raw.contains("do-not-save"));
        p.name = "改名".into();
        store.save(&p, &Secrets::default())?;
        assert_eq!(store.list()?[0].name, "改名");
        store.delete(&p)?;
        assert!(store.list()?.is_empty());
        Ok(())
    }
}
