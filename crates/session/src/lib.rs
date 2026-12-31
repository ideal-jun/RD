//! A serial command lane keeps UI actions, temporary unlocks and Redis state together.
use anyhow::{Context, Result, bail, ensure};
use desk_core::i18n::tr;
use desk_core::tf;
use desk_core::{Guard, Profile, Risk, Secrets, risk};
use desk_redis_client::{Archive, KeyFilter, Operation, Progress, Report};
use desk_redis_client::{
    Batch, Change, Client, Document, MemberMode, Metrics, Saved, Scan, SlowEntry,
};
use desk_redis_client::{Peer, PeerList, Survey, SurveyOptions, SurveyProgress};
use desk_storage::Store;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use tokio::{runtime::Runtime, sync::watch};

use desk_redis_client::{
    Publication, StreamChange, StreamPage, StreamQuery, Subscriber, Subscription, Topic,
};
mod journal;
use desk_redis_client::{Verification, WriteTrace};
pub use journal::{History, JournalRow};
mod script;
mod transfer;
pub use script::{CommandRecord, ConsoleReport, Script, ScriptProgress};
pub use transfer::{Destination, DestinationRequest, Transfer};

pub enum Request {
    Profiles,
    Edit(Profile),
    Store(Profile, Secrets),
    Remove(Profile),
    Connect(Profile, Option<Secrets>),
    Test(Profile, Secrets),
    Disconnect,
    Databases,
    SelectDb(u32),
    Lock(bool),
    Scan(String, Scan, KeyFilter),
    Lookup(Vec<u8>, KeyFilter),
    KeyStats(Vec<Vec<u8>>),
    Inspect(std::path::PathBuf),
    Destination(DestinationRequest),
    PrepareCopy(Destination, Vec<Vec<u8>>, String, bool, Arc<Progress>),
    Copy(Box<Transfer>, Arc<Progress>, bool, bool),
    Bulk(Operation, Arc<Progress>, bool),
    Get(Vec<u8>, u64, String, MemberMode),
    Ttl(Vec<u8>),
    Save(Change, bool),
    Command(String, bool),
    Script(Script, bool),
    Tick(Option<Vec<u8>>),
    Logs,
    History,
    Verify(i64),
    Restore(i64, bool),
    ClearReceipts(bool),
    Survey(SurveyOptions, Arc<SurveyProgress>),
    Listen(Topic, bool),
    Publish(Publication, bool),
    Stream(StreamQuery),
    Entry(Vec<u8>, String),
    Settle(StreamChange, bool),
    Clients,
    CloseClient(Peer, bool),
}
pub enum Event {
    Profiles(Vec<Profile>),
    Edit(Profile, Secrets),
    Connected(Profile, String),
    Disconnected,
    Databases(desk_redis_client::Databases),
    SelectedDb(Result<u32>),
    Locked(bool),
    Batch(Batch),
    KeyStats(Vec<(Vec<u8>, desk_redis_client::KeyStats)>),
    Preview(Arc<Archive>, std::path::PathBuf),
    Finished(Report),
    CopyReady(Box<Transfer>),
    Doc(Document),
    Ttl(Vec<u8>, i64),
    Saved(Saved),
    Output(String),
    Ran(ConsoleReport),
    Sample(Vec<Metrics>, Option<(Vec<u8>, i64)>),
    Logs(Vec<SlowEntry>),
    History(Result<History>),
    Verified(i64, Result<Verification>),
    Restored(Result<(Vec<u8>, bool)>),
    Surveyed(Result<Box<Survey>>),
    Listening(Result<Option<Subscription>>),
    Published(Result<u64>),
    Stream(Result<Box<StreamPage>>),
    Entry(String, Result<String>),
    Settled(Result<usize>),
    Clients(PeerList),
    ClientClosed(Result<u64>),
    Note(String),
    Lost(String),
}
pub fn parse(line: &str) -> Result<Vec<String>> {
    let parts = shlex::split(line).context(tr("请检查命令引号"))?;
    ensure!(!parts.is_empty(), tr("请输入命令"));
    ensure!(!parts[0].contains(['\r', '\n', '\0']), tr("命令名称不合法"));
    Ok(parts)
}
pub fn command_risk(line: &str) -> Result<Risk> {
    Ok(risk(&parse(line)?))
}

