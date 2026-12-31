mod common;
use anyhow::Result;
use common::TestNode;
use desk_redis_client::{Outcome, Progress};
use desk_session::{Event, Request as R, Transfer};
use std::{sync::Arc, time::Duration};
use tokio::runtime::Runtime;
impl TestNode {
    fn preview(&self, dest: &Self, keys: &[&str], name: &str, keep: bool) -> Result<Box<Transfer>> {
        let Event::CopyReady(plan) = self.ask(R::PrepareCopy(
            dest.worker.copy_destination(2)?,
            keys.iter().map(|s| s.as_bytes().to_vec()).collect(),
            name.into(),
            keep,
            Arc::default(),
        ))?
        else {
            panic!()
        };
        Ok(plan)
    }
}
#[test]
#[ignore = "requires redis-server on PATH"]
fn transfer_only_writes_the_reviewed_snapshot() -> Result<()> {
    let rt = Runtime::new()?;
    let a = TestNode::launch(&rt, false)?;
    let b = TestNode::launch(&rt, true)?;
    a.cmd("HSET profile name Lin city 杭州")?;
    a.cmd("PEXPIRE profile 90000")?;
    a.cmd("SET other hello")?;
    let preview = || a.preview(&b, &["profile", "other", "missing"], "qa:", true);
    let plan = preview()?;
    assert_eq!(plan.target().db, 2);
    assert_eq!(plan.items()[0].kind, "hash");
    assert!(plan.items()[0].expires_at_ms.is_some());
    assert!(plan.items()[2].skip.is_some());
    assert!(a.ask(R::Copy(plan, Arc::default(), false, true)).is_err());
    assert!(
        a.ask(R::Copy(preview()?, Arc::default(), true, false))
            .is_err()
    );
    assert!(matches!(b.ask(R::SelectDb(2))?, Event::SelectedDb(Ok(2))));
    assert_eq!(b.cmd("DBSIZE")?, "0");
    let plan = preview()?;
    b.ask(R::Lock(false))?;
    b.cmd("SET qa:other preserved")?;
    b.ask(R::Lock(true))?;
    a.cmd("HSET profile city 上海")?;
    let Event::Finished(report) = a.ask(R::Copy(plan, Arc::default(), true, true))? else {
        panic!()
    };
    assert_eq!(report.items.len(), 3);
    assert!(matches!(report.items[0].1, Outcome::Copied));
    assert!(matches!(report.items[1].1, Outcome::Skipped(_)));
    assert_eq!(b.cmd("GET qa:other")?, "preserved");
    assert_eq!(b.cmd("HGET qa:profile city")?, "杭州");
    assert_eq!(a.cmd("HGET profile city")?, "上海");
    assert!(matches!(
        b.ask(R::Ttl(b"qa:profile".to_vec()))?,
        Event::Ttl(_, 1..=90000)
    ));
    assert!(b.cmd("SET unsafe value").is_err());
    assert!(preview()?.items()[0].skip.is_some());
    let renamed = a.preview(&b, &["profile"], "permanent", false)?;
    a.ask(R::Copy(renamed, Arc::default(), true, true))?;
    assert!(matches!(
        b.ask(R::Ttl(b"permanent".to_vec()))?,
        Event::Ttl(_, -1)
    ));
    a.cmd("SET short timer PX 400")?;
    let expiring = a.preview(&b, &["short"], "expired", false)?;
    assert!(expiring.items()[0].expires_at_ms.is_some());
    std::thread::sleep(Duration::from_millis(450));
    let Event::Finished(r) = a.ask(R::Copy(expiring, Arc::default(), true, true))? else {
        panic!()
    };
    assert!(matches!(r.items[0].1, Outcome::Skipped(_)));
    assert_eq!(b.cmd("EXISTS expired")?, "0");
    let stop = Arc::new(Progress::default());
    stop.cancel();
    let stopped = a.preview(&b, &["other"], "stopped", true)?;
    let Event::Finished(r) = a.ask(R::Copy(stopped, stop, true, true))? else {
        panic!()
    };
    assert!(r.items.is_empty());
    assert_eq!(b.cmd("EXISTS stopped")?, "0");
    let stale = a.preview(&b, &["other"], "stale", true)?;
    b.ask(R::Disconnect)?;
    assert!(!stale.current());
    assert!(a.ask(R::Copy(stale, Arc::default(), true, true)).is_err());
    Ok(())
}
