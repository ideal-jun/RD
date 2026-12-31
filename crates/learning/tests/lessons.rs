use desk_learning::{COMMANDS, Course, GROUPS, LABS, command};

fn new() -> Course {
    Course::new(Default::default())
}
fn run(c: &mut Course, line: &str) -> String {
    c.submit(line);
    c.room().log().back().unwrap().output.clone()
}

#[test]
fn every_document_has_an_executable_example_and_help() {
    let mut names = std::collections::BTreeSet::new();
    for d in COMMANDS {
        assert!(names.insert(d.name));
        assert!(d.details.iter().all(|section| !section.is_empty()));
        assert!(!d.examples.is_empty());
        assert!(d.help().contains(d.syntax));
        assert!(d.matches(d.name));
        assert!(d.matches(d.title));
        for example in d.examples {
            let mut c = new();
            if let Some(setup) = example.setup {
                let result = run(&mut c, setup);
                assert!(
                    !result.starts_with(['#', '(']) || result.starts_with("(integer)"),
                    "{setup} -> {result}"
                );
            }
            assert!(example.line.starts_with(d.name));
            let output = run(&mut c, example.line);
            if matches!(example.title, "类型不匹配" | "无效计数器") {
                assert!(output.starts_with("(error)"))
            } else {
                assert!(
                    !output.starts_with(['#', 'I']) && !output.starts_with("(error)"),
                    "{} -> {output}",
                    example.line
                )
            }
        }
    }
    for g in GROUPS {
        assert!(run(&mut new(), &format!("help {}", g.tag)).contains('·'));
    }
    assert!(command("zAdD").unwrap().matches("排行榜"));
    assert!(run(&mut new(), "help 排行榜").contains("ZRANGE"));
}

#[test]
fn continuous_input_clear_and_history_do_not_reset_keys() {
    let mut c = new();
    assert!(c.progress.practiced.is_empty());
    assert_eq!(run(&mut c, "SET demo 41"), "OK");
    assert_eq!(c.choices("inc"), ["INCR"]);
    assert_eq!(run(&mut c, "INCR demo"), "(integer) 42");
    assert_eq!(c.choices("get de"), ["demo"]);
    assert_eq!(run(&mut c, "GET demo"), "\"42\"");
    assert_eq!(c.progress.practiced.len(), 3);
    c.submit("clear");
    assert!(c.room().log().is_empty());
    let line = c.room_mut().recall(true, "unfinished").unwrap();
    assert_eq!(line, "GET demo");
    assert_eq!(c.room_mut().recall(false, &line).unwrap(), "unfinished");
    assert_eq!(run(&mut c, &line), "\"42\"");
    assert!(c.choices("help @s").contains(&"@string".to_owned()));
    assert_eq!(c.choices("ZRANGE weekly 0 1 w"), ["WITHSCORES"]);
    assert_eq!(c.choices("SET demo 5 k"), ["KEEPTTL"]);
    assert_eq!(c.choices(":la"), [":lab"]);
}

#[test]
fn strings_quoted_values_and_input_errors() {
    let mut c = new();
    assert_eq!(run(&mut c, "ping"), "PONG");
    assert_eq!(run(&mut c, "SeT \"书 名\" '你好 Redis'"), "OK");
    assert_eq!(c.choices("GET 书"), ["\"书 名\""]);
    assert_eq!(run(&mut c, "GET \"书 名\""), "\"你好 Redis\"");
    assert_eq!(run(&mut c, "SET #tag \"\""), "OK");
    assert_eq!(run(&mut c, "GET #tag"), "\"\"");
    assert_eq!(run(&mut c, "GET nope"), "(nil)");
    assert_eq!(run(&mut c, "SET x \"missing"), "Invalid argument(s)");
    assert!(run(&mut c, "SET x a\nSET x b").starts_with('#'));
    assert_eq!(run(&mut c, "GET x"), "(nil)");
    assert!(run(&mut c, "GET weekly").starts_with("(error) WRONGTYPE"));
    assert!(run(&mut c, "GET").contains("wrong number"));
    assert_eq!(run(&mut c, "SET number 9223372036854775807"), "OK");
    assert!(run(&mut c, "INCR number").contains("overflow"));
    assert_eq!(run(&mut c, "GET number"), "\"9223372036854775807\"");
}