pub struct Reply {
    pub session: u64,
    pub ticket: Option<u64>,
    pub result: Result<Event>,
}
pub struct Worker {
    tx: async_channel::Sender<(u64, Option<u64>, Request)>,
    epoch: Arc<AtomicU64>,
    scans: watch::Sender<Option<u64>>,
    documents: watch::Sender<Option<u64>>,
}
struct Active {
    client: Client,
    subscriber: Option<Subscriber>,
    guard: Guard,
    profile: Profile,
    secrets: Secrets,
}
async fn run(
    active: &mut Option<Active>,
    req: Request,
    epoch: (&Arc<AtomicU64>, u64),
    trace: &mut WriteTrace,
) -> Result<Event> {
    use Request as R;
    match req {
        R::Profiles => return Ok(Event::Profiles(Store::open()?.list()?)),
        R::Store(p, s) => {
            let store = Store::open()?;
            store.save(&p, &s)?;
            return Ok(Event::Profiles(store.list()?));
        }
        R::Edit(p) => {
            let s = Store::read(&p)?;
            return Ok(Event::Edit(p, s));
        }
        R::Remove(p) => {
            let store = Store::open()?;
            store.delete(&p)?;
            return Ok(Event::Profiles(store.list()?));
        }
        R::Test(p, s) => {
            let c = Client::open(p, s).await?;
            return Ok(Event::Note(tf!(
                "连接成功 · {} {}",
                "Connected · {} {}",
                c.addresses().join(", "),
                c.issues.join(" / ")
            )));
        }
        R::Connect(p, s) => {
            *active = None;
            let s = match s {
                Some(s) => s,
                None => Store::read(&p)?,
            };
            let mut client = Client::open(p.clone(), s.clone()).await?;
            client.identify_workspace().await;
            let note = client.issues.join(" / ");
            *active = Some(Active {
                client,
                subscriber: None,
                guard: Guard::new(p.production),
                profile: p.clone(),
                secrets: s,
            });
            return Ok(Event::Connected(p, note));
        }
        R::Disconnect => {
            *active = None;
            return Ok(Event::Disconnected);
        }
        _ => {}
    }
    let a = active.as_mut().context(tr("请先建立连接"))?;
    Ok(match req {
        R::Databases => Event::Databases(a.client.databases().await),
        R::SelectDb(db) => {
            use desk_redis_client::Selection;
            match a.client.select_database(db).await {
                Ok(Selection::Applied) => {
                    a.profile.db = db;
                    a.guard.lock();
                    Event::SelectedDb(Ok(db))
                }
                Ok(Selection::Rejected(error)) => Event::SelectedDb(Err(anyhow::anyhow!(error))),
                Err(e) => {
                    // SELECT might have reached the server. Drop this connection
                    // and resume on the last acknowledged DB, never replay writes.
                    a.guard.lock();
                    Event::Lost(tf!(
                        "切库结果未知，正在重连 DB {} · {e:#}",
                        "DB switch outcome unknown. Reconnecting to DB {} · {e:#}",
                        a.profile.db
                    ))
                }
            }
        }
        R::Lock(locked) => {
            if locked {
                a.guard.lock()
            } else {
                a.guard.unlock()
            }
            Event::Locked(a.guard.locked())
        }
        R::KeyStats(keys) => Event::KeyStats(a.client.key_stats(keys).await),
        R::Lookup(key, filter) => Event::Batch(a.client.lookup(key, &filter).await?),
        R::Scan(pat, cursor, filter) => {
            Event::Batch(a.client.scan_filtered(&pat, cursor, &filter).await?)
        }
        R::Inspect(path) => {
            let source = path.clone();
            let data = tokio::task::spawn_blocking(move || Archive::read(&source)).await??;
            Event::Preview(Arc::new(data), path)
        }
        R::PrepareCopy(dest, keys, name, keep, progress) => Event::CopyReady(Box::new(
            dest.prepare(a, epoch, keys, name, keep, &progress).await?,
        )),
        R::Copy(plan, progress, unlock, confirmed) => Event::Finished(
            plan.execute(a, epoch.0, &progress, unlock, confirmed)
                .await?,
        ),
        R::Bulk(op, progress, confirmed) => {
            a.guard.check(op.risk(), confirmed)?;
            if op.risk() != Risk::Read && a.profile.production && a.client.ping().await.is_err() {
                a.guard.lock();
                return Ok(Event::Lost(tr("批量写入前连接中断，操作已取消").into()));
            }
            Event::Finished(a.client.bulk(op, &progress).await?)
        }
        R::Ttl(key) => {
            let ms = a.client.pttl(&key).await?;
            Event::Ttl(key, ms)
        }
        R::Get(key, i, f, mode) => Event::Doc(a.client.read_page(key, i, f, mode).await?),
        R::Save(m, confirmed) => {
            a.guard.check(m.risk(), confirmed)?;
            if a.profile.production && a.client.ping().await.is_err() {
                a.guard.lock();
                return Ok(Event::Lost(tr("写入前连接中断，已取消写入").into()));
            }
            Event::Saved(a.client.tracked_save(&m, trace).await?)
        }
        R::Script(script, confirmed) => {
            return script::execute(a, script, confirmed, (epoch.0, epoch.1)).await;
        }
        R::Command(line, confirmed) => {
            let args = parse(&line)?;
            let level = risk(&args);
            a.guard.check(level, confirmed)?;
            if level != Risk::Read && a.profile.production && a.client.ping().await.is_err() {
                a.guard.lock();
                return Ok(Event::Lost(tr("执行前连接中断，已取消命令").into()));
            }
            Event::Output(a.client.console(&args).await?)
        }
        R::Tick(visible_key) => {
            if let Err(e) = a.client.ping().await {
                a.guard.lock();
                return Ok(Event::Lost(tf!(
                    "连接中断，已锁定 · {e:#}",
                    "Disconnected and locked · {e:#}"
                )));
            }
            let metrics = a.client.metrics().await;
            // TTL is optional under restricted ACLs. Do not turn an unavailable
            // observation into a connection error or reload the editor.
            let sample = if let Some(key) = visible_key {
                a.client.pttl(&key).await.ok().map(|ms| (key, ms))
            } else {
                None
            };
            Event::Sample(metrics, sample)
        }
        R::Listen(topic, add) => {
            Event::Listening(a.client.listen(&mut a.subscriber, topic, add).await)
        }
        R::Stream(q) => Event::Stream(a.client.stream_page(q).await.map(Box::new)),
        R::Entry(key, id) => {
            let result = a.client.stream_entry(&key, &id).await;
            Event::Entry(id, result)
        }
        R::Publish(message, confirmed) => {
            if let Err(e) = a.guard.check(Risk::Confirm, confirmed) {
                return Ok(Event::Published(Err(e)));
            }
            if a.profile.production && a.client.ping().await.is_err() {
                a.guard.lock();
                return Ok(Event::Lost(tr("发布前连接中断，已取消发布").into()));
            }
            Event::Published(a.client.publish(&message).await)
        }
        R::Settle(change, confirmed) => {
            if let Err(e) = a.guard.check(Risk::Confirm, confirmed) {
                return Ok(Event::Settled(Err(e)));
            }
            if a.profile.production && a.client.ping().await.is_err() {
                a.guard.lock();
                return Ok(Event::Lost(tr("操作前连接中断，已取消消息操作").into()));
            }
            Event::Settled(a.client.settle(&change).await)
        }
        R::Clients => Event::Clients(a.client.peers().await),
        R::CloseClient(peer, confirmed) => {
            if let Err(e) = a.guard.check(Risk::Confirm, confirmed) {
                return Ok(Event::ClientClosed(Err(e)));
            }
            if a.client.ping().await.is_err() {
                a.guard.lock();
                return Ok(Event::Lost(tr("连接已中断，取消断开客户端").into()));
            }
            Event::ClientClosed(a.client.disconnect_peer(&peer).await.map(|_| peer.id))
        }
        R::Logs => Event::Logs(a.client.slowlog().await),
        _ => bail!(tr("无效操作")),
    })
}
impl Worker {
    pub fn start(rt: &Runtime) -> (Self, async_channel::Receiver<Reply>) {
        Self::start_on(rt.handle())
    }
    pub fn start_on(rt: &tokio::runtime::Handle) -> (Self, async_channel::Receiver<Reply>) {
        let (tx, rx) = async_channel::bounded(24);
        let (out, results) = async_channel::bounded(24);
        let epoch = Arc::new(AtomicU64::new(0));
        let current = epoch.clone();
        let (scans, mut scan) = watch::channel(None);
        let (documents, mut document) = watch::channel(None);
        rt.spawn(async move {
            let mut active: Option<Active> = None;
            let mut journal=journal::Journal::default();
            while let Ok((id, ticket, req)) = rx.recv().await {
                if id != current.load(Ordering::SeqCst) {
                    continue;
                }
                if let Request::Destination(request)=req {
                    request.respond(active.as_ref());
                    continue;
                }
                // This read-only job yields between batches. Keep the serial
                // lane available for ticks, edits and production re-locks.
                if let Request::Survey(options, progress) = req {
                    let source = active.as_ref().map(|a| a.client.survey_source());
                    let out = out.clone();
                    tokio::spawn(async move {
                        let result = match source {
                            Some(source) => source.run(options,&progress).await.map(Box::new),
                            None => Err(anyhow::anyhow!(tr("请先连接"))),
                        };
                        let _ = out.send(Reply {session:id,ticket:None,result:Ok(Event::Surveyed(result))}).await;
                    });
                    continue;
                }
                // Superseded reads are safe to abandon. Writes always run to a result.
                let lane = match req {
                    Request::Get(..) => Some(&mut document),
                    Request::Scan(..) | Request::Lookup(..) => Some(&mut scan),
                    _ => None
                };
                let mut read_trace=WriteTrace::default();
                let response = if let Some(lane) = lane {
                    tokio::select! {
                        biased;
                        _ = lane.wait_for(|latest| *latest != ticket) => Err(anyhow::anyhow!(tr("读取已取消"))),
                        result = run(&mut active, req,(&current,id),&mut read_trace) => result,
                    }
                } else {
                    let console=matches!(req,Request::Script(..));
                    match journal.dispatch(&mut active, req,(&current,id)).await {
                        Err(e) if console=>Ok(Event::Ran(ConsoleReport::failed(format!("{e:#}")))),
                        response=>response,
                    }
                };
                if matches!(response, Ok(Event::Lost(_))) {
                    let Some(mut a) = active.take() else { continue };
                    a.subscriber=None;
                    let Ok(next) =
                        current.compare_exchange(id, id + 1, Ordering::SeqCst, Ordering::SeqCst)
                    else {
                        continue;
                    };
                    let session = next + 1;
                    if out
                        .send(Reply {
                            session,
                            ticket: None,
                            result: response,
                        })
                        .await
                        .is_err()
                    {
                        break;
                    }
                    // A failover may take longer than a single discovery round. Do not replay writes.
                    for delay in [0, 1, 2, 4] {
                        tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
                        if current.load(Ordering::SeqCst) != session {
                            break;
                        }
                        let result = run(
                            &mut active,
                            Request::Connect(a.profile.clone(), Some(a.secrets.clone())),
                            (&current,session),&mut read_trace,
                        )
                        .await;
                        if result.is_ok() || delay == 4 {
                            if out
                                .send(Reply {
                                    session,
                                    ticket: None,
                                    result,
                                })
                                .await
                                .is_err()
                            {
                                return;
                            }
                            break;
                        }
                    }
                } else if out
                    .send(Reply {
                        session: id,
                        ticket,
                        result: response,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        (
            Self {
                tx,
                epoch,
                scans,
                documents,
            },
            results,
        )
    }
    pub fn current(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }
    pub fn cancel_document(&self) {
        self.documents.send_replace(None);
    }
    pub fn pause_scan(&self) {
        self.scans.send_replace(None);
    }
    pub fn send(&self, req: Request, ticket: Option<u64>) -> Result<()> {
        // The UI is the only producer. A rejected disconnect must not
        // invalidate the current epoch or cancel reads still in the queue.
        ensure!(
            !self.tx.is_full() && !self.tx.is_closed(),
            tr("后台忙，请稍后重试")
        );
        match req {
            Request::Connect(..) | Request::Disconnect => {
                self.epoch.fetch_add(1, Ordering::SeqCst);
                self.pause_scan();
                self.cancel_document();
            }
            Request::Get(..) => {
                self.documents.send_replace(ticket);
            }
            Request::Scan(..) | Request::Lookup(..) => {
                self.scans.send_replace(ticket);
            }
            _ => {}
        }
        self.tx
            .try_send((self.current(), ticket, req))
            .map_err(|_| anyhow::anyhow!(tr("后台忙，请稍后重试")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejected_disconnect_keeps_queued_reads_and_session() {
        let (tx, _rx) = async_channel::bounded(1);
        let (scans, scan) = watch::channel(None);
        let (documents, doc) = watch::channel(None);
        let worker = Worker {
            tx,
            scans,
            documents,
            epoch: Arc::new(AtomicU64::new(3)),
        };
        worker
            .send(
                Request::Get(b"key".to_vec(), 0, String::new(), MemberMode::Browse),
                Some(7),
            )
            .unwrap();
        assert!(worker.send(Request::Disconnect, None).is_err());
        assert!(
            worker
                .send(
                    Request::Scan("*".into(), Scan::default(), KeyFilter::default()),
                    Some(8)
                )
                .is_err()
        );
        assert_eq!(worker.current(), 3);
        assert_eq!(*doc.borrow(), Some(7));
        assert_eq!(*scan.borrow(), None);
    }
    #[test]
    fn command_boundaries() {
        assert_eq!(
            parse(r#"SET data "hello world""#).unwrap(),
            ["SET", "data", "hello world"]
        );
        assert!(parse("GET 'oops").is_err());
        assert_eq!(command_risk("slowlog reset").unwrap(), Risk::Confirm);
        assert_eq!(command_risk("SLOWLOG GET 10").unwrap(), Risk::Read);
        assert_eq!(command_risk("eval 'return 1' 0").unwrap(), Risk::Confirm);
        assert_eq!(
            command_risk("XREADGROUP GROUP g c STREAMS s >").unwrap(),
            Risk::Confirm
        );
    }
    #[test]
    #[ignore = "requires redis-server on PATH"]
    fn production_relocks() -> Result<()> {
        use std::{
            net::TcpListener,
            process::{Child, Command, Stdio},
        };
        struct Fixture(Child);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let launch = || -> Result<Fixture> {
            Ok(Fixture(
                Command::new("redis-server")
                    .args([
                        "--bind",
                        "127.0.0.1",
                        "--port",
                        &port.to_string(),
                        "--save",
                        "",
                        "--appendonly",
                        "no",
                        "--requirepass",
                        "test-only",
                    ])
                    .stdout(Stdio::null())
                    .spawn()?,
            ))
        };
        let server = launch()?;
        let p = Profile {
            production: true,
            address: format!("127.0.0.1:{port}"),
            ..Profile::local()
        };
        let secret = Secrets {
            password: "test-only".into(),
            ..Secrets::default()
        };
        let rt = Runtime::new()?;
        let (worker, events) = Worker::start(&rt);
        let ask = |req: Request| -> Result<Event> {
            worker.send(req, None)?;
            let reply = events.recv_blocking()?;
            assert_eq!(reply.session, worker.current());
            reply.result
        };
        for _ in 0..60 {
            if ask(Request::Connect(p.clone(), Some(secret.clone()))).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50))
        }
        // The same key in an independent worker must not share either its
        // database selection or the first worker's production guard.
        let (second, replies) = Worker::start_on(rt.handle());
        let ask_second = |req| -> Result<Event> {
            second.send(req, None)?;
            let reply = replies.recv_blocking()?;
            assert_eq!(reply.session, second.current());
            reply.result
        };
        let dev = Profile {
            db: 1,
            production: false,
            ..p.clone()
        };
        assert!(matches!(
            ask_second(Request::Connect(dev, Some(secret.clone())))?,
            Event::Connected(..)
        ));
        assert!(matches!(
            ask_second(Request::Command("SET x secondary".into(), false))?,
            Event::Output(_)
        ));
        assert!(
            matches!(ask_second(Request::Command("GET x".into(),false))?, Event::Output(v) if v.contains("secondary"))
        );
        assert!(matches!(
            ask(Request::Ttl(b"x".to_vec()))?,
            Event::Ttl(_, -2)
        ));
        // The editor, console and reconnect profile follow the acknowledged DB.
        let Event::Databases(dbs) = ask(Request::Databases)? else {
            panic!()
        };
        assert_eq!(dbs.limit, Some(16));
        assert_eq!(dbs.keys.unwrap().get(&1), Some(&1));
        ask(Request::Lock(false))?;
        assert!(matches!(
            ask(Request::SelectDb(1))?,
            Event::SelectedDb(Ok(1))
        ));
        assert!(ask(Request::Command("SET x unexpected".into(), true)).is_err());
        assert!(
            matches!(ask(Request::Get(b"x".to_vec(), 0, String::new(), MemberMode::Browse))?,
            Event::Doc(d) if d.rows[0].text == "secondary")
        );
        assert!(matches!(
            ask(Request::SelectDb(16))?,
            Event::SelectedDb(Err(_))
        ));
        assert!(matches!(
            ask(Request::Ttl(b"x".to_vec()))?,
            Event::Ttl(_, -1)
        ));
        assert!(matches!(ask(Request::Command("GET x".into(), false))?,
            Event::Output(s) if s.ends_with("secondary")));
        assert!(matches!(
            ask(Request::SelectDb(0))?,
            Event::SelectedDb(Ok(0))
        ));
        assert!(matches!(
            ask(Request::Ttl(b"x".to_vec()))?,
            Event::Ttl(_, -2)
        ));
        // A survey must not block monitoring, and cancelling it should keep
        // the already measured keys, without leaking into the other DB.
        let mut populate = String::from("MSET");
        for i in 0..2048 {
            populate.push_str(&format!(" sample:{i} v"));
        }
        ask_second(Request::Command(populate, true))?;
        let progress = Arc::new(SurveyProgress::default());
        second.send(
            Request::Survey(
                SurveyOptions {
                    pattern: "sample:*".into(),
                    ..Default::default()
                },
                progress.clone(),
            ),
            None,
        )?;
        for _ in 0..500 {
            if progress.scanned() > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(progress.scanned() > 0);
        assert!(matches!(
            ask_second(Request::Tick(None))?,
            Event::Sample(..)
        ));
        progress.cancel();
        let Event::Surveyed(result) = replies.recv_blocking()?.result? else {
            panic!()
        };
        let report = result?;
        assert_eq!(report.partial, Some("已停止"));
        assert!(report.measured > 0 && report.measured < 2048);
        assert!(
            matches!(ask(Request::Survey(Default::default(),Default::default()))?, Event::Surveyed(Ok(r)) if r.scanned==0)
        );
        assert!(matches!(
            ask_second(Request::Disconnect)?,
            Event::Disconnected
        ));
        let Event::Clients(peers) = ask(Request::Clients)? else {
            panic!()
        };
        let me = peers
            .rows
            .iter()
            .find(|r| r.caller == Some(r.id))
            .unwrap()
            .clone();
        assert!(
            matches!(ask(Request::CloseClient(me.clone(),true))?,Event::ClientClosed(Err(e)) if e.to_string().contains("只读"))
        );
        let write = || Request::Command("SET x changed".into(), false);
        use desk_redis_client::{Action, Expiry};
        assert!(matches!(
            ask(Request::Ttl(b"x".to_vec()))?,
            Event::Ttl(_, -2)
        ));
        for op in [
            Action::RenameKey("y".into()),
            Action::CloneKey("z".into()),
            Action::CopyToDb(b"x".to_vec(), 1),
            Action::Expire(Expiry::Persist),
            Action::Delete,
        ] {
            let change = Change::for_key(b"x".to_vec(), "string".into(), op);
            assert!(ask(Request::Save(change, true)).is_err());
        }
        let batch = |confirmed| {
            Request::Bulk(
                Operation::Delete(vec![desk_redis_client::Target {
                    key: b"x".to_vec(),
                    kind: "string".into(),
                }]),
                Arc::new(Progress::default()),
                confirmed,
            )
        };
        let script = |src: &str, confirmed| -> Result<ConsoleReport> {
            let Event::Ran(report) = ask(Request::Script(Script::parse(src, true)?, confirmed))?
            else {
                bail!("没有控制台结果")
            };
            Ok(report)
        };
        let denied = script("GET x\nSET x locked", true)?;
        assert!(denied.error && denied.records.is_empty());
        assert_eq!(script("PING\nGET x", false)?.completed, 2);
        assert!(ask(batch(true)).is_err());
        assert!(
            ask(Request::Bulk(
                Operation::CopyToDb(
                    vec![desk_redis_client::Target {
                        key: b"x".to_vec(),
                        kind: "string".into()
                    }],
                    1
                ),
                Arc::new(Progress::default()),
                true
            ))
            .is_err()
        );
        assert!(ask(write()).is_err());
        assert!(ask(Request::Command("DEL x".into(), true)).is_err());
        assert!(matches!(ask(Request::Lock(false))?, Event::Locked(false)));
        assert!(
            matches!(ask(Request::CloseClient(me,false))?,Event::ClientClosed(Err(e)) if e.to_string().contains("确认"))
        );
        assert!(script("SET x bad", false)?.error);
        let cancel = Script::parse("SET x skip\nGET x", true)?;
        let progress = cancel.progress.clone();
        progress.cancel();
        assert!(
            matches!(ask(Request::Script(cancel,true))?,Event::Ran(report) if report.error&&report.records.is_empty()&&report.text.contains("跳过 2 条"))
        );
        assert_eq!(progress.done(), 0);
        assert!(script("GET x", false)?.text.ends_with("(nil)"));
        let ran = script("SET x start\nHGET x field\nSET x after", true)?;
        assert!(
            ran.error
                && ran.completed == 1
                && ran.records.len() == 2
                && ran.text.contains("[2] HGET")
        );
        assert!(script("GET x", false)?.text.ends_with("start"));
        assert!(matches!(ask(write())?, Event::Output(_)));
        assert!(ask(batch(false)).is_err());
        assert!(
            matches!(ask(Request::Tick(Some(b"x".to_vec())))?, Event::Sample(_, Some((key,-1))) if key == b"x")
        );
        assert!(ask(Request::Command("DEL x".into(), false)).is_err());
        ask(Request::Command("DEL x".into(), true))?;
        // A dropped socket must revoke the unlock and restore the selected DB.
        assert!(matches!(
            ask(Request::SelectDb(2))?,
            Event::SelectedDb(Ok(2))
        ));
        ask(Request::Lock(false))?;
        drop(server);
        assert!(matches!(ask(write())?, Event::Lost(_)));
        let _new_server = launch()?;
        let reply = events.recv_blocking()?;
        assert_eq!(reply.session, worker.current());
        assert!(matches!(reply.result?, Event::Connected(p, _) if p.db == 2));
        assert!(ask(write()).is_err());
        ask(Request::Lock(false))?;
        ask(Request::Disconnect)?;
        ask(Request::Connect(p, Some(secret)))?;
        assert!(ask(write()).is_err());
        assert!(
            matches!(ask(Request::Command("GET x".into(),false))?,Event::Output(s) if s.ends_with("(nil)"))
        );
        Ok(())
    }
}
