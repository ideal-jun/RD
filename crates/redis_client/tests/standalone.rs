use anyhow::Result;
use desk_core::{Profile, Secrets};
use desk_redis_client::{Action, Change, Client, DraftRow, InsertAt, Saved, Scan};
use std::{
    net::TcpListener,
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// Launch a new loopback-only server with no persistence. Never use an existing user's DB.
fn start_server() -> Result<(Server, Profile, Secrets)> {
    let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let server = Server(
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
                "--databases",
                "32",
                "--requirepass",
                "ephemeral-fixture",
            ])
            .stdout(Stdio::null())
            .spawn()?,
    );
    let p = Profile {
        address: format!("127.0.0.1:{port}"),
        ..Profile::local()
    };
    let s = Secrets {
        password: "ephemeral-fixture".into(),
        ..Default::default()
    };
    Ok((server, p, s))
}

#[test]
#[ignore = "requires redis-server on PATH"]
fn compatibility() -> Result<()> {
    let (_server, p, s) = start_server()?;
    tokio::runtime::Runtime::new()?.block_on(check_compatibility(p, s))
}

async fn check_compatibility(p: Profile, s: Secrets) -> Result<()> {
    use desk_redis_client::WriteTrace;
    let mut attempts = 0;
    let mut a = loop {
        match Client::open(p.clone(), s.clone()).await {
            Ok(client) => break client,
            Err(_) if attempts < 60 => tokio::time::sleep(Duration::from_millis(50)).await,
            Err(e) => return Err(e),
        }
        attempts += 1;
    };
    let caps = a.capabilities(b"key")?.clone();
    eprintln!("{caps:?}");
    if let Ok(version) = std::env::var("RD_REDIS_VERSION") {
        assert_eq!(caps.version.as_ref(), Some(&version));
    }
    assert_eq!(caps.at_least(5, 0), Some(true));
    assert_eq!(caps.copy, caps.at_least(6, 2));
    assert_eq!(caps.pexpiretime, caps.at_least(7, 0));
    assert_eq!(caps.hpttl, caps.at_least(7, 4));
    assert_eq!(caps.hsetex, caps.at_least(8, 0));
    assert_eq!(a.metrics().await[0].capabilities.version, caps.version);
    assert_eq!(caps.eval, Some(true));
    assert!(matches!(
        a.select_database(1).await?,
        desk_redis_client::Selection::Applied
    ));
    assert!(matches!(
        a.select_database(0).await?,
        desk_redis_client::Selection::Applied
    ));
    if caps.json_set == Some(false) {
        let mut json = Change::for_key(b"nojson".to_vec(), "json".into(), Action::Create);
        json.text = "{}".into();
        assert!(
            a.save(&json)
                .await
                .err()
                .unwrap()
                .to_string()
                .contains("JSON.SET")
        );
        assert_eq!(a.pttl(b"nojson").await?, -2);
    }
    check_field_ttl(&mut a).await?;
    let other = Client::open(p.clone(), s.clone()).await?;
    for ttl in [Some(180), None] {
        let key = format!("compat:{}", ttl.unwrap_or(0)).into_bytes();
        let mut edit = Change::for_key(key.clone(), "string".into(), Action::Create);
        edit.ttl = ttl;
        edit.text = "old".into();
        a.save(&edit).await?;
        let before = a.pttl(&key).await?;
        edit.action = Action::Update;
        edit.original = Some("old".into());
        edit.text = "修改后".into();
        edit.ttl = None;
        let mut trace = WriteTrace::default();
        assert!(matches!(
            a.tracked_save(&edit, &mut trace).await?,
            Saved::Done
        ));
        assert_eq!(trace.snapshot.is_some(), caps.pexpiretime.unwrap());
        if trace.snapshot.is_none() {
            assert!(trace.reason.contains("PEXPIRETIME"));
        }
        let after = a.pttl(&key).await?;
        if ttl.is_some() {
            assert!((before - 5000..=before).contains(&after));
        } else {
            assert_eq!(after, -1);
        }
        assert!(matches!(a.save(&edit).await?, Saved::Changed(_)));
        assert_eq!(
            a.document(key, 0, String::new()).await?.rows[0].text,
            "修改后"
        );
    }
    assert_eq!(a.scan("compat:*", Scan::default()).await?.keys.len(), 2);
    check_key_ops(&mut a).await?;
    check_copy(&mut a, &p, &s).await?;
    check_multi_create(&mut a).await?;
    check_multi_append(&mut a, &other).await?;
    check_grid(&mut a, &other).await?;
    check_bulk(&mut a).await?;
    if caps.at_least(6, 0) == Some(true) {
        let args = "ACL SETUSER limited on >limited ~* +ping +type +getrange +strlen +ttl +pttl \
            +watch +multi +exec +eval +dump +restore +exists"
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        a.console(&args).await?;
        let mut limited = Client::open(
            Profile {
                user: "limited".into(),
                ..p
            },
            Secrets {
                password: "limited".into(),
                ..Default::default()
            },
        )
        .await?;
        let caps = limited.capabilities(b"compat:0")?;
        assert!(caps.version.is_none() && caps.copy.is_none());
        assert_eq!(limited.pttl(b"compat:0").await?, -1);
        // Never retry a denied COPY via EVAL even when the probe was denied.
        let clone = Change::for_key(
            b"compat:0".to_vec(),
            "string".into(),
            Action::CloneKey("forbidden".into()),
        );
        assert!(limited.save(&clone).await.is_err());
        assert_eq!(a.pttl(b"forbidden").await?, -2);
    }
    Ok(())
}