#[test]
fn expired_keys_conditions_and_overwrite() {
    let mut c = new();
    c.switch(2);
    for (line, expected) in [
        ("SET k a NX PX 5900", "OK"),
        ("TTL k", "(integer) 6"),
        ("SET k b NX EX 60", "(nil)"),
        ("SET k b XX KEEPTTL", "OK"),
        ("TTL k", "(integer) 6"),
        ("EXPIRE k 5 GT", "(integer) 0"),
        ("EXPIRE k 5 LT", "(integer) 1"),
        ("EXPIRE k 9 NX", "(integer) 0"),
        ("EXPIRE k 8 XX GT", "(integer) 1"),
        ("TTL k", "(integer) 8"),
        ("SET k c", "OK"),
        ("TTL k", "(integer) -1"),
        ("EXPIRE k 3", "(integer) 1"),
        ("EXPIRE k 0", "(integer) 1"),
        ("TTL k", "(integer) -2"),
        ("SET k d XX", "(nil)"),
    ] {
        assert_eq!(run(&mut c, line).lines().next(), Some(expected), "{line}")
    }
    c.switch(0);
    c.submit("SET k a EX 60");
    assert!(run(&mut c, "SET k b EX 1 PX 2").contains("syntax error"));
    assert_eq!(run(&mut c, "GET k"), "\"a\"");
    c.submit(":time 60");
    assert_eq!(run(&mut c, "GET k"), "(nil)");
    assert!(c.choices("GET k").is_empty());
    c.submit("SET k a PX 2");
    std::thread::sleep(std::time::Duration::from_millis(10));
    assert_eq!(run(&mut c, "TTL k"), "(integer) -2");
}

#[test]
fn collections_update_atomically_and_read_in_order() {
    let mut c = new();
    for (line, result) in [
        ("LPUSH recent A B C", "(integer) 3"),
        ("LRANGE recent -2 -1", "1) \"B\"\n2) \"A\""),
        ("LRANGE recent 0 -5", "(empty array)"),
        ("SADD checkin Lin Lin Bo", "(integer) 2"),
        ("SMEMBERS checkin", "1) \"Bo\"\n2) \"Lin\""),
        ("HSET user name Lin city Hangzhou", "(integer) 2"),
        ("HSET user city Suzhou", "(integer) 0"),
        ("HGET user city", "\"Suzhou\""),
        (
            "HGETALL user",
            "1) \"city\"\n2) \"Suzhou\"\n3) \"name\"\n4) \"Lin\"",
        ),
        ("EXISTS weekly missing weekly", "(integer) 2"),
        ("TYPE user", "hash"),
        ("KEYS w??k*", "1) \"weekly\""),
        ("ZADD weekly 99 Bo", "(integer) 0"),
        (
            "ZRANGE weekly 0 1 REV WITHSCORES",
            "1) \"Bo\"\n2) \"99\"\n3) \"Tao\"\n4) \"98\"",
        ),
        ("ZADD tied 10 a 10 b", "(integer) 2"),
        ("ZRANGE tied 0 -1 REV", "1) \"b\"\n2) \"a\""),
    ] {
        assert_eq!(run(&mut c, line), result, "{line}")
    }
    assert!(run(&mut c, "ZADD weekly 2 Lin oops Bo").contains("float"));
    assert_eq!(run(&mut c, "ZSCORE weekly Lin"), "\"92\"");
    assert_eq!(run(&mut c, "ZCARD weekly"), "(integer) 3");
    assert_eq!(run(&mut c, "DEL user user recent"), "(integer) 2");
}

