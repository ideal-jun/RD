//! Used only by tests/network.py against the isolated servers it creates.
use anyhow::Result;
use desk_core::{Mode, Profile, Secrets};
use desk_redis_client::{Action, Change, Client, Saved, Scan};
use std::{env, time::Duration};
#[test]
#[ignore = "use python3 tests/network.py"]
fn network() -> Result<()> {
    let Ok(root) = env::var("DESK_FIXTURE") else {
        // Also allow cargo test --workspace -- --ignored to drive the local fixtures.
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let status = std::process::Command::new("python3")
            .arg("tests/network.py")
            .current_dir(dir)
            .env("DESK_TEST_BINARY", env::current_exe()?)
            .status()?;
        anyhow::ensure!(status.success(), "network fixture failed");
        return Ok(());
    };
    let port: u16 = env::var("DESK_PORT")?.parse()?;
    let addr = |n: u16| format!("127.0.0.1:{}", port + n);
    let local = Profile {
        address: addr(0),
        ..Profile::local()
    };
    tokio::runtime::Runtime::new()?.block_on(async {
        match env::var("DESK_CASE")?.as_str() {
            "cluster" => {
                let mut c = Client::open(
                    Profile {
                        mode: Mode::Cluster,
                        ..local
                    },
                    Secrets::default(),
                )
                .await?;
                assert_eq!(c.addresses().len(), 3);
                assert_eq!(c.databases().await.limit, Some(1));
                assert!(matches!(
                    c.select_database(1).await?,
                    desk_redis_client::Selection::Rejected(_)
                ));
                let mut keys = vec![];
                for i in 0..24 {
                    let k = format!("order:{i}");
                    c.console(&["SET".into(), k.clone(), i.to_string()]).await?;
                    let literal = c.lookup(k.as_bytes().to_vec(), &Default::default()).await?;
                    assert_eq!(literal.keys, [k.as_bytes().to_vec()]);
                    let d = c.document(k.into_bytes(), 0, String::new()).await?;
                    assert_eq!(d.rows[0].text, i.to_string());
                }
                let mut page = Some(Scan::default());
                while let Some(p) = page {
                    let batch = c.scan("order:*", p).await?;
                    assert_eq!(batch.keys.len(), batch.kinds.len());
                    keys.extend(batch.keys);
                    page = batch.next;
                }
                keys.sort();
                keys.dedup();
                assert_eq!(keys.len(), 24);
                assert_eq!(c.metrics().await.len(), 3);
                let report = c
                    .survey_source()
                    .run(
                        desk_redis_client::SurveyOptions {
                            pattern: "order:*".into(),
                            ..Default::default()
                        },
                        &Default::default(),
                    )
                    .await?;
                assert_eq!(report.measured, 24);
                assert_eq!(report.groups[3].len(), 3);
                assert_eq!(
                    c.peers()
                        .await
                        .rows
                        .iter()
                        .filter(|p| p.caller == Some(p.id))
                        .count(),
                    3
                );
                let k = "demo:{order}:src";
                c.console(&["SET".into(), k.into(), "same slot".into()])
                    .await?;
                let mut change = Change::for_key(
                    k.as_bytes().to_vec(),
                    "string".into(),
                    Action::CloneKey("demo:{order}:copy".into()),
                );
                assert!(matches!(c.save(&change).await?, Saved::Done));
                change.action = Action::RenameKey("demo:{another}:dst".into());
                assert!(matches!(c.save(&change).await,Err(e) if e.to_string().contains("哈希槽")));
                change.action = Action::RenameKey("demo:{order}:dst".into());
                assert!(matches!(c.save(&change).await?, Saved::Done));
                assert_eq!(c.pttl(k.as_bytes()).await?, -2);
                assert_eq!(c.pttl(b"demo:{order}:copy").await?, -1);
                assert_eq!(c.pttl(b"demo:{order}:dst").await?, -1);
                // Move a previously empty slot in the disposable cluster. The open client
                // still has its old slot map and has to follow the MOVED response.
                let mut nodes = Vec::new();
                for n in 0..3 {
                    nodes.push(
                        Client::open(
                            Profile {
                                address: addr(n),
                                ..Profile::local()
                            },
                            Secrets::default(),
                        )
                        .await?,
                    );
                }
                let k = "relocated:42";
                let slot = nodes[0]
                    .console(&["CLUSTER".into(), "KEYSLOT".into(), k.into()])
                    .await?
                    .lines()
                    .last()
                    .unwrap()
                    .to_string();
                let mut owner = 0;
                for (i, n) in nodes.iter().enumerate() {
                    if n.console(&["EXISTS".into(), k.into()]).await.is_ok() {
                        owner = i;
                    }
                }
                let dest = (owner + 1) % 3;
                let id = nodes[dest]
                    .console(&["CLUSTER".into(), "MYID".into()])
                    .await?
                    .lines()
                    .last()
                    .unwrap()
                    .to_owned();
                for n in &nodes {
                    n.console(&[
                        "CLUSTER".into(),
                        "SETSLOT".into(),
                        slot.clone(),
                        "NODE".into(),
                        id.clone(),
                    ])
                    .await?;
                }
                nodes[dest]
                    .console(&["SET".into(), k.into(), "moved-ok".into()])
                    .await?;
                let moved = c.document(k.as_bytes().to_vec(), 0, String::new()).await?;
                assert_eq!(moved.rows[0].text, "moved-ok");
            }
            "failover" => {
                use desk_redis_client::WriteTrace;
                let p = Profile {
                    mode: Mode::Cluster,
                    ..local.clone()
                };
                let mut cluster = Client::open(p.clone(), Secrets::default()).await?;
                let replica = Client::open(
                    Profile {
                        address: addr(3),
                        ..local
                    },
                    Secrets::default(),
                )
                .await?;
                // Locate a key on node zero without assuming a particular slot split.
                let primary = Client::open(
                    Profile {
                        address: addr(0),
                        ..Profile::local()
                    },
                    Secrets::default(),
                )
                .await?;
                let mut key = None;
                for i in 0..100 {
                    let k = format!("rd:failover:{i}");
                    if primary
                        .console(&["SET".into(), k.clone(), "initial".into()])
                        .await
                        .is_ok()
                    {
                        key = Some(k.into_bytes());
                        break;
                    }
                }
                let key = key.expect("primary slot");
                let mut change = Change::for_key(key.clone(), "string".into(), Action::Update);
                change.original = Some("initial".into());
                change.text = "before-switch".into();
                let mut trace = WriteTrace::default();
                assert!(matches!(
                    cluster.tracked_save(&change, &mut trace).await?,
                    Saved::Done
                ));
                let snapshot = trace.snapshot.unwrap();
                cluster.ping().await?;
                replica
                    .console(&["CLUSTER".into(), "FAILOVER".into()])
                    .await?;
                for _ in 0..100 {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    if cluster.ping().await.is_ok() {
                        continue;
                    }
                    let Ok(mut fresh) = Client::open(p.clone(), Secrets::default()).await else {
                        continue;
                    };
                    if fresh.addresses() != [addr(1), addr(2), addr(3)]
                        || fresh.ping().await.is_err()
                    {
                        continue;
                    }
                    assert!(fresh.verify_snapshot(&snapshot).await?.can_restore);
                    fresh.restore_snapshot(&snapshot).await?;
                    assert_eq!(
                        fresh.document(key, 0, String::new()).await?.rows[0].text,
                        "initial"
                    );
                    assert!(!fresh.verify_snapshot(&snapshot).await?.can_restore);
                    return Ok(());
                }
                anyhow::bail!("Cluster did not switch primary or demotion was not detected")
            }
            "sentinel" => {
                let p = Profile {
                    mode: Mode::Sentinel,
                    service: "orders".into(),
                    address: addr(2),
                    ..local
                };
                let mut c = Client::open(p.clone(), Secrets::default()).await?;
                assert_eq!(c.addresses(), [addr(0)]);
                assert!(matches!(
                    c.select_database(1).await?,
                    desk_redis_client::Selection::Applied
                ));
                assert!(matches!(
                    c.select_database(0).await?,
                    desk_redis_client::Selection::Applied
                ));
                let sc = Client::open(
                    Profile {
                        address: addr(2),
                        ..Profile::local()
                    },
                    Secrets::default(),
                )
                .await?;
                sc.console(&["SENTINEL".into(), "FAILOVER".into(), "orders".into()])
                    .await?;
                for _ in 0..80 {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    if let Ok(next) = Client::open(p.clone(), Secrets::default()).await
                        && next.addresses() == [addr(1)]
                    {
                        return Ok(());
                    }
                }
                anyhow::bail!("Sentinel did not switch primary")
            }
            "tls" => {
                let mut p = Profile {
                    tls: true,
                    ca: format!("{root}/ca.crt"),
                    ..local
                };
                assert!(Client::open(p.clone(), Secrets::default()).await.is_err());
                p.cert = format!("{root}/client.crt");
                p.cert_key = format!("{root}/client.key");
                Client::open(p.clone(), Secrets::default())
                    .await?
                    .ping()
                    .await?;
                p.ca = format!("{root}/client.crt");
                assert!(Client::open(p, Secrets::default()).await.is_err());
            }
            "ssh" => {
                let p = Profile {
                    ssh: true,
                    ssh_user: env::var("DESK_USER")?,
                    jump: addr(1),
                    ssh_key: format!("{root}/user"),
                    ..local
                };
                let mut c = Client::open(p, Secrets::default()).await?;
                c.ping().await?;
                assert_eq!(
                    c.console(&["ECHO".into(), "ssh-ok".into()])
                        .await?
                        .lines()
                        .last(),
                    Some("ssh-ok")
                );
            }
            "json" => {
                let mut c = Client::open(local, Secrets::default()).await?;
                let mut m = Change {
                    action: Action::Create,
                    key: b"order".to_vec(),
                    kind: "json".into(),
                    field: String::new(),
                    text: r#"{"shipping":{"city":"深圳"},"number":2}"#.into(),
                    original: None,
                    ttl: None,
                };
                assert!(matches!(c.save(&m).await?, Saved::Done));
                let mut d = c
                    .document(m.key.clone(), 0, ".shipping.city".into())
                    .await?;
                m.original = Some(d.rows.remove(0).text);
                m.field = ".shipping.city".into();
                m.action = Action::Update;
                m.text = r#""上海""#.into();
                assert!(matches!(c.save(&m).await?, Saved::Done));
                d = c.document(m.key, 0, ".".into()).await?;
                assert!(d.rows[0].text.contains("上海") && d.rows[0].text.contains("number"));
                use desk_redis_client::{Archive, Operation, Outcome, Progress, Target};
                let dir = tempfile::tempdir()?;
                let path = dir.path().join("json-data.json");
                let targets = vec![Target {
                    key: b"order".to_vec(),
                    kind: "json".into(),
                }];
                c.bulk(
                    Operation::Export(targets, path.clone()),
                    &Progress::default(),
                )
                .await?;
                let data = std::sync::Arc::new(Archive::read(&path)?);
                let report = c
                    .bulk(
                        Operation::Import(data, "copy:".into()),
                        &Progress::default(),
                    )
                    .await?;
                assert!(matches!(report.items[0].1, Outcome::Imported));
                let restored = c.document(b"copy:order".to_vec(), 0, ".".into()).await?;
                assert_eq!(restored.kind, "json");
                assert_eq!(restored.rows[0].text, d.rows[0].text);
            }
            _ => panic!("unknown case"),
        }
        Ok(())
    })
}