async fn check_field_ttl(a: &mut Client) -> Result<()> {
    let caps = a.capabilities(b"hash-ttl")?.clone();
    let run = |line: &str| {
        line.split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    a.console(&run("HSET hash-ttl field before")).await?;
    let mut hash = Change::for_key(b"hash-ttl".to_vec(), "hash".into(), Action::Update);
    hash.field = "field".into();
    hash.original = Some("before".into());
    hash.text = "after".into();
    if caps.hpttl == Some(true) {
        a.console(&run("HPEXPIRE hash-ttl 120000 FIELDS 1 field"))
            .await?;
    }
    let result = a.save(&hash).await;
    if caps.hpttl == Some(true) && caps.hsetex == Some(false) {
        assert!(result.err().unwrap().to_string().contains("HSETEX"));
        assert_eq!(
            a.document(hash.key, 0, String::new()).await?.rows[0].text,
            "before"
        );
    } else {
        assert!(matches!(result?, Saved::Done));
        assert_eq!(
            a.document(hash.key, 0, String::new()).await?.rows[0].text,
            "after"
        );
    }
    if caps.hpttl == Some(true) {
        let ttl = a.console(&run("HPTTL hash-ttl FIELDS 1 field")).await?;
        assert!(
            ttl.split_whitespace().last().unwrap().parse::<i64>()? > 0,
            "{ttl}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires redis-server on PATH"]
fn roundtrip() -> Result<()> {
    let (_server, p, s) = start_server()?;
    tokio::runtime::Runtime::new()?.block_on(async {
        let mut client = None;
        for _ in 0..60 {
            if let Ok(c) = Client::open(p.clone(), s.clone()).await {
                client = Some(c);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let mut a = client.expect("test redis failed to start");
        let mut other = Client::open(p.clone(), s.clone()).await?;
        use desk_redis_client::Selection;
        assert_eq!(a.databases().await.limit, Some(32));
        let survey = a.survey_source();
        assert!(matches!(a.select_database(2).await?, Selection::Rejected(_)));
        drop(survey);
        assert!(matches!(a.select_database(31).await?, Selection::Applied));
        a.console(&["SET".into(), "test-db".into(), "high".into()]).await?;
        assert_eq!(a.scan("*", Scan::default()).await?.keys, [b"test-db".to_vec()]);
        assert!(matches!(a.select_database(32).await?, Selection::Rejected(_)));
        assert_eq!(a.pttl(b"test-db").await?, -1);
        let stats = a.key_stats(vec![b"test-db".to_vec(), b"missing".to_vec()]).await;
        assert_eq!(stats.len(), 2);
        assert_eq!(stats[0].1.ttl_ms, Some(-1));
        assert!(stats[0].1.memory.is_some_and(|n| n > 0));
        assert_eq!(stats[1].1.ttl_ms, Some(-2));
        assert_eq!(stats[1].1.memory, None);
        let sample=a.metrics().await.remove(0);
        assert_eq!(sample.key_counts.unwrap().get(&31), Some(&1));
        let mut draft = Change::for_key(b"test-db".to_vec(), "string".into(), Action::Update);
        draft.original = Some("high".into());
        draft.text = "saved".into();
        assert!(matches!(a.save(&draft).await?, Saved::Done));
        assert_eq!(a.document(draft.key, 0, String::new()).await?.rows[0].text, "saved");
        assert_eq!(other.pttl(b"test-db").await?, -2);
        assert!(matches!(a.select_database(0).await?, Selection::Applied));
        assert_eq!(a.pttl(b"test-db").await?, -2);
        check_database_scopes(&mut a, &p.address).await?;
        check_page_rights(&a, &p).await?;
        check_operations(&mut a, &p, &s).await?;
        check_bulk(&mut a).await?;
        check_key_ops(&mut a).await?;
        check_copy(&mut a, &p, &s).await?;
        check_multi_create(&mut a).await?;
        check_multi_append(&mut a, &other).await?;
        check_grid(&mut a,&other).await?;        for (db, auth, hint) in [
            (0, Secrets::default(), "认证失败"),
            (0, Secrets { password: "wrong-fixture-password".into(), ..Default::default() }, "认证失败"),
            (32, s.clone(), "默认 DB 超出范围"),
        ] {
            let err = Client::open(Profile { db, ..p.clone() }, auth).await.err().expect("invalid connection");
            let message = format!("{err:#}");
            assert!(message.contains(hint), "{message}");
            assert_eq!(message.matches(&p.address).count(), 1);
            assert!(!message.contains("fixture"));
        }
        a.console(&[
            "ACL".into(),
            "SETUSER".into(),
            "viewer".into(),
            "on".into(),
            ">test viewer".into(),
            "~order:*".into(),
            "+ping".into(),
            "+get".into(),
        ])
        .await?;
        let mut viewer = Client::open(
            Profile {
                user: "viewer".into(),
                ..p.clone()
            },
            Secrets {
                password: "test viewer".into(),
                ..Secrets::default()
            },
        )
        .await?;
        assert!(
            viewer
                .console(&["SET".into(), "order:1042".into(), "unauthorized".into()])
                .await
                .is_err()
        );
        let denied = viewer.key_stats(vec![b"order:1042".to_vec()]).await;
        assert_eq!(denied.len(), 1);
        assert!(denied[0].1.memory.is_none() && denied[0].1.ttl_ms.is_none());
        let restricted_list = viewer.databases().await;
        assert!(restricted_list.limit.is_none() && restricted_list.keys.is_none());
        assert!(matches!(viewer.select_database(1).await?,Selection::Rejected(s) if s.contains("SELECT")));
        let restricted = viewer
            .survey_source()
            .run(Default::default(), &Default::default())
            .await?;
        assert!(restricted.partial.is_some() && !restricted.warnings.is_empty());
        assert!(!viewer.peers().await.warnings.is_empty());
        let mut m = Change {
            action: Action::Create,
            key: b"order:1042".to_vec(),
            kind: "string".into(),
            field: "".into(),
            text: "中文".into(),
            original: None,
            ttl: Some(120),
        };
        assert!(matches!(a.save(&m).await?, Saved::Done));
        let batch = a.scan("order:*", Scan::default()).await?;
        assert_eq!(batch.keys, vec![m.key.clone()]);
        assert_eq!(batch.kinds[&m.key], "string");
        let d = a.document(m.key.clone(), 0, String::new()).await?;
        assert_eq!(d.rows[0].text, "中文");
        assert!(
            viewer
                .console(&["GET".into(), "order:1042".into()])
                .await?
                .ends_with("中文")
        );
        m.action = Action::Update;
        m.original = Some("中文".into());
        m.text = "已支付".into();
        assert!(matches!(other.save(&m).await?, Saved::Done));
        m.text = "草稿".into();
        assert!(matches!(a.save(&m).await?,Saved::Changed(x) if x=="已支付"));
        assert!(a.document(m.key.clone(), 0, String::new()).await?.ttl > 0);
        other.console(&["DEL".into(), "order:1042".into()]).await?;
        assert!(matches!(a.save(&m).await?, Saved::Missing));
        m.action = Action::Create;
        assert!(matches!(a.save(&m).await?, Saved::Done));
        assert!(a.save(&m).await.is_err());
        for (ty, f, t) in [
            ("hash", "f", "v"),
            ("list", "tail", "1"),
            ("set", "member", ""),
            ("zset", "member", "2"),
            ("stream", "", r#"[["f","value"]]"#),
        ] {
            m.key = ty.as_bytes().to_vec();
            m.kind = ty.into();
            m.field = f.into();
            m.text = t.into();
            m.action = Action::Create;
            assert!(matches!(a.save(&m).await?, Saved::Done));
            let d = a.document(m.key.clone(), 0, String::new()).await?;
            assert_eq!(d.rows.len(), 1);
            if ty == "hash" || ty == "list" || ty == "zset" {
                m.action = Action::Update;
                m.field = d.rows[0].field.clone();
                m.original = Some(t.into());
                m.text = "32".into();
                assert!(matches!(a.save(&m).await?, Saved::Done));
                assert_eq!(
                    a.document(m.key.clone(), 0, String::new()).await?.rows[0].text,
                    "32"
                );
            }
        }
        check_collection_backup(&mut a).await?;
        // Exercise concurrent changes and destructive actions with a second connection.
        for (ty, field, before, after) in [
            ("hash", "f", "32", "changed"),
            ("list", "0", "32", "changed"),
            ("zset", "member", "32", "42"),
        ] {
            m.key = ty.as_bytes().to_vec();
            m.kind = ty.into();
            m.action = Action::Update;
            m.field = field.into();
            m.original = Some(before.into());
            m.text = after.into();
            if ty == "list" {
                other
                    .console(&["LPUSH".into(), "list".into(), "head".into()])
                    .await?;
            } else {
                assert!(matches!(other.save(&m).await?, Saved::Done));
            }
            assert!(matches!(a.save(&m).await?, Saved::Changed(_)));
        }
        m.key = b"zset".to_vec();
        m.kind = "zset".into();
        m.original = Some("42".into());
        other
            .console(&["ZADD".into(), "zset".into(), "42".into(), "taken".into()])
            .await?;
        m.action = Action::Rename("taken".into());
        assert!(a.save(&m).await.is_err());
        m.action = Action::Rename("renamed".into());
        // Rust rounds very small decimals to zero. Redis can reject the ZADD
        // inside EXEC but still run ZREM, losing the original member.
        m.text = "1e-999".into();
        let invalid = a.save(&m).await;
        let original = a.document(m.key.clone(), 0, String::new()).await?;
        assert!(original.rows.iter().any(|r| r.field == "member" && r.text == "42"));
        assert!(!original.rows.iter().any(|r| r.field == "renamed"));
        assert!(invalid.is_err());
        m.text = "4.2e1".into();
        assert!(matches!(a.save(&m).await?, Saved::Done));
        let z = a.document(m.key.clone(), 0, String::new()).await?;
        assert_eq!(
            z.rows.iter().map(|r| r.field.as_str()).collect::<Vec<_>>(),
            ["renamed", "taken"]
        );
        m.kind = "set".into();
        m.key = b"set".to_vec();
        m.field = "member".into();
        m.action = Action::Append;
        assert!(a.save(&m).await.is_err());
        m.action = Action::Remove;
        m.original = Some("member".into());
        assert!(matches!(a.save(&m).await?, Saved::Emptied));
        assert_eq!(a.pttl(&m.key).await?, -2);
        m.kind = "stream".into();
        m.key = b"stream".to_vec();
        m.field = "orders".into();
        m.action = Action::GroupAdd;
        assert!(matches!(a.save(&m).await?, Saved::Done));
        assert_eq!(
            a.document(m.key.clone(), 0, String::new())
                .await?
                .groups
                .len(),
            1
        );
        m.action = Action::GroupDelete;
        assert!(matches!(a.save(&m).await?, Saved::Done));
        assert!(a.save(&m).await.is_err());
        let stream = a.document(m.key.clone(), 0, String::new()).await?;
        assert!(stream.groups.is_empty());
        assert_eq!(stream.rows.len(), 1);
        a.console(&["SET".into(), "big".into(), "x".repeat(524_289)])
            .await?;
        let preview = a.document(b"big".to_vec(), 0, String::new()).await?;
        assert!(preview.truncated);
        assert_eq!(preview.rows[0].text.len(), 524_288);
        check_conflict_and_removal(&mut a).await?;
        check_lookups(&mut a, &p).await?;
        assert!(a.metrics().await[0].memory > 0);
        assert!(!a.slowlog().await.is_empty());
        Ok(())
    })
}

async fn check_multi_create(client: &mut Client) -> Result<()> {
    let row = |f: &str, t: &str| DraftRow {
        field: f.into(),
        text: t.into(),
    };
    for (kind, rows) in [
        ("hash", vec![row("name", "中文\n换行"), row("empty", "")]),
        (
            "list",
            vec![row("", "b"), row("", "a\nb"), row("", "b"), row("", "")],
        ),
        ("set", vec![row("猫", ""), row("dog", "")]),
        ("zset", vec![row("first", "-1.25"), row("second", "10")]),
        (
            "stream",
            vec![
                row("", r#"[["event","a"],["id","1"]]"#),
                row("", r#"[["event","b"]]"#),
            ],
        ),
    ] {
        let change = Change {
            action: Action::CreateRows(rows),
            key: format!("batch:{kind}").into_bytes(),
            kind: kind.into(),
            field: String::new(),
            text: String::new(),
            original: None,
            ttl: Some(300),
        };
        assert!(matches!(client.save(&change).await?, Saved::Done));
        let mut duplicate = change.clone();
        duplicate.ttl = Some(5);
        assert!(client.save(&duplicate).await.is_err());
        let d = client.document(change.key, 0, String::new()).await?;
        assert!(d.ttl > 5 && d.ttl <= 300);
        let mut entries: Vec<_> = d
            .rows
            .iter()
            .map(|r| (r.field.as_str(), r.text.as_str()))
            .collect();
        match kind {
            "hash" => {
                entries.sort_unstable();
                assert_eq!(entries, [("empty", ""), ("name", "中文\n换行")]);
            }
            "list" => assert_eq!(entries, [("0", "b"), ("1", "a\nb"), ("2", "b"), ("3", "")]),
            "set" => {
                entries.sort_unstable();
                assert_eq!(entries, [("dog", "dog"), ("猫", "猫")]);
            }
            "zset" => assert_eq!(entries, [("first", "-1.25"), ("second", "10")]),
            "stream" => {
                assert_eq!(entries.len(), 2);
                assert_ne!(entries[0].0, entries[1].0);
                assert_eq!(
                    serde_json::from_str::<Vec<[String; 2]>>(entries[0].1)?,
                    [["event", "a"], ["id", "1"]]
                );
                assert_eq!(
                    serde_json::from_str::<Vec<[String; 2]>>(entries[1].1)?,
                    [["event", "b"]]
                );
            }
            _ => unreachable!(),
        }
    }
    for (kind, rows) in [
        ("zset", vec![row("one", "1"), row("two", "NaN")]),
        ("stream", vec![row("", r#"[["id","1"]]"#), row("", "[]")]),
        ("hash", vec![row("same", "1"), row("same", "2")]),
    ] {
        let change = Change {
            action: Action::CreateRows(rows),
            key: format!("rejected:{kind}").into_bytes(),
            kind: kind.into(),
            field: String::new(),
            text: String::new(),
            original: None,
            ttl: None,
        };
        assert!(client.save(&change).await.is_err());
    }
    assert!(
        client
            .scan("rejected:*", Scan::default())
            .await?
            .keys
            .is_empty()
    );
    Ok(())
}

async fn check_multi_append(client: &mut Client, other: &Client) -> Result<()> {
    let row = |field: &str, text: &str| DraftRow {
        field: field.into(),
        text: text.into(),
    };
    let add = |kind: &str, rows: Vec<DraftRow>| Change {
        action: Action::AppendRows(rows, InsertAt::Tail),
        key: format!("batch:{kind}").into_bytes(),
        kind: kind.into(),
        field: String::new(),
        text: String::new(),
        original: None,
        ttl: None,
    };
    for (kind, existing, second) in [
        ("hash", "name", "empty"),
        ("set", "猫", "dog"),
        ("zset", "first", "second"),
    ] {
        let mut change = add(
            kind,
            vec![row("fresh", "10"), row(existing, "2"), row(second, "0")],
        );
        let key = change.key.clone();
        let before = client.document(key.clone(), 0, String::new()).await?;
        assert!(matches!(client.save(&change).await?,Saved::Occupied(indices) if indices == [1,2]));
        let after = client.document(key.clone(), 0, String::new()).await?;
        assert_eq!(after.total, Some(2));
        for old in &before.rows {
            assert!(
                after
                    .rows
                    .iter()
                    .any(|r| r.field == old.field && r.text == old.text)
            );
        }
        change.action =
            Action::AppendRows(vec![row("fresh", "10"), row("extra", "0")], InsertAt::Tail);
        assert!(
            matches!(client.save(&change).await?,Saved::Added(a) if a.count == 2 && a.first == "fresh")
        );
        let d = client.document(key.clone(), 0, String::new()).await?;
        assert_eq!(d.total, Some(4));
        assert!(
            d.rows
                .iter()
                .any(|r| r.field == "fresh" && (kind == "set" || r.text == "10"))
        );
        assert!(d.ttl > 0 && d.ttl <= before.ttl);
        // A score of zero and an empty hash value are still occupied.
        assert!(matches!(client.save(&change).await?,Saved::Occupied(indices) if indices == [0,1]));
        let repeat = add(kind, vec![row("dup", "1"), row("dup", "2")]);
        assert!(client.save(&repeat).await.is_err());
        assert_eq!(client.document(key, 0, String::new()).await?.total, Some(4));
    }
    let mut list = add("list", vec![row("", "x"), row("", "y")]);
    let key = list.key.clone();
    assert!(matches!(client.save(&list).await?,Saved::Added(a) if a.first == "4"));
    list.action = Action::AppendRows(vec![row("", "one"), row("", "two")], InsertAt::Head);
    assert!(matches!(client.save(&list).await?,Saved::Added(a) if a.first == "0"));
    let first = client.document(key.clone(), 0, String::new()).await?;
    assert_eq!(
        first
            .rows
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>(),
        ["one", "two", "b", "a\nb", "b", "", "x", "y"]
    );
    assert!(first.ttl > 0);
    list.ttl = Some(30);
    assert!(client.save(&list).await.is_err());
    let large = add("list", (0..60).map(|i| row("", &i.to_string())).collect());
    let Saved::Added(receipt) = client.save(&large).await? else {
        panic!("list append failed")
    };
    let (cursor, filter) = receipt.page(&first);
    let page = client.document(key, cursor, filter).await?;
    assert_eq!(page.rows[8].field, receipt.first);
    assert_eq!(page.rows[8].text, "0");
    assert_eq!(page.total, Some(68));
    assert!(page.next.is_some());
    let Saved::Added(last) = client.save(&add("list", vec![row("", "last")])).await? else {
        panic!("tail append failed")
    };
    let (cursor, filter) = last.page(&page);
    assert_eq!(cursor, 50);
    let tail = client.document(page.key, cursor, filter).await?;
    assert_eq!(tail.rows[18].text, "last");
    assert_eq!(tail.previous_offset(), Some(0));

    let pair = r#"[["event","created"],["id","1046"]]"#;
    let stream = add("stream", vec![row("", pair), row("", "[]")]);
    assert!(client.save(&stream).await.is_err());
    let before = client
        .document(stream.key.clone(), 0, String::new())
        .await?;
    assert_eq!(before.total, Some(2));
    let large = add("stream", (0..51).map(|_| row("", pair)).collect());
    let Saved::Added(receipt) = client.save(&large).await? else {
        panic!("stream append failed")
    };
    let (cursor, start) = receipt.page(&before);
    let page = client.document(stream.key, cursor, start).await?;
    assert_eq!(page.total, Some(53));
    assert_eq!(page.rows[0].field, receipt.first);
    assert_ne!(page.rows[0].field, page.rows[1].field);
    assert!(page.ttl > 0);
    assert_eq!(page.filter, receipt.first);
    let next_id = page.next_stream_id.clone().unwrap();
    let last = client
        .document(page.key.clone(), page.next.unwrap(), next_id.clone())
        .await?;
    assert_eq!(last.rows.len(), 1);
    assert_eq!(last.rows[0].field, next_id);
    let back = client.document(page.key, page.cursor, page.filter).await?;
    assert_eq!(back.rows[0].field, receipt.first);

    let mut missing = add("hash", vec![row("a", "1"), row("b", "2")]);
    missing.key = b"expired:hash".to_vec();
    assert!(matches!(client.save(&missing).await?, Saved::Missing));
    assert_eq!(
        other
            .console(&["EXISTS".into(), "expired:hash".into()])
            .await?
            .lines()
            .last(),
        Some("0")
    );
    other
        .console(&["SET".into(), "expired:hash".into(), "keep".into()])
        .await?;
    assert!(matches!(client.save(&missing).await?, Saved::Conflict(_)));
    assert_eq!(
        other
            .console(&["GET".into(), "expired:hash".into()])
            .await?
            .lines()
            .last(),
        Some("keep")
    );
    Ok(())
}

async fn check_key_ops(client: &mut Client) -> Result<()> {
    use desk_redis_client::Expiry;
    let source = b"v02:[*]:x\xff".to_vec();
    let dest = "v02:副本";
    let moved = "v02:新名";
    let mut change = Change::for_key(source.clone(), "string".into(), Action::Create);
    change.text = "keep".into();
    assert!(matches!(client.save(&change).await?, Saved::Done));
    assert_eq!(client.pttl(&source).await?, -1);
    for seconds in [0, i32::MAX as u64 + 1] {
        change.action = Action::Expire(Expiry::After(seconds));
        assert!(client.save(&change).await.is_err());
    }
    change.action = Action::Expire(Expiry::Extend(60));
    assert!(client.save(&change).await.is_err());
    change.action = Action::Expire(Expiry::At(1));
    assert!(client.save(&change).await.is_err());
    assert_eq!(client.pttl(&source).await?, -1);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs() as i64;
    change.action = Action::Expire(Expiry::At(now + 45));
    assert!(matches!(
        client.save(&change).await?,
        Saved::Ttl(40_000..=45_000)
    ));
    change.action = Action::Expire(Expiry::After(90));
    assert!(matches!(
        client.save(&change).await?,
        Saved::Ttl(88_000..=90_000)
    ));
    change.action = Action::Expire(Expiry::Extend(60));
    assert!(matches!(
        client.save(&change).await?,
        Saved::Ttl(145_000..=150_000)
    ));
    change.action = Action::CloneKey(dest.into());
    assert!(matches!(client.save(&change).await?, Saved::Done));
    assert!(client.pttl(dest.as_bytes()).await? > 140_000);
    assert!(client.save(&change).await.is_err());
    change.action = Action::RenameKey(dest.into());
    assert!(client.save(&change).await.is_err());
    assert!(client.pttl(&source).await? > 140_000);
    change.action = Action::RenameKey(moved.into());
    assert!(matches!(client.save(&change).await?, Saved::Done));
    assert_eq!(client.pttl(&source).await?, -2);
    assert!(client.pttl(moved.as_bytes()).await? > 140_000);
    change.action = Action::Expire(Expiry::Persist);
    assert!(matches!(client.save(&change).await?, Saved::Missing));
    change.key = moved.as_bytes().to_vec();
    assert!(matches!(client.save(&change).await?, Saved::Ttl(-1)));
    assert!(matches!(client.save(&change).await?, Saved::Ttl(-1)));
    let doc = client
        .document(change.key.clone(), 0, String::new())
        .await?;
    assert_eq!(doc.rows[0].text, "keep");
    assert_eq!(doc.ttl, -1);
    assert!(client.pttl(dest.as_bytes()).await? > 0);
    change.kind = "hash".into();
    change.action = Action::Delete;
    assert!(matches!(client.save(&change).await?, Saved::Conflict(_)));
    change.kind.clear();
    assert!(matches!(client.save(&change).await?, Saved::Done));
    assert_eq!(client.pttl(moved.as_bytes()).await?, -2);
    Ok(())
}

async fn check_bulk(client: &mut Client) -> Result<()> {
    use desk_redis_client::{
        Archive, ExpirationFilter, KeyFilter, Operation, Outcome, Progress, Target,
    };
    use std::sync::Arc;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("backup.json");
    let mut str_change = Change::for_key(b"bulk:string".to_vec(), "string".into(), Action::Create);
    str_change.text = "hello 中文".into();
    str_change.ttl = Some(600);
    let mut hash = Change::for_key(b"bulk:\xff".to_vec(), "hash".into(), Action::Create);
    hash.field = "name".into();
    hash.text = "Ada".into();
    for item in [&str_change, &hash] {
        assert!(matches!(client.save(item).await?, Saved::Done));
    }
    let mut filter = KeyFilter {
        kinds: vec!["hash".into(), "string".into()],
        expiration: ExpirationFilter::Permanent,
    };
    let found = client
        .scan_filtered("bulk:*", Scan::default(), &filter)
        .await?;
    assert_eq!(found.keys, vec![hash.key.clone()]);
    filter.expiration = ExpirationFilter::Timed {
        min: Some(100),
        max: Some(600),
    };
    assert_eq!(
        client
            .scan_filtered("bulk:*", Scan::default(), &filter)
            .await?
            .keys,
        vec![str_change.key.clone()]
    );
    filter.kinds = vec!["hash".into()];
    assert!(
        client
            .scan_filtered("bulk:*", Scan::default(), &filter)
            .await?
            .keys
            .is_empty()
    );
    let targets = vec![
        Target {
            key: str_change.key.clone(),
            kind: "string".into(),
        },
        Target {
            key: hash.key.clone(),
            kind: "hash".into(),
        },
    ];
    let p = Progress::default();
    let out = client
        .bulk(Operation::Export(targets.clone(), path.clone()), &p)
        .await?;
    assert_eq!(p.processed(), 2);
    assert!(
        out.items
            .iter()
            .all(|(_, v)| matches!(v, Outcome::Exported))
    );
    let file = Arc::new(Archive::read(&path)?);
    assert_eq!(file.count(), 2);
    assert_eq!(file.entry(1).0, hash.key);
    assert!(
        client
            .bulk(
                Operation::Export(targets.clone(), path.clone()),
                &Progress::default()
            )
            .await
            .is_err()
    );
    let duplicates = client
        .bulk(
            Operation::Import(file.clone(), String::new()),
            &Progress::default(),
        )
        .await?;
    assert!(
        duplicates
            .items
            .iter()
            .all(|(_, v)| matches!(v, Outcome::Skipped(_)))
    );
    let copies = client
        .bulk(
            Operation::Import(file, "copy:".into()),
            &Progress::default(),
        )
        .await?;
    assert!(
        copies
            .items
            .iter()
            .all(|(_, v)| matches!(v, Outcome::Imported))
    );
    let copied = client
        .document(b"copy:bulk:\xff".to_vec(), 0, String::new())
        .await?;
    assert_eq!(copied.rows[0].text, "Ada");
    assert_eq!(copied.ttl, -1);
    let text = client
        .document(b"copy:bulk:string".to_vec(), 0, String::new())
        .await?;
    assert_eq!(text.rows[0].text, "hello 中文");
    assert!((1..=600).contains(&text.ttl));
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    let mut incomplete = json.clone();
    incomplete["entries"][0]
        .as_object_mut()
        .unwrap()
        .remove("expires_at_ms");
    std::fs::write(&path, serde_json::to_vec(&incomplete)?)?;
    assert!(
        Archive::read(&path).is_err(),
        "missing TTL must not mean permanent"
    );
    json["entries"][0]["expires_at_ms"] = serde_json::json!(1);
    std::fs::write(&path, serde_json::to_vec(&json)?)?;
    let expired = client
        .bulk(
            Operation::Import(Arc::new(Archive::read(&path)?), "old:".into()),
            &Progress::default(),
        )
        .await?;
    assert!(matches!(expired.items[0].1, Outcome::Skipped(_)));
    assert_eq!(client.pttl(b"old:bulk:string").await?, -2);
    json["entries"][1]["key"] = json["entries"][0]["key"].clone();
    std::fs::write(&path, serde_json::to_vec(&json)?)?;
    assert!(Archive::read(&path).is_err());
    let ttl = client
        .bulk(
            Operation::Ttl(targets.clone(), Some(400)),
            &Progress::default(),
        )
        .await?;
    assert!(
        ttl.items
            .iter()
            .all(|(_, v)| matches!(v, Outcome::Ttl(390_000..=400_000)))
    );
    let persist = client
        .bulk(Operation::Ttl(targets.clone(), None), &Progress::default())
        .await?;
    assert!(
        persist
            .items
            .iter()
            .all(|(_, v)| matches!(v, Outcome::Ttl(-1)))
    );
    let stop = Progress::default();
    stop.cancel();
    assert!(
        client
            .bulk(Operation::Delete(targets.clone()), &stop)
            .await?
            .items
            .is_empty()
    );
    assert_eq!(client.pttl(b"bulk:string").await?, -1);
    let mut mixed = targets;
    mixed.push(Target {
        key: b"bulk:missing".to_vec(),
        kind: String::new(),
    });
    let done = client
        .bulk(Operation::Delete(mixed), &Progress::default())
        .await?;
    assert!(matches!(done.items[0].1, Outcome::Deleted));
    assert!(matches!(done.items[1].1, Outcome::Deleted));
    assert!(matches!(done.items[2].1, Outcome::Skipped(_)));
    assert_eq!(client.pttl(b"bulk:string").await?, -2);
    Ok(())
}

async fn check_collection_backup(c: &mut Client) -> Result<()> {
    use desk_redis_client::{Archive, Operation, Outcome, Progress, Target};
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("collections.json");
    let kinds = ["list", "hash", "zset", "set", "stream"];
    let targets = kinds
        .iter()
        .map(|k| Target {
            key: k.as_bytes().to_vec(),
            kind: k.to_string(),
        })
        .collect();
    let written = c
        .bulk(
            Operation::Export(targets, path.clone()),
            &Progress::default(),
        )
        .await?;
    assert!(
        written
            .items
            .iter()
            .all(|(_, o)| matches!(o, Outcome::Exported))
    );
    let restored = c
        .bulk(
            Operation::Import(std::sync::Arc::new(Archive::read(&path)?), "replay:".into()),
            &Progress::default(),
        )
        .await?;
    assert!(
        restored
            .items
            .iter()
            .all(|(_, o)| matches!(o, Outcome::Imported))
    );
    for k in kinds {
        let from = c.document(k.as_bytes().to_vec(), 0, String::new()).await?;
        let to = c
            .document(format!("replay:{k}").into_bytes(), 0, String::new())
            .await?;
        assert_eq!(
            (
                from.kind,
                from.rows[0].field.as_str(),
                from.rows[0].text.as_str()
            ),
            (to.kind, to.rows[0].field.as_str(), to.rows[0].text.as_str())
        );
    }
    Ok(())
}

// DB 31 already has "test-db". Keep the marker unique to it while checking
// that INFO, CLIENT LIST and SLOWLOG still describe the whole node.
async fn check_database_scopes(client: &mut Client, node: &str) -> Result<()> {
    use desk_redis_client::{Selection, SlowEntry, SurveyOptions};
    assert!(
        client
            .console(&["seLect".into(), "31".into()])
            .await
            .is_err()
    );
    assert_eq!(client.pttl(b"test-db").await?, -2);
    let config =
        |limit: &str| ["CONFIG", "SET", "slowlog-log-slower-than", limit].map(String::from);
    client.console(&config("0")).await?;
    client.console(&["STRLEN".into(), "test-db".into()]).await?;
    client.console(&config("10000")).await?;
    for db in [31, 0, 31, 0] {
        assert!(matches!(
            client.select_database(db).await?,
            Selection::Applied
        ));
        let value = client.console(&["GET".into(), "test-db".into()]).await?;
        assert_eq!(value.ends_with("saved"), db == 31);
        let report = client
            .survey_source()
            .run(
                SurveyOptions {
                    pattern: "test-db".into(),
                    ..Default::default()
                },
                &Default::default(),
            )
            .await?;
        assert_eq!(report.measured, usize::from(db == 31));
        assert!(
            report
                .rows
                .iter()
                .all(|r| r.node == node && r.key.as_ref() == b"test-db")
        );
        let metrics = client.metrics().await.remove(0);
        assert_eq!(metrics.node, node);
        assert_eq!(metrics.key_counts.unwrap().get(&31), Some(&1));
        assert!(
            client
                .peers()
                .await
                .rows
                .iter()
                .any(|p| p.node == node && p.caller == Some(p.id) && p.db == Some(db))
        );
        assert!(
            client.slowlog().await.iter().any(|entry| matches!(entry,
            SlowEntry::Query {node: source, command, ..} if source == node && command == "STRLEN"))
        );
    }
    Ok(())
}

async fn check_operations(client: &mut Client, profile: &Profile, secrets: &Secrets) -> Result<()> {
    use desk_redis_client::{SurveyOptions, SurveyProgress};
    for line in [
        "SET ops:a hello EX 120",
        "RPUSH ops:queue a b c",
        "SADD ops:set a b",
        "HSET ops:hash a x b y",
        "ZADD ops:rank 10 one",
        "XADD ops:events * field value",
        "SET another:skip ignored",
    ] {
        client
            .console(
                &line
                    .split_whitespace()
                    .map(String::from)
                    .collect::<Vec<_>>(),
            )
            .await?;
    }
    let options = SurveyOptions {
        pattern: "ops:*".into(),
        min_bytes: u64::MAX,
        min_members: 3,
        limit: 100,
    };
    let report = client
        .survey_source()
        .run(options.clone(), &Default::default())
        .await?;
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(report.measured, 6);
    assert_eq!(report.hits, 1); // string length in bytes must not count as members
    assert_eq!(report.groups[0].len(), 6);
    assert_eq!(report.groups[1][0].0, "ops:");
    assert_eq!(report.groups[1][0].1.bytes, report.bytes);
    assert_eq!(report.groups[2].len(), 2);
    assert!(report.rows.windows(2).all(|w| w[0].memory >= w[1].memory));
    let string = report.rows.iter().find(|r| r.kind == "string").unwrap();
    assert_eq!(string.length, Some(5));
    assert!(string.ttl.is_some_and(|t| t > 0));
    // The account can see types, TTLs and lengths, but not MEMORY USAGE.
    let acl = "ACL SETUSER ops-reader on >fixture-only ~ops:* +ping +scan +type +ttl +strlen +llen +hlen +scard +zcard +xlen";
    client
        .console(&acl.split_whitespace().map(String::from).collect::<Vec<_>>())
        .await?;
    let limited_user = Client::open(
        Profile {
            user: "ops-reader".into(),
            ..profile.clone()
        },
        Secrets {
            password: "fixture-only".into(),
            ..Default::default()
        },
    )
    .await?;
    let no_mem = limited_user
        .survey_source()
        .run(options.clone(), &Default::default())
        .await?;
    assert!(no_mem.partial.is_some());
    assert_eq!(no_mem.measured, 0);
    assert_eq!(no_mem.rows.len(), 6);
    assert_eq!(no_mem.hits, 1);
    assert!(no_mem.warnings.iter().any(|v| v.contains("MEMORY")));
    let stopped = SurveyProgress::default();
    stopped.cancel();
    let result = client
        .survey_source()
        .run(options.clone(), &stopped)
        .await?;
    assert_eq!(result.partial, Some("已停止"));
    assert_eq!(result.rounds, 0);
    let limited = client
        .survey_source()
        .run(
            SurveyOptions {
                limit: 2,
                ..options
            },
            &Default::default(),
        )
        .await?;
    assert_eq!(limited.scanned, 2);
    assert!(limited.partial.is_some());
    let metrics = client.metrics().await;
    assert!(
        metrics[0].peak.is_some() && metrics[0].rss.is_some() && metrics[0].max_memory == Some(0)
    );
    let mut disposable = Client::open(profile.clone(), secrets.clone()).await?;
    let target = disposable
        .peers()
        .await
        .rows
        .into_iter()
        .find(|p| p.caller == Some(p.id))
        .unwrap();
    let rows = client.peers().await.rows;
    let me = rows.iter().find(|p| p.caller == Some(p.id)).unwrap();
    assert!(client.disconnect_peer(me).await.is_err());
    let victim = rows
        .iter()
        .find(|p| p.id == target.id && p.addr == target.addr)
        .unwrap();
    let mut stale = victim.clone();
    stale.addr.push('0');
    assert!(client.disconnect_peer(&stale).await.is_err());
    disposable.ping().await?;
    client.disconnect_peer(victim).await?;
    assert!(disposable.ping().await.is_err());
    assert!(client.disconnect_peer(victim).await.is_err());
    client.ping().await?;
    client
        .console(
            &"DEL ops:a ops:queue ops:set ops:hash ops:rank ops:events another:skip"
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
        )
        .await?;
    Ok(())
}

async fn check_copy(a: &mut Client, p: &Profile, s: &Secrets) -> Result<()> {
    use desk_redis_client::{Operation, Outcome, Progress, Target};
    let mut b = Client::open(Profile { db: 1, ..p.clone() }, s.clone()).await?;
    let mut targets = vec![];
    for key in [b"copy:source".to_vec(), b"copy:\xff".to_vec()] {
        let mut m = Change::for_key(key.clone(), "string".into(), Action::Create);
        m.text = "demo".into();
        m.ttl = Some(300);
        a.save(&m).await?;
        targets.push(Target {
            key,
            kind: "string".into(),
        });
    }
    let key = targets[0].key.clone();
    let mut m = Change::for_key(
        key.clone(),
        "string".into(),
        Action::CopyToDb(key.clone(), 1),
    );
    assert!(matches!(a.save(&m).await?, Saved::Done));
    assert!(matches!(a.save(&m).await?, Saved::Conflict(_)));
    m.action = Action::CopyToDb(b"copy:other".to_vec(), 0);
    assert!(a.save(&m).await.is_err());
    m.action = Action::CopyToDb(b"copy:other".to_vec(), 1);
    assert!(matches!(a.save(&m).await?, Saved::Done));
    assert_eq!(a.pttl(b"copy:other").await?, -2);
    assert_eq!(
        b.document(b"copy:other".to_vec(), 0, String::new())
            .await?
            .rows[0]
            .text,
        "demo"
    );
    let report = a
        .bulk(
            Operation::CopyToDb(targets.clone(), 1),
            &Progress::default(),
        )
        .await?;
    assert!(matches!(report.items[0].1, Outcome::Skipped(_)));
    assert!(matches!(report.items[1].1, Outcome::Copied));
    for target in targets {
        assert!(b.pttl(&target.key).await? > 290000);
        assert!(a.pttl(&target.key).await? > 290000);
    }
    Ok(())
}

async fn check_conflict_and_removal(c: &mut Client) -> Result<()> {
    let mut m = Change::for_key(b"big".to_vec(), "string".into(), Action::Update);
    m.text = "draft".into();
    m.original = Some("original".into());
    assert!(matches!(c.save(&m).await?, Saved::Conflict(msg) if msg.contains("上限")));
    for (kind, args) in [
        ("hash", "HSET rm:hash one 1 two 2"),
        ("zset", "ZADD rm:zset 1 one 2 two"),
        ("set", "SADD rm:set one two"),
    ] {
        c.console(
            &args
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
        )
        .await?;
        m = Change::for_key(
            format!("rm:{kind}").into_bytes(),
            kind.into(),
            Action::Remove,
        );
        m.field = "one".into();
        m.original = Some(if kind == "set" { "one" } else { "1" }.into());
        assert!(matches!(c.save(&m).await?, Saved::Done));
        // A diagnostic must never be used as the next editable baseline.
        assert!(matches!(c.save(&m).await?, Saved::Conflict(msg) if msg.contains("已删除")));
        m.field = "two".into();
        m.original = Some(if kind == "set" { "two" } else { "2" }.into());
        assert!(matches!(c.save(&m).await?, Saved::Emptied));
        assert_eq!(c.pttl(&m.key).await?, -2);
    }
    Ok(())
}

async fn check_lookups(a: &mut Client, p: &Profile) -> Result<()> {
    use desk_redis_client::{ExpirationFilter, KeyFilter, MemberMode::*};
    for line in [
        "SET locate:[*]? literal",
        "SET locate:x other",
        "HSET locate:h city 深圳 code 42",
        "SADD locate:s alice bob",
        "ZADD locate:z 42 low 81 middle 92 high 92 highest",
        "ACL SETUSER point-reader on >fixture-only ~locate:* +ping +type +ttl +getrange +hget +sismember +zscore +zrank +zrevrank +lindex",
    ] {
        a.console(
            &line
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>(),
        )
        .await?;
    }
    // There is deliberately no SCAN, HSCAN, SSCAN or range permission.
    let mut limited = Client::open(
        Profile {
            user: "point-reader".into(),
            ..p.clone()
        },
        Secrets {
            password: "fixture-only".into(),
            ..Default::default()
        },
    )
    .await?;
    let literal = b"locate:[*]?".to_vec();
    assert!(limited.scan("*", Scan::default()).await.is_err());
    let mut filter = KeyFilter {
        kinds: vec!["string".into()],
        expiration: ExpirationFilter::Permanent,
    };
    let batch = limited.lookup(literal.clone(), &filter).await?;
    assert!(batch.next.is_none());
    assert_eq!(batch.keys, std::slice::from_ref(&literal));
    filter.kinds[0] = "hash".into();
    assert!(
        limited
            .lookup(literal.clone(), &filter)
            .await?
            .keys
            .is_empty()
    );
    filter.kinds.clear();
    filter.expiration = ExpirationFilter::Timed {
        min: None,
        max: None,
    };
    assert!(limited.lookup(literal, &filter).await?.keys.is_empty());
    assert!(
        limited
            .lookup(b"locate:missing".to_vec(), &KeyFilter::default())
            .await?
            .keys
            .is_empty()
    );
    let doc = limited
        .read_page(b"locate:h".to_vec(), 0, "city".into(), Exact)
        .await?;
    assert_eq!(doc.rows[0].text, "深圳");
    assert_eq!(doc.total, None);
    assert!(
        limited
            .read_page(b"locate:h".to_vec(), 0, "*".into(), Exact)
            .await?
            .rows
            .is_empty()
    );
    for (member, count) in [("alice", 1), ("carol", 0)] {
        assert_eq!(
            limited
                .read_page(b"locate:s".to_vec(), 0, member.into(), Exact)
                .await?
                .rows
                .len(),
            count
        );
    }
    let rank = limited
        .read_page(b"locate:z".to_vec(), 0, "middle".into(), Exact)
        .await?;
    assert_eq!(rank.rows[0].text, "81");
    assert_eq!(rank.ranks, Some((2, 3)));
    let desc = a
        .read_page(b"locate:z".to_vec(), 0, String::new(), Descending)
        .await?;
    assert_eq!(desc.rows[0].field, "highest");
    let value = a
        .read_page(b"locate:h".to_vec(), 0, "圳".into(), Value)
        .await?;
    assert_eq!(value.rows[0].field, "city");
    let mut list = vec!["RPUSH".into(), "locate:l".into()];
    list.extend((0..907).map(|i| format!("event-{i}")));
    a.console(&list).await?;
    let last = limited
        .read_page(b"locate:l".to_vec(), 0, "-1".into(), Exact)
        .await?;
    assert_eq!(last.rows[0].text, "event-906");
    assert!(
        limited
            .read_page(b"locate:l".to_vec(), 0, "bad".into(), Exact)
            .await
            .is_err()
    );
    let mut page = Some(0);
    let mut found = vec![];
    let mut batches = 0;
    while let Some(cursor) = page {
        let doc = a
            .read_page(b"locate:l".to_vec(), cursor, "event-906".into(), Value)
            .await?;
        batches += 1;
        assert!(batches <= 3);
        assert_eq!(doc.total, Some(907));
        found.extend(doc.rows);
        page = doc.next;
    }
    assert_eq!(batches, 3);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].field, "906");
    for i in 1..=65 {
        a.console(&[
            "XADD".into(),
            "locate:stream".into(),
            format!("{i}-0"),
            "field".into(),
            i.to_string(),
        ])
        .await?;
    }
    let messages = a
        .read_page(b"locate:stream".to_vec(), 0, "4-0 60-0".into(), Range)
        .await?;
    assert_eq!(messages.rows[0].field, "4-0");
    let tail = a
        .read_page(
            messages.key,
            messages.next.unwrap(),
            messages.next_stream_id.unwrap(),
            Range,
        )
        .await?;
    assert_eq!(tail.rows.len(), 7);
    assert_eq!(tail.rows.last().unwrap().field, "60-0");
    assert!(tail.next.is_none());
    Ok(())
}

async fn check_grid(c: &mut Client, other: &Client) -> Result<()> {
    use desk_redis_client::HashEdit;
    let run = |line: &str| {
        line.split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    c.console(&run("HSET grid a one b two secret old")).await?;
    c.console(&run("EXPIRE grid 300")).await?;
    let field_ttl = c
        .console(&run("HPEXPIRE grid 90000 FIELDS 1 a"))
        .await
        .is_ok();
    let changes = vec![
        HashEdit {
            field: "a".into(),
            original: Some("one".into()),
            value: "中文\n新值".into(),
        },
        HashEdit {
            field: "b".into(),
            original: Some("two".into()),
            value: "".into(),
        },
        HashEdit {
            field: "new".into(),
            original: None,
            value: "insert".into(),
        },
    ];
    let patch = |rows| {
        Change::for_key(
            b"grid".to_vec(),
            "hash".to_string(),
            Action::PatchHash(rows),
        )
    };
    let mut duplicate = changes.clone();
    duplicate.push(changes[0].clone());
    assert!(c.save(&patch(duplicate)).await.is_err());
    other
        .console(&run("HSET grid b concurrent new outside"))
        .await?;
    let Saved::HashConflicts(latest) = c.save(&patch(changes.clone())).await? else {
        panic!("expected field conflicts")
    };
    assert_eq!(latest.len(), 2);
    assert_eq!(latest["b"].as_deref(), Some("concurrent"));
    assert_eq!(latest["new"], None);
    assert_eq!(
        c.console(&run("HGET grid a"))
            .await?
            .split_once('\n')
            .unwrap()
            .1,
        "one"
    );
    assert_eq!(
        c.console(&run("HGET grid new"))
            .await?
            .split_once('\n')
            .unwrap()
            .1,
        "outside"
    );
    other.console(&run("HDEL grid new")).await?;
    other.console(&run("HSET grid b two")).await?;
    let saved = c.save(&patch(changes.clone())).await;
    if field_ttl
        && saved.is_err()
        && c.console(&run("COMMAND INFO HSETEX"))
            .await?
            .contains("nil")
    {
        // Redis 7.4 knows HPTTL but cannot retain TTL when updating a field.
        assert_eq!(
            c.console(&run("HGET grid a"))
                .await?
                .split_once('\n')
                .unwrap()
                .1,
            "one"
        );
        return Ok(());
    }
    assert!(matches!(saved?, Saved::Done));
    assert_eq!(
        c.console(&run("HGET grid a"))
            .await?
            .split_once('\n')
            .unwrap()
            .1,
        "中文\n新值"
    );
    assert_eq!(
        c.console(&run("HGET grid b"))
            .await?
            .split_once('\n')
            .unwrap()
            .1,
        ""
    );
    assert_eq!(
        c.console(&run("HGET grid new"))
            .await?
            .split_once('\n')
            .unwrap()
            .1,
        "insert"
    );
    assert_eq!(
        c.console(&run("HGET grid secret"))
            .await?
            .split_once('\n')
            .unwrap()
            .1,
        "old"
    );
    assert!(matches!(c.pttl(b"grid").await?, 1..=300000));
    if field_ttl {
        let remaining = c.console(&run("HPTTL grid FIELDS 1 a")).await?;
        assert!((1..=90000).contains(&remaining.lines().last().unwrap().parse::<i64>()?));
    }
    other.console(&run("DEL grid")).await?;
    assert!(matches!(c.save(&patch(changes)).await?, Saved::Missing));
    assert_eq!(c.pttl(b"grid").await?, -2);
    Ok(())
}

// Length and type metadata are optional when the user did not ask for a filter.
// Never suppress errors on a page read or a required TTL/type predicate.
async fn check_page_rights(admin: &Client, p: &Profile) -> Result<()> {
    use desk_redis_client::{ExpirationFilter, KeyFilter};
    let run = |line: &str| {
        line.split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>()
    };
    admin
        .console(&run(
            "ACL SETUSER page-test on >temporary ~acl:* +ping +type +ttl +lrange +scan",
        ))
        .await?;
    admin.console(&run("RPUSH acl:list a b c")).await?;
    let mut reader = Client::open(
        Profile {
            user: "page-test".into(),
            ..p.clone()
        },
        Secrets {
            password: "temporary".into(),
            ..Default::default()
        },
    )
    .await?;
    let doc = reader
        .document(b"acl:list".to_vec(), 1, String::new())
        .await?;
    assert_eq!(doc.rows.len(), 2);
    assert_eq!(doc.total, None);
    let mut filter = KeyFilter {
        kinds: vec!["list".into()],
        expiration: ExpirationFilter::Permanent,
    };
    let batch = reader
        .scan_filtered("acl:*", Scan::default(), &filter)
        .await?;
    assert_eq!(batch.keys, [b"acl:list"]);
    admin
        .console(&run("ACL SETUSER page-test -lrange +llen"))
        .await?;
    assert!(
        reader
            .document(b"acl:list".to_vec(), 0, String::new())
            .await
            .is_err()
    );
    admin.console(&run("ACL SETUSER page-test -type")).await?;
    assert!(
        reader
            .scan_filtered("acl:*", Scan::default(), &filter)
            .await
            .is_err()
    );
    filter.kinds.clear();
    assert_eq!(
        reader
            .scan_filtered("acl:*", Scan::default(), &filter)
            .await?
            .keys,
        [b"acl:list"]
    );
    admin.console(&run("ACL SETUSER page-test -ttl")).await?;
    assert!(
        reader
            .scan_filtered("acl:*", Scan::default(), &filter)
            .await
            .is_err()
    );
    admin.console(&run("ACL DELUSER page-test")).await?;
    admin.console(&run("DEL acl:list")).await?;
    Ok(())
}