#[test]
fn help_and_why_leave_last_reply_intact() {
    let mut c = new();
    c.submit("ZADD weekly 99 Bo");
    c.submit("? SET");
    let explanation = run(&mut c, ":why");
    assert!(explanation.contains("85") && explanation.contains("99"));
    assert_eq!(run(&mut c, "ZSCORE weekly Bo"), "\"99\"");
}

#[test]
fn each_lab_is_solvable_and_reset_preserves_completion() {
    let mut c = new();
    for (i, lab) in LABS.iter().enumerate() {
        c.submit(&format!(":lab {}", i + 1));
        assert_eq!(c.active(), i + 1);
        assert!(c.room().log().is_empty());
        for _ in 0..=lab.tasks.len() {
            if c.task().is_none() {
                break;
            }
            let step = c.room().step();
            c.submit(":hint");
            let line = c.submit(":answer").unwrap();
            assert_eq!(c.room().step(), step);
            c.submit(line);
        }
        assert_eq!(c.room().step(), lab.tasks.len());
        assert!(c.progress.completed.contains(&i));
        c.submit(":reset");
        assert_eq!(c.room().step(), 0);
        assert!(c.progress.completed.contains(&i));
        c.submit(":exit");
        assert_eq!(c.active(), 0);
    }
    assert_eq!(run(&mut c, "ZSCORE weekly Bo"), "\"85\"");
}

#[test]
fn rate_limit_requires_one_atomic_command_and_verified_expiry() {
    let mut c = new();
    c.switch(1);
    c.submit("SET sms:42 sent");
    c.submit("EXPIRE sms:42 60");
    assert_eq!(c.room().step(), 0);
    c.submit(":retry");
    c.submit("set sms:42 sent px 60000 nx");
    c.submit("set sms:42 retry nx ex 60");
    c.submit("ttl sms:42");
    assert_eq!(c.room().step(), 3);
    c.submit("DEL sms:42");
    c.submit("TTL sms:42");
    assert_eq!(c.room().step(), 3);
    c.submit(":retry");
    c.submit(":time 30");
    assert_eq!(c.answer(), Some(":time 60"));
    c.submit(":time 30");
    c.submit("TTL sms:42");
    assert!(c.task().is_none());
}

#[test]
fn rooms_keep_separate_keys_and_recall_and_restore_checkpoints() {
    let mut c = new();
    c.submit("SET views:7 42");
    c.switch(2);
    c.submit("INCR views:7");
    c.submit("SET views:7 90");
    c.switch(3);
    assert_eq!(c.room().step(), 0);
    assert!(c.choices("get ").is_empty());
    assert!(c.room_mut().recall(true, "").is_none());
    c.switch(2);
    assert_eq!(c.room().step(), 1);
    c.submit(":retry");
    c.submit("INCR views:7");
    assert_eq!(c.room().step(), 2);
    c.switch(0);
    assert_eq!(run(&mut c, "GET views:7"), "\"42\"");
}

#[test]
fn unsupported_commands_are_local_and_sensitive_input_is_not_retained() {
    let mut c = new();
    c.submit("SET sample 23");
    for raw in [
        "AUTH secret",
        "\"AUTH\" secret",
        "acl setuser secret",
        "CONFIG SET requirepass secret",
        "redis://user:secret@localhost",
        "HELLO 3 AUTH default secret",
    ] {
        c.submit(raw);
        assert_eq!(c.room().log().back().unwrap().line, "…");
    }
    assert_eq!(c.room_mut().recall(true, "").unwrap(), "SET sample 23");
    assert!(run(&mut c, "FLUSHALL").contains("未收录"));
    assert_eq!(run(&mut c, "GET sample"), "\"23\"");
    for i in 0..200 {
        c.submit(&format!("PING {i}"));
    }
    assert!(c.room().log().len() <= 120);
}
