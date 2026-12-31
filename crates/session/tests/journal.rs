mod common;
use anyhow::Result;
use common::TestNode;
use desk_redis_client::{Action, Change, Expiry, Publication, Saved, Verification};
use desk_session::{Event, History, Request as R};
use desk_storage::WriteState;
use tokio::runtime::Runtime;
fn list(n: &TestNode) -> Result<History> {
    let Event::History(r) = n.ask(R::History)? else {
        panic!()
    };
    r
}
fn check(n: &TestNode, id: i64) -> Result<Verification> {
    let Event::Verified(got, r) = n.ask(R::Verify(id))? else {
        panic!()
    };
    assert_eq!(got, id);
    r
}
fn restore(n: &TestNode, id: i64) -> Result<Vec<u8>> {
    let Event::Restored(r) = n.ask(R::Restore(id, true))? else {
        panic!()
    };
    r.map(|(key, _)| key)
}
fn write(n: &TestNode, m: Change) -> Result<i64> {
    let Event::Saved(Saved::Done | Saved::Ttl(_) | Saved::Emptied) = n.ask(R::Save(m, true))?
    else {
        panic!()
    };
    let history = list(n)?;
    let row = &history.rows[0];
    assert_eq!(row.receipt.state, WriteState::Success);
    assert!(row.available, "{}", row.reason);
    Ok(row.receipt.id)
}
fn change(action: Action) -> Change {
    Change::for_key(b"order:1".to_vec(), "string".into(), action)
}
#[test]
#[ignore = "requires redis-server on PATH"]
fn restore_edits_and_deletion_preserves_absolute_ttl_and_prevents_overwrites() -> Result<()> {
    let rt = Runtime::new()?;
    let n = TestNode::launch(&rt, false)?;
    n.cmd("SET order:1 original PX 45000")?;
    let until = n.cmd("PEXPIRETIME order:1")?;
    let mut m = change(Action::Update);
    m.original = Some("original".into());
    m.text = "edited".into();
    let id = write(&n, m)?;
    assert!(check(&n, id)?.can_restore);
    assert!(matches!(
        n.ask(R::Restore(id, false))?,
        Event::Restored(Err(_))
    ));
    assert_eq!(n.cmd("GET order:1")?, "edited");
    n.cmd("PERSIST order:1")?;
    let v = check(&n, id)?;
    assert_eq!(v.value_matches, Some(true));
    assert_eq!(v.expiry_matches, Some(false));
    assert!(restore(&n, id).is_err());
    n.cmd(&format!("PEXPIREAT order:1 {until}"))?;
    assert_eq!(restore(&n, id)?, b"order:1");
    let again = check(&n, list(&n)?.rows[0].receipt.id)?;
    assert_eq!(again.value_matches, Some(true));
    assert!(!again.can_restore);
    assert_eq!(again.previews.unwrap()[2], "\"original\"");
    assert!(restore(&n, id).is_err());
    assert_eq!(n.cmd("GET order:1")?, "original");
    assert_eq!(n.cmd("PEXPIRETIME order:1")?, until);
    let del = write(&n, change(Action::Delete))?;
    assert!(check(&n, del)?.can_restore);
    n.cmd("SET order:1 younger")?;
    assert!(!check(&n, del)?.can_restore);
    assert!(restore(&n, del).is_err());
    assert_eq!(n.cmd("GET order:1")?, "younger");
    let del = write(&n, change(Action::Delete))?;
    restore(&n, del)?;
    assert_eq!(n.cmd("GET order:1")?, "younger");
    let ttl = write(&n, change(Action::Expire(Expiry::After(80))))?;
    assert!(check(&n, ttl)?.can_restore);
    restore(&n, ttl)?;
    assert_eq!(n.cmd("TTL order:1")?, "-1");
    Ok(())
}
#[test]
#[ignore = "requires redis-server on PATH"]
fn scope_redaction_production_and_clear() -> Result<()> {
    let rt = Runtime::new()?;
    let n = TestNode::launch(&rt, true)?;
    n.cmd("GET order:1")?;
    assert!(list(&n)?.rows.is_empty());
    n.ask(R::Lock(false))?;
    n.cmd("SET order:1 private-value")?;
    n.ask(R::Publish(
        Publication {
            channel: "private-channel".into(),
            body: "private-body".into(),
        },
        true,
    ))?;
    let id = write(&n, change(Action::Delete))?;
    let h = list(&n)?;
    assert!(!h.persistent);
    assert_eq!(h.rows.len(), 3);
    for r in h.rows {
        assert!(!format!("{:?}", r.receipt).contains("private"));
    }
    n.ask(R::Lock(true))?;
    assert!(check(&n, id)?.can_restore);
    assert!(restore(&n, id).is_err());
    assert_eq!(n.cmd("EXISTS order:1")?, "0");
    n.ask(R::SelectDb(1))?;
    n.ask(R::Lock(false))?;
    assert!(list(&n)?.rows.is_empty());
    assert!(check(&n, id).is_err());
    assert!(restore(&n, id).is_err());
    assert_eq!(list(&n)?.rows[0].receipt.state, WriteState::Failed);
    n.ask(R::ClearReceipts(true))?;
    n.ask(R::SelectDb(0))?;
    n.ask(R::Lock(false))?;
    assert!(check(&n, id)?.can_restore);
    assert!(matches!(
        n.ask(R::ClearReceipts(false))?,
        Event::History(Err(_))
    ));
    n.ask(R::ClearReceipts(true))?;
    assert!(list(&n)?.rows.is_empty());
    assert!(check(&n, id).is_err());
    assert!(restore(&n, id).is_err());
    Ok(())
}
#[test]
#[ignore = "requires redis-server on PATH"]
fn collection_conflict_creation_expired_and_oversize() -> Result<()> {
    let rt = Runtime::new()?;
    let n = TestNode::launch(&rt, false)?;
    n.cmd("HSET order:1 a 1 b 2")?;
    let mut h = Change::for_key(b"order:1".to_vec(), "hash".into(), Action::Update);
    h.field = "a".into();
    h.original = Some("1".into());
    h.text = "3".into();
    let id = write(&n, h.clone())?;
    assert!(matches!(
        n.ask(R::Save(h, true))?,
        Event::Saved(Saved::Changed(_))
    ));
    assert_eq!(list(&n)?.rows[0].receipt.state, WriteState::Failed);
    assert!(check(&n, id)?.can_restore);
    n.cmd("HSET order:1 b concurrent")?;
    assert!(restore(&n, id).is_err());
    assert_eq!(n.cmd("HGET order:1 b")?, "concurrent");
    n.cmd("DEL order:1")?;
    let mut m = change(Action::Create);
    m.text = "new".into();
    let id = write(&n, m)?;
    restore(&n, id)?;
    assert_eq!(n.cmd("EXISTS order:1")?, "0");
    n.cmd("SET order:1 old PX 350")?;
    let id = write(&n, change(Action::Delete))?;
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(!check(&n, id)?.can_restore);
    assert!(restore(&n, id).is_err());
    assert_eq!(n.cmd("EXISTS order:1")?, "0");
    n.cmd("SETRANGE order:1 1100000 x")?;
    n.ask(R::Save(change(Action::Delete), true))?;
    assert!(!list(&n)?.rows[0].available);
    assert_eq!(n.cmd("EXISTS order:1")?, "0");
    Ok(())
}

