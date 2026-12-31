mod common;
use anyhow::Result;
use common::TestNode;
use desk_redis_client::{
    Inbox, Publication, Settlement, StreamChange, StreamPage, StreamQuery, Topic,
};
use desk_session::{Event, Request as R};
use std::time::Duration;
use tokio::runtime::Runtime;
fn topic(s: &str, pattern: bool, add: bool) -> R {
    R::Listen(
        Topic {
            name: s.into(),
            pattern,
        },
        add,
    )
}
fn publish(s: &str, confirmed: bool) -> R {
    R::Publish(
        Publication {
            channel: "orders:new".into(),
            body: s.into(),
        },
        confirmed,
    )
}
fn await_messages(inbox: &Inbox, n: u64) {
    for _ in 0..100 {
        if inbox.pending().0 >= n {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("expected {n} messages, received {:?}", inbox.pending())
}
#[test]
#[ignore = "requires redis-server on PATH"]
fn subscriptions_are_isolated_and_console_remains_available() -> Result<()> {
    let rt = Runtime::new()?;
    let a = TestNode::launch(&rt, false)?;
    let b = TestNode::launch(&rt, true)?;
    let Event::Listening(Ok(Some(sub))) = a.ask(topic("orders:new", false, true))? else {
        panic!()
    };
    let Event::Listening(Ok(Some(other))) = b.ask(topic("orders:*", true, true))? else {
        panic!()
    };
    assert!(matches!(
        a.ask(topic("orders:new", false, true))?,
        Event::Listening(Err(_))
    ));
    assert_eq!(a.cmd("PING")?, "PONG");
    assert!(matches!(
        b.ask(publish("locked", true))?,
        Event::Published(Err(_))
    ));
    assert!(matches!(
        a.ask(publish("unchecked", false))?,
        Event::Published(Err(_))
    ));
    assert!(matches!(
        a.ask(publish("中文\n测试", true))?,
        Event::Published(Ok(1))
    ));
    await_messages(&sub.inbox, 1);
    let (items, dropped, closed) = sub.inbox.drain();
    assert!(!closed && dropped == 0);
    assert_eq!(items[0].data, "中文\n测试".as_bytes());
    assert_eq!(items[0].pattern, None);
    assert_eq!(other.inbox.pending(), (0, false));
    assert!(
        matches!(a.ask(topic("orders:*",true,true))?,Event::Listening(Ok(Some(s))) if s.topics.len()==2)
    );
    assert!(
        matches!(a.ask(topic("orders:new",false,false))?,Event::Listening(Ok(Some(s))) if s.topics.len()==1)
    );
    assert!(matches!(a.ask(R::SelectDb(2))?, Event::SelectedDb(Ok(2))));
    assert!(matches!(
        a.ask(publish("next", true))?,
        Event::Published(Ok(1))
    ));
    await_messages(&sub.inbox, 1);
    let items = sub.inbox.drain().0;
    assert_eq!(items[0].channel, b"orders:new");
    assert_eq!(items[0].pattern.as_deref(), Some("orders:*"));
    assert!(matches!(
        a.ask(topic("orders:*", true, false))?,
        Event::Listening(Ok(None))
    ));
    assert!(sub.inbox.pending().1);
    assert!(matches!(
        a.ask(publish("after", true))?,
        Event::Published(Ok(0))
    ));
    b.ask(R::Lock(false))?;
    assert!(matches!(
        b.ask(publish("b", true))?,
        Event::Published(Ok(1))
    ));
    await_messages(&other.inbox, 1);
    b.ask(R::Disconnect)?;
    assert!(other.inbox.pending().1);
    Ok(())
}
fn page(node: &TestNode, q: StreamQuery) -> Result<Box<StreamPage>> {
    let Event::Stream(page) = node.ask(R::Stream(q))? else {
        panic!()
    };
    page
}
#[test]
#[ignore = "requires redis-server on PATH"]
fn stream_settlement_guards_owner_db_idle_and_production() -> Result<()> {
    let rt = Runtime::new()?;
    let a = TestNode::launch(&rt, true)?;
    a.ask(R::Lock(false))?;
    a.cmd("XGROUP CREATE jobs g 0 MKSTREAM")?;
    for i in 1..=53 {
        a.cmd(&format!("XADD jobs {i}-0 task t{i}"))?;
    }
    a.cmd("XREADGROUP GROUP g lin COUNT 52 STREAMS jobs >")?;
    a.cmd("XGROUP CREATE jobs archive $")?;
    let query = StreamQuery {
        key: b"jobs".to_vec(),
        ..Default::default()
    };
    let initial = page(&a, query.clone())?;
    assert_eq!(initial.selected().unwrap().name, b"g");
    assert_eq!(initial.selected().unwrap().pending, 52);
    let empty = page(
        &a,
        StreamQuery {
            group: Some(b"archive".to_vec()),
            ..query.clone()
        },
    )?;
    assert!(empty.entries.is_empty());
    assert_eq!(initial.entries.len(), 50);
    assert_eq!(initial.consumers[0].pending, 52);
    assert_eq!(initial.next.as_deref(), Some("51-0"));
    let mut next = initial.query.clone();
    next.start = initial.next.clone();
    let tail = page(&a, next)?;
    assert_eq!(tail.entries.len(), 2);
    assert_eq!(tail.entries[0].id, "51-0");
    assert!(
        matches!(a.ask(R::Entry(b"jobs".to_vec(),"1-0".into()))?,Event::Entry(_,Ok(t)) if t.contains("t1"))
    );
    let mut m = StreamChange {
        db: 0,
        key: b"jobs".to_vec(),
        group: b"g".to_vec(),
        entries: initial.entries[..2].to_vec(),
        action: Settlement::Ack,
    };
    a.ask(R::Lock(true))?;
    assert!(matches!(
        a.ask(R::Settle(m.clone(), true))?,
        Event::Settled(Err(_))
    ));
    a.ask(R::Lock(false))?;
    assert!(matches!(
        a.ask(R::Settle(m.clone(), false))?,
        Event::Settled(Err(_))
    ));
    m.action = Settlement::Claim {
        target: "wu".into(),
        min_idle_ms: 60000,
    };
    assert!(matches!(
        a.ask(R::Settle(m.clone(), true))?,
        Event::Settled(Err(_))
    ));
    m.action = Settlement::Claim {
        target: "wu".into(),
        min_idle_ms: 0,
    };
    let Event::Settled(n) = a.ask(R::Settle(m.clone(), true))? else {
        panic!()
    };
    assert_eq!(n?, 2);
    m.action = Settlement::Ack;
    m.entries[0] = initial.entries[2].clone();
    assert!(matches!(
        a.ask(R::Settle(m.clone(), true))?,
        Event::Settled(Err(_))
    ));
    let only = page(
        &a,
        StreamQuery {
            consumer: Some(b"wu".to_vec()),
            ..initial.query.clone()
        },
    )?;
    assert_eq!(only.selected().unwrap().pending, 52);
    assert_eq!(only.entries.len(), 2);
    assert_eq!(only.entries[0].owner, b"wu");
    m.entries = only.entries.clone();
    let Event::Settled(n) = a.ask(R::Settle(m.clone(), true))? else {
        panic!()
    };
    assert_eq!(n?, 2);
    // A second delivery to the same owner must invalidate an old ACK too.
    m.entries = initial.entries[2..4].to_vec();
    // Redis 5.0.0 does not increment the delivery count on XCLAIM.
    // Re-read the pending entry as the same consumer to trigger real redelivery.
    a.cmd("XREADGROUP GROUP g lin COUNT 1 STREAMS jobs 3-0")?;
    assert!(matches!(
        a.ask(R::Settle(m.clone(), true))?,
        Event::Settled(Err(_))
    ));
    let changed = page(&a, query.clone())?;
    assert_eq!(changed.entries[1].deliveries, 2);
    assert_eq!(changed.selected().unwrap().pending, 50);
    assert_eq!(a.cmd("XLEN jobs")?, "53");
    assert!(matches!(a.ask(R::SelectDb(1))?, Event::SelectedDb(Ok(1))));
    a.ask(R::Lock(false))?;
    m.entries = initial.entries[3..4].to_vec();
    assert!(matches!(a.ask(R::Settle(m, true))?, Event::Settled(Err(_))));
    assert!(page(&a, query).is_err());
    Ok(())
}
