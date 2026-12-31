pub struct Task {
    pub title: &'static str,
    pub instruction: &'static str,
    pub answer: &'static str,
}
pub struct Lab {
    pub title: &'static str,
    pub icon: &'static str,
    pub commands: &'static str,
    pub key: &'static str,
    pub tasks: &'static [Task],
}
pub static LABS: &[Lab] = &[
    Lab {
        title: "验证码限发",
        icon: "timer",
        commands: "SET · TTL",
        key: "sms:42",
        tasks: &[
            Task {
                title: "让同一用户 60 秒内只能申请一次",
                instruction: "用一条命令把 sms:42 写为 sent。仅当键不存在时写入，并设置 60 秒有效期。",
                answer: "SET sms:42 sent NX EX 60",
            },
            Task {
                title: "尝试重复写入，验证旧值仍在",
                instruction: "再次使用 NX，将值改为 retry。预期返回空值，原标记仍然生效。",
                answer: "SET sms:42 retry NX EX 60",
            },
            Task {
                title: "检查还剩多少秒",
                instruction: "使用 TTL 查询 sms:42。模拟时钟尚未前进。",
                answer: "TTL sms:42",
            },
            Task {
                title: "快进 60 秒，验证标记已过期",
                instruction: "输入 :time 60，再查一次 TTL。键消失时会返回 -2。",
                answer: "TTL sms:42",
            },
        ],
    },
    Lab {
        title: "文章阅读量",
        icon: "book-open-text",
        commands: "INCR · GET",
        key: "views:7",
        tasks: &[
            Task {
                title: "记录第一次阅读",
                instruction: "用 INCR 为文章 views:7 记录一次阅读，不需要先写 0。",
                answer: "INCR views:7",
            },
            Task {
                title: "再增加一次阅读",
                instruction: "再用一次 INCR，让阅读量达到 2。",
                answer: "INCR views:7",
            },
            Task {
                title: "读回计数器",
                instruction: "用 GET 读取 views:7，比较这一次和上一次回复的类型。",
                answer: "GET views:7",
            },
        ],
    },
    Lab {
        title: "游戏排行榜",
        icon: "trophy",
        commands: "ZADD · ZRANGE",
        key: "weekly",
        tasks: &[
            Task {
                title: "写入三位玩家的分数",
                instruction: "用 ZADD 向 weekly 写入 Lin 92 分、Bo 85 分和 Tao 98 分。",
                answer: "ZADD weekly 92 Lin 85 Bo 98 Tao",
            },
            Task {
                title: "让 Bo 超过榜首",
                instruction: "在 weekly 中将 Bo 更新为 99 分。留意为什么会返回 0。",
                answer: "ZADD weekly 99 Bo",
            },
            Task {
                title: "取前两名和分数",
                instruction: "用 ZRANGE 倒序读取 weekly 前两名，并返回他们的分数。",
                answer: "ZRANGE weekly 0 1 REV WITHSCORES",
            },
        ],
    },
];

use super::engine::{Database, Reply, Value};

/// Check both the operation and its effect. For example a plain SET followed
/// by EXPIRE cannot pass the atomic rate limit exercise.
pub(crate) fn passes(
    lab: usize,
    step: usize,
    db: &Database,
    name: &str,
    args: &[String],
    reply: &Reply,
) -> bool {
    use Reply::*;
    let key = LABS[lab].key;
    if !args.first().is_some_and(|k| k == key) {
        return false;
    }
    let entry = db.keys.get(key);
    let marker = entry.is_some_and(|e| {
        matches!(&e.value,Value::Text(v) if v=="sent") && e.until == Some(db.now + 60000)
    });
    let ranking = |bo| matches!(entry.map(|e|&e.value),Some(Value::ZSet(m)) if m.len()==3 && m.get("Lin")==Some(&92.)&&m.get("Tao")==Some(&98.)&&m.get("Bo")==Some(&bo));
    match (lab, step, name, reply) {
        (0, 0, "SET", Simple("OK")) => {
            marker && args[2..].iter().any(|a| a.eq_ignore_ascii_case("nx"))
        }
        (0, 1, "SET", Nil) => {
            marker && args[1] == "retry" && args[2..].iter().any(|a| a.eq_ignore_ascii_case("nx"))
        }
        (0, 2, "TTL", Integer(60)) => marker,
        (0, 3, "TTL", Integer(-2)) => entry.is_none(),
        (1, 0, "INCR", Integer(1)) | (1, 1, "INCR", Integer(2)) => true,
        (1, 2, "GET", Bulk(v)) => v == "2",
        (2, 0, "ZADD", Integer(3)) => ranking(85.),
        (2, 1, "ZADD", Integer(0)) => ranking(99.),
        (2, 2, "ZRANGE", Array(items)) => ranking(99.) && items == &["Bo", "99", "Tao", "98"],
        _ => false,
    }
}