// Drop just the response to a committed transaction on this private fixture.
// A separate connection observes the server and checks for unintended replays.
#[test]
#[ignore = "requires redis-server on PATH"]
fn lost_commit_reply_can_be_checked_without_replaying_the_write() -> Result<()> {
    use desk_core::Secrets;
    use desk_session::Worker;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };
    let rt = Runtime::new()?;
    let n = TestNode::launch(&rt, false)?;
    n.cmd("SET order:1 original")?;
    let origin = n.profile.address.clone();
    let password = format!("qa-{}", origin.split_once(':').unwrap().1);
    let listener = rt.block_on(TcpListener::bind("127.0.0.1:0"))?;
    let mut p = n.profile.clone();
    p.address = listener.local_addr()?.to_string();
    let commits = Arc::new(AtomicUsize::new(0));
    let counter = commits.clone();
    let relay = rt.spawn(async move {
        while let Ok((mut front, _)) = listener.accept().await {
            let addr = origin.clone();
            let counter = counter.clone();
            tokio::spawn(async move {
                let mut back = TcpStream::connect(addr).await?;
                let (mut input, mut output) = ([0; 8192], [0; 8192]);
                let mut tail = Vec::new();
                let mut drop_reply = false;
                loop {
                    tokio::select! {
                        result=front.read(&mut input)=>{
                            let len=result?;
                            if len==0{break;}
                            tail.extend_from_slice(&input[..len]);
                            if tail.windows(6).any(|b|b==b"EXEC\r\n"){
                                drop_reply=counter.fetch_add(1,Ordering::SeqCst)==0;
                            }
                            tail=tail[tail.len().saturating_sub(5)..].to_vec();
                            back.write_all(&input[..len]).await?;
                        }
                        result=back.read(&mut output)=>{
                            let len=result?;
                            if len==0{break;}
                            if drop_reply {
                                // Wait for the EXEC array, even if +QUEUED was sent separately.
                                if output[..len].contains(&b'*'){break;}
                            }else{front.write_all(&output[..len]).await?;}
                        }
                    }
                }
                Ok::<(), std::io::Error>(())
            });
        }
    });
    let (worker, rx) = Worker::start(&rt);
    let ask = |r| -> Result<Event> {
        worker.send(r, None)?;
        rx.recv_blocking()?.result
    };
    ask(R::Connect(
        p,
        Some(Secrets {
            password,
            ..Default::default()
        }),
    ))?;
    let mut edit = change(Action::Update);
    edit.original = Some("original".into());
    edit.text = "edited".into();
    assert!(ask(R::Save(edit, true)).is_err());
    assert_eq!(n.cmd("GET order:1")?, "edited");
    let Event::History(data) = ask(R::History)? else {
        panic!()
    };
    let h = data?;
    assert_eq!(h.rows.len(), 1);
    let row = &h.rows[0];
    assert_eq!(row.receipt.state, WriteState::Unknown);
    assert!(row.available && !row.restorable);
    let id = row.receipt.id;
    let Event::Verified(_, v) = ask(R::Verify(id))? else {
        panic!()
    };
    let v = v?;
    assert_eq!(v.value_matches, Some(true));
    assert_eq!(v.expiry_matches, Some(true));
    assert!(!v.can_restore);
    n.cmd("SET order:1 later")?;
    let Event::Verified(_, v) = ask(R::Verify(id))? else {
        panic!()
    };
    assert_eq!(v?.value_matches, Some(false));
    assert_eq!(n.cmd("GET order:1")?, "later");
    assert!(matches!(
        ask(R::Restore(id, true))?,
        Event::Restored(Err(_))
    ));
    // One original EXEC plus the two read-only verification transactions.
    assert_eq!(commits.load(Ordering::SeqCst), 3);
    relay.abort();
    Ok(())
}

