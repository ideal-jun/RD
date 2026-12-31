//! Offline Chinese command reference. Examples and exercises run against the
//! same command implementation as the interactive prompt.
pub struct Group {
    pub title: &'static str,
    pub kind: &'static str,
    pub tag: &'static str,
    pub icon: &'static str,
}

pub struct Command {
    pub name: &'static str,
    pub group: usize,
    pub title: &'static str,
    pub write: bool,
    pub since: &'static str,
    pub cost: &'static str,
    pub description: &'static str,
    pub syntax: &'static str,
    pub details: [&'static [(&'static str, &'static str)]; 3],
    pub examples: &'static [Example],
}

pub struct Example {
    pub title: &'static str,
    pub line: &'static str,
    pub setup: Option<&'static str>,
    pub note: &'static str,
}

pub const HEADINGS: [&str; 3] = ["参数说明", "返回值", "易错点"];
pub const GROUPS: &[Group] = &[
    Group {
        title: "字符串",
        kind: "String",
        tag: "@string",
        icon: "text-cursor-input",
    },
    Group {
        title: "键与过期",
        kind: "Key",
        tag: "@generic",
        icon: "key-round",
    },
    Group {
        title: "哈希",
        kind: "Hash",
        tag: "@hash",
        icon: "hash",
    },
    Group {
        title: "列表",
        kind: "List",
        tag: "@list",
        icon: "list-ordered",
    },
    Group {
        title: "集合",
        kind: "Set",
        tag: "@set",
        icon: "shapes",
    },
    Group {
        title: "有序集合",
        kind: "ZSet",
        tag: "@sorted_set",
        icon: "chart-no-axes-column-increasing",
    },
    Group {
        title: "连接",
        kind: "Connection",
        tag: "@connection",
        icon: "hard-drive",
    },
];
pub static COMMANDS: &[Command] = &[
    Command {
        name: "SET",
        group: 0,
        title: "写入字符串",
        write: true,
        since: "1.0.0",
        cost: "O(1)",
        description: "写入指定的 Key，默认覆盖旧值。可设置写入条件和过期时间。",
        syntax: "key value [NX | XX] [EX sec | PX ms | KEEPTTL]",
        details: [
            &[
                (
                    "key · value",
                    "要写入的键名和字符串。含空格的值用引号包起来。",
                ),
                ("NX · XX", "NX 仅在键不存在时写入，XX 仅在键已存在时写入。"),
                ("EX · PX", "EX 用秒，PX 用毫秒。用 KEEPTTL 保留原过期时间。"),
            ],
            &[
                ("OK", "写入成功。此处以未指定 GET 的常用语法为例。"),
                ("(nil)", "条件没有满足，原值与过期时间不变。"),
                ("ERR", "检查过期时间是否为正整数，选项是否互斥。"),
            ],
            &[
                (
                    "覆盖",
                    "普通 SET 会覆盖原类型并清除旧 TTL。想保留有效期就加 KEEPTTL。",
                ),
                (
                    "版本",
                    "NX、XX、EX、PX 从 2.6.12 起可用，KEEPTTL 从 6.0 起可用。",
                ),
                (
                    "原子操作",
                    "把 NX 和 EX 放进同一条 SET，避免两次请求之间出现无有效期的标记。",
                ),
            ],
        ],
        examples: &[
            Example {
                title: "验证码限发",
                line: "SET sms:42 sent NX EX 60",
                note: "60 秒内只允许写入一次。连续运行两次，观察第二次的返回值。",
                setup: None,
            },
            Example {
                title: "覆盖缓存",
                line: "SET city Hangzhou",
                note: "原值还有 90 秒过期。覆盖它之后，TTL 会怎样变化？",
                setup: Some("SET city Shenzhen EX 90"),
            },
            Example {
                title: "保留过期时间",
                line: "SET city Hangzhou KEEPTTL",
                note: "修改城市，同时保留原来的过期时间。",
                setup: Some("SET city Shenzhen EX 90"),
            },
        ],
    },
    Command {
        name: "GET",
        group: 0,
        title: "读取字符串",
        write: false,
        since: "1.0.0",
        cost: "O(1)",
        description: "读取一个字符串的值。适合检查刚写入的缓存内容。",
        syntax: "key",
        details: [
            &[
                ("key", "要读取的键名，大小写敏感。"),
                ("类型", "只接受字符串，包含以字符串保存的数字。"),
            ],
            &[
                ("字符串", "返回带引号的内容，空字符串显示为 \"\"。"),
                ("(nil)", "键不存在或已经过期。"),
                ("WRONGTYPE", "键存在，但存放的内容不是字符串。"),
            ],
            &[
                ("空字符串", "空字符串和空回复含义不同。"),
                ("字段", "读取 Hash 的单个字段要用 HGET。"),
            ],
        ],
        examples: &[
            Example {
                title: "缓存命中",
                line: "GET city",
                note: "读取已有的城市缓存，再试试换成一个不存在的键。",
                setup: Some("SET city Shenzhen EX 60"),
            },
            Example {
                title: "缓存未命中",
                line: "GET missing",
                note: "键不存在时会拿到什么？",
                setup: None,
            },
            Example {
                title: "类型不匹配",
                line: "GET user:7",
                note: "这是一个 Hash。运行后试试 HGET user:7 name。",
                setup: Some("HSET user:7 name Lin"),
            },
        ],
    },
    Command {
        name: "INCR",
        group: 0,
        title: "整数加一",
        write: true,
        since: "1.0.0",
        cost: "O(1)",
        description: "把键中的整数原子地加一。键不存在时会从 0 开始计数。",
        syntax: "key",
        details: [
            &[
                ("key", "计数器的键名。"),
                ("数值范围", "值要能表示为有符号 64 位十进制整数。"),
            ],
            &[
                ("整数", "直接返回加一后的数字。"),
                ("ERR", "原值不是合法整数，或者加一会溢出。"),
            ],
            &[
                (
                    "并发",
                    "用一条 INCR 可以避免读出旧值、相加、写回时丢失更新。",
                ),
                ("有效期", "给已有计数器加一不会清除过期时间。"),
            ],
        ],
        examples: &[
            Example {
                title: "文章阅读量",
                line: "INCR views:7",
                note: "连续运行几次，确认第一次的结果和后续增量。",
                setup: None,
            },
            Example {
                title: "无效计数器",
                line: "INCR views:7",
                note: "已有值是小数，观察失败后原值有没有改变。",
                setup: Some("SET views:7 1.5"),
            },
        ],
    },
    Command {
        name: "EXPIRE",
        group: 1,
        title: "设置过期时间",
        write: true,
        since: "1.0.0",
        cost: "O(1)",
        description: "为已有 Key 设置剩余有效秒数，到期后再读取会得到空值。",
        syntax: "key seconds [NX | XX | GT | LT]",
        details: [
            &[
                ("seconds", "相对秒数。0 或负数会立即删除目标键。"),
                ("NX · XX", "NX 只设置永久键，XX 只修改已有过期时间的键。"),
                (
                    "GT · LT",
                    "只在新有效期更长或更短时修改，条件选项从 Redis 7.0 起提供。",
                ),
            ],
            &[
                ("1", "已设置过期时间，或按非正秒数删除。"),
                ("0", "键不存在或条件不满足。"),
            ],
            &[
                ("永久键", "GT、LT 把没有过期时间的键当成无限期。"),
                ("单位", "需要毫秒精度时可查阅 PEXPIRE。"),
            ],
        ],
        examples: &[
            Example {
                title: "限时缓存",
                line: "EXPIRE city 60",
                note: "给永久缓存加上有效期，然后用 TTL 查看。",
                setup: Some("SET city Shenzhen"),
            },
            Example {
                title: "仅延长",
                line: "EXPIRE city 30 GT",
                note: "当前还剩 60 秒，换成 90 再运行。",
                setup: Some("SET city Shenzhen EX 60"),
            },
        ],
    },
    Command {
        name: "TTL",
        group: 1,
        title: "查看剩余时间",
        write: false,
        since: "1.0.0",
        cost: "O(1)",
        description: "查看一个 Key 还有多少秒过期，适合排查缓存是否设置了有效期。",
        syntax: "key",
        details: [
            &[
                ("key", "要检查的键名，可用于任意数据类型。"),
                ("精度", "TTL 按秒返回。需要毫秒时可查阅 PTTL。"),
            ],
            &[
                ("≥ 0", "剩余秒数。返回 0 时键可能仍然存在。"),
                ("-1", "键存在，没有过期时间。"),
                ("-2", "键不存在或已经过期。"),
            ],
            &[
                (
                    "版本",
                    "从 Redis 2.8 开始，返回值才区分不存在和永久两种状态。",
                ),
                ("覆盖", "普通 SET 会清除旧的过期时间。"),
            ],
        ],
        examples: &[
            Example {
                title: "倒计时",
                line: "TTL sms:42",
                note: "先看剩余时间，再快进 60 秒并重新运行。",
                setup: Some("SET sms:42 sent EX 60"),
            },
            Example {
                title: "永久键",
                line: "TTL city",
                note: "比较永久键与不存在的键。",
                setup: Some("SET city Shenzhen"),
            },
            Example {
                title: "不存在的键",
                line: "TTL missing",
                note: "把返回值和永久键的结果做对比。",
                setup: None,
            },
        ],
    },
    Command {
        name: "DEL",
        group: 1,
        title: "删除键",
        write: true,
        since: "1.0.0",
        cost: "O(N) + 元素开销",
        description: "删除指定键，跳过不存在的键。",
        syntax: "key [key …]",
        details: [
            &[("key", "可以指定多个键名。")],
            &[("整数", "实际被删除的键数。")],
            &[("复杂度", "删除集合等复合类型还需要释放其中的元素。")],
        ],
        examples: &[Example {
            title: "清除缓存",
            line: "DEL city",
            note: "",
            setup: None,
        }],
    },
    Command {
        name: "EXISTS",
        group: 1,
        title: "判断键是否存在",
        write: false,
        since: "1.0.0",
        cost: "O(N)",
        description: "统计给出的键名中有多少存在。",
        syntax: "key [key …]",
        details: [
            &[("key", "一个或多个键名。")],
            &[("整数", "存在的键名出现次数。")],
            &[("重复", "输入同一个已有键两次会返回 2。")],
        ],
        examples: &[Example {
            title: "检查榜单",
            line: "EXISTS weekly",
            note: "",
            setup: None,
        }],
    },
    Command {
        name: "TYPE",
        group: 1,
        title: "查看类型",
        write: false,
        since: "1.0.0",
        cost: "O(1)",
        description: "检查目标键存储的数据类型。",
        syntax: "key",
        details: [
            &[("key", "要检查的键名。")],
            &[
                ("类型名", "例如 string、hash、zset。"),
                ("none", "键不存在。"),
            ],
            &[("排错", "出现 WRONGTYPE 时先检查类型。")],
        ],
        examples: &[Example {
            title: "检查榜单",
            line: "TYPE weekly",
            note: "",
            setup: None,
        }],
    },
    Command {
        name: "KEYS",
        group: 1,
        title: "匹配键名",
        write: false,
        since: "1.0.0",
        cost: "O(N)",
        description: "列出符合模式的所有键。",
        syntax: "pattern",
        details: [
            &[("pattern", "本地模拟支持 * 和 ?。")],
            &[("数组", "匹配的键名。")],
            &[(
                "注意",
                "真实大库上 KEYS 可能阻塞其他请求，通常用 SCAN 分批遍历。",
            )],
        ],
        examples: &[Example {
            title: "本地键名",
            line: "KEYS *",
            note: "",
            setup: None,
        }],
    },
    Command {
        name: "HSET",
        group: 2,
        title: "写入字段",
        write: true,
        since: "2.0.0",
        cost: "O(N)",
        description: "一次新增或修改一个或多个字段，保留哈希中没有提到的字段。",
        syntax: "key field value [field value …]",
        details: [
            &[
                ("key", "一个 Hash 的键名。键不存在时会自动创建。"),
                ("field · value", "字段和值必须成对出现。"),
                ("N", "本次写入的字段值对数量。"),
            ],
            &[
                ("整数", "只统计新增加的字段数量。"),
                ("0", "所有字段都已存在，值仍可能更新。"),
            ],
            &[
                ("部分更新", "修改一项资料只需提交对应字段。"),
                ("版本", "从 4.0 开始可以一次传入多组字段和值。"),
            ],
        ],
        examples: &[
            Example {
                title: "用户资料",
                line: "HSET user:7 name Lin city Suzhou",
                note: "运行一次，再修改 city 的值，看看第二次为什么返回 0。",
                setup: None,
            },
            Example {
                title: "更新字段",
                line: "HSET user:7 city Suzhou",
                note: "只改城市，检查名字有没有变化。",
                setup: Some("HSET user:7 name Lin city Beijing"),
            },
        ],
    },
    Command {
        name: "HGET",
        group: 2,
        title: "读取字段",
        write: false,
        since: "2.0.0",
        cost: "O(1)",
        description: "只取哈希里的一个字段，适合从整份资料中查询某一项。",
        syntax: "key field",
        details: [
            &[("key", "保存哈希的键。"), ("field", "要读取的字段名。")],
            &[
                ("字符串", "该字段对应的值。"),
                ("(nil)", "整个键或指定字段不存在。"),
            ],
            &[
                ("类型", "GET 无法直接读取哈希。"),
                ("缺失", "单看空回复不能分辨是键缺失还是字段缺失。"),
            ],
        ],
        examples: &[
            Example {
                title: "查城市",
                line: "HGET user:7 city",
                note: "将 city 换成 name，比较两个字段的值。",
                setup: Some("HSET user:7 name Lin city Suzhou"),
            },
            Example {
                title: "字段缺失",
                line: "HGET user:7 age",
                note: "这个用户只有 name 字段。",
                setup: Some("HSET user:7 name Lin"),
            },
        ],
    },
    Command {
        name: "HGETALL",
        group: 2,
        title: "读取所有字段",
        write: false,
        since: "2.0.0",
        cost: "O(N)",
        description: "读取哈希中的所有字段和值。",
        syntax: "key",
        details: [
            &[("key", "哈希键名。")],
            &[("数组", "依次返回字段和值。")],
            &[("大哈希", "大哈希可用 HSCAN 分批查看。")],
        ],
        examples: &[Example {
            title: "查资料",
            line: "HGETALL user:7",
            note: "",
            setup: None,
        }],
    },
    Command {
        name: "LPUSH",
        group: 3,
        title: "从左侧插入",
        write: true,
        since: "1.0.0",
        cost: "O(N)",
        description: "按输入顺序把每一项插入列表头部，最后传入的元素排在最前面。",
        syntax: "key element [element …]",
        details: [
            &[
                ("key", "列表的键名，不存在时创建。"),
                ("element", "一个或多个元素，允许重复。"),
                ("N", "本次插入的元素数量。"),
            ],
            &[
                ("整数", "插入完成后整个列表的长度。"),
                ("WRONGTYPE", "已有键的类型不匹配。"),
            ],
            &[
                ("顺序", "先推入 A，再推入 B，最终列表从左到右为 B、A。"),
                ("重复", "再次执行不会去重。"),
            ],
        ],
        examples: &[
            Example {
                title: "最近浏览",
                line: "LPUSH recent A B C",
                note: "观察三个页面在列表里的实际顺序。",
                setup: None,
            },
            Example {
                title: "已有列表",
                line: "LPUSH recent D",
                note: "添加一个新浏览的页面。",
                setup: Some("LPUSH recent A B C"),
            },
        ],
    },
    Command {
        name: "LRANGE",
        group: 3,
        title: "读取列表区间",
        write: false,
        since: "1.0.0",
        cost: "O(S+N)",
        description: "按下标读取列表的一段，起点和终点都包含在结果内。",
        syntax: "key start stop",
        details: [
            &[
                ("start", "首项下标为 0，负数从尾部计算。"),
                ("stop", "结束下标也会被读取，-1 表示最后一项。"),
                ("S · N", "S 为定位起点的距离，N 为返回的元素数。"),
            ],
            &[
                ("数组", "按列表顺序返回指定范围的元素。"),
                ("空数组", "键不存在、起点越界或区间为空。"),
            ],
            &[
                ("前两项", "使用 0 1，结束下标写 2 会多取一项。"),
                ("大列表", "限制读取范围，避免一次取回全部数据。"),
            ],
        ],
        examples: &[
            Example {
                title: "最近两页",
                line: "LRANGE recent 0 1",
                note: "查看最近访问的两个页面。",
                setup: Some("LPUSH recent A B C"),
            },
            Example {
                title: "从尾部读取",
                line: "LRANGE recent -2 -1",
                note: "读取列表尾部的两项。",
                setup: Some("LPUSH recent A B C"),
            },
        ],
    },
    Command {
        name: "SADD",
        group: 4,
        title: "添加成员",
        write: true,
        since: "1.0.0",
        cost: "O(N)",
        description: "向集合写入一个或多个成员，重复成员会被忽略，适合做签到去重。",
        syntax: "key member [member …]",
        details: [
            &[
                ("key", "集合的键名。"),
                ("member", "按内容区分的成员，允许一次提交多个。"),
                ("N", "本次提交的成员数量。"),
            ],
            &[
                ("整数", "真正新增的成员数。"),
                ("0", "所有成员都已经存在。"),
            ],
            &[
                ("去重", "同一批里出现两次也只新增一次。"),
                ("顺序", "集合不保证插入顺序。"),
            ],
        ],
        examples: &[
            Example {
                title: "活动签到",
                line: "SADD checkin Lin Tao Lin",
                note: "提交三次签到，预测新增了几位用户。",
                setup: None,
            },
            Example {
                title: "重复签到",
                line: "SADD checkin Lin",
                note: "Lin 已经签到，观察返回数字。",
                setup: Some("SADD checkin Lin"),
            },
        ],
    },
    Command {
        name: "SMEMBERS",
        group: 4,
        title: "读取全部成员",
        write: false,
        since: "1.0.0",
        cost: "O(N)",
        description: "返回集合的所有成员，适合检查小型集合的去重结果。",
        syntax: "key",
        details: [
            &[("key", "集合的键名。"), ("N", "集合里现有的成员总数。")],
            &[
                ("成员集合", "返回去重后的全部成员，顺序没有保证。"),
                ("空集合", "键不存在。"),
            ],
            &[
                ("顺序", "不可依赖展示顺序判断先后。"),
                ("大集合", "大集合优先考虑用 SSCAN 分批读取。"),
            ],
        ],
        examples: &[
            Example {
                title: "签到名单",
                line: "SMEMBERS checkin",
                note: "列表中 Lin 只应出现一次。",
                setup: Some("SADD checkin Lin Tao Lin"),
            },
            Example {
                title: "空名单",
                line: "SMEMBERS missing",
                note: "查看尚无人签到时的返回值。",
                setup: None,
            },
        ],
    },
    Command {
        name: "ZADD",
        group: 5,
        title: "写入分数",
        write: true,
        since: "1.2.0",
        cost: "O(log N) / 项",
        description: "给成员设置分数，成员唯一。再次写入同名成员会更新分数和排名。",
        syntax: "key score member [score member …]",
        details: [
            &[
                ("score", "分数写在成员名称前面。"),
                ("member", "成员名决定唯一性。"),
                ("N", "当前有序集合的成员数量。"),
            ],
            &[
                ("整数", "默认仅返回新增成员的数量。"),
                ("0", "已有成员可能已经更新分数。"),
            ],
            &[
                ("更新", "普通 ZADD 直接设置新分数。累加分数可用 ZINCRBY。"),
                ("同分", "分数相同时按成员字节序排列。"),
            ],
        ],
        examples: &[
            Example {
                title: "建立排行榜",
                line: "ZADD weekly 92 Lin 85 Bo 98 Tao",
                note: "写入三人的分数，再把 Bo 的分数改成 99。",
                setup: None,
            },
            Example {
                title: "更新排名",
                line: "ZADD weekly 99 Bo",
                note: "成员 Bo 已经存在，观察排名和返回值。",
                setup: Some("ZADD weekly 92 Lin 85 Bo 98 Tao"),
            },
        ],
    },
    Command {
        name: "ZRANGE",
        group: 5,
        title: "查看排名区间",
        write: false,
        since: "1.2.0",
        cost: "O(log N + M)",
        description: "按排名读取有序集合中的一段。默认从低分到高分，使用 REV 可倒序查看排行榜。",
        syntax: "key start stop [REV] [WITHSCORES]",
        details: [
            &[
                ("start · stop", "按排名取值，从 0 开始，两端都包含。"),
                ("REV", "从最高分开始排，Redis 6.2 起支持。"),
                ("WITHSCORES", "同时返回分数。N 为总人数，M 为返回人数。"),
            ],
            &[
                ("数组", "返回指定区间的成员，可附带分数。"),
                ("空数组", "键不存在或没有成员落入区间。"),
            ],
            &[
                ("前两名", "用 0 1 REV 取最高的两位。"),
                ("同分", "倒序读取时，同分成员的字节序也会反转。"),
            ],
        ],
        examples: &[
            Example {
                title: "榜单前两名",
                line: "ZRANGE weekly 0 1 REV WITHSCORES",
                note: "读取分数最高的两名，删掉 REV 后再对比。",
                setup: Some("ZADD weekly 92 Lin 85 Bo 98 Tao"),
            },
            Example {
                title: "从低到高",
                line: "ZRANGE weekly 0 -1",
                note: "读取所有成员，试着加上 WITHSCORES。",
                setup: Some("ZADD weekly 92 Lin 85 Bo 98 Tao"),
            },
        ],
    },
    Command {
        name: "ZSCORE",
        group: 5,
        title: "查看分数",
        write: false,
        since: "1.2.0",
        cost: "O(1)",
        description: "查询有序集合中一个成员的分数。",
        syntax: "key member",
        details: [
            &[("member", "大小写敏感的成员名。")],
            &[
                ("字符串", "分数的文本形式。"),
                ("(nil)", "键或成员不存在。"),
            ],
            &[("区别", "分数与排名是两个概念。")],
        ],
        examples: &[Example {
            title: "查分数",
            line: "ZSCORE weekly Bo",
            note: "",
            setup: None,
        }],
    },
    Command {
        name: "ZCARD",
        group: 5,
        title: "成员总数",
        write: false,
        since: "1.2.0",
        cost: "O(1)",
        description: "读取有序集合的成员数量。",
        syntax: "key",
        details: [
            &[("key", "有序集合键名。")],
            &[("整数", "成员总数。不存在时返回 0。")],
            &[("更新", "已有成员改分不会让总人数增加。")],
        ],
        examples: &[Example {
            title: "查人数",
            line: "ZCARD weekly",
            note: "",
            setup: None,
        }],
    },
    Command {
        name: "PING",
        group: 6,
        title: "测试响应",
        write: false,
        since: "1.0.0",
        cost: "O(1)",
        description: "检查服务能否响应，或回显给出的消息。",
        syntax: "[message]",
        details: [
            &[("message", "可选的字符串。")],
            &[
                ("PONG", "未传消息时的简单字符串。"),
                ("字符串", "传入消息时原样返回。"),
            ],
            &[("模拟", "这里的 PONG 来自本地练习环境。")],
        ],
        examples: &[Example {
            title: "测试",
            line: "PING",
            note: "",
            setup: None,
        }],
    },
];