#[test]
#[ignore = "requires redis-server on PATH"]
fn automatic_reconnect_keeps_snapshots_relocks_and_does_not_restore_automatically() -> Result<()> {
    let rt = Runtime::new()?;
    let n = TestNode::launch(&rt, true)?;
    n.ask(R::Lock(false))?;
    n.cmd("SET order:1 important")?;
    let original = write(&n, change(Action::Delete))?;
    // Only the two sockets of this private test process use this server.
    n.cmd("CLIENT KILL TYPE normal SKIPME yes")?;
    assert!(matches!(n.ask(R::Tick(None))?, Event::Lost(_)));
    assert!(matches!(
        n.rx.recv_blocking()?.result?,
        Event::Connected(..)
    ));
    assert!(check(&n, original)?.can_restore);
    assert!(restore(&n, original).is_err());
    assert_eq!(n.cmd("EXISTS order:1")?, "0");
    n.ask(R::Lock(false))?;
    restore(&n, original)?;
    assert_eq!(n.cmd("GET order:1")?, "important");
    Ok(())
}
#[test]
#[ignore = "requires redis-server on PATH"]
fn script_failure_and_batch_skips_keep_only_counts() -> Result<()> {
    use desk_redis_client::{Operation, Progress, Target};
    let rt = Runtime::new()?;
    let n = TestNode::launch(&rt, false)?;
    let script = desk_session::Script::parse(
        "SET mixed private-string\nHSET mixed a private-string",
        true,
    )?;
    n.ask(R::Script(script, true))?;
    let row = &list(&n)?.rows[0].receipt;
    assert_eq!(row.state, WriteState::Partial);
    assert!(!format!("{row:?}").contains("private-string"));
    let keys = ["mixed", "missing"]
        .into_iter()
        .map(|k| Target {
            key: k.as_bytes().to_vec(),
            kind: "string".into(),
        })
        .collect();
    n.ask(R::Bulk(
        Operation::Delete(keys),
        std::sync::Arc::new(Progress::default()),
        true,
    ))?;
    let history = list(&n)?;
    assert_eq!(history.rows[0].receipt.state, WriteState::Partial);
    assert!(!history.rows[0].available);
    assert!(history.rows[0].receipt.outcome.contains("1 / 2"));
    Ok(())
}
