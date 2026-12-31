//! Small, deterministic Redis subset. No sockets, scripts or disk-backed data.
//! Expiry times are absolute on the clock supplied by the current practice room.
use desk_core::i18n::tr;
use desk_core::tf;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

#[derive(Clone, Default, Debug, PartialEq)]
pub(crate) struct Database {
    pub now: i64,
    pub keys: BTreeMap<String, Entry>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub value: Value,
    pub until: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Text(String),
    Hash(BTreeMap<String, String>),
    List(Vec<String>),
    Set(BTreeSet<String>),
    ZSet(BTreeMap<String, f64>),
}
impl Value {
    fn kind(&self) -> &'static str {
        match self {
            Self::Text(_) => "string",
            Self::Hash(_) => "hash",
            Self::List(_) => "list",
            Self::Set(_) => "set",
            Self::ZSet(_) => "zset",
        }
    }
    fn len(&self) -> usize {
        match self {
            Self::Text(_) => 1,
            Self::Hash(m) => m.len(),
            Self::List(m) => m.len(),
            Self::Set(m) => m.len(),
            Self::ZSet(m) => m.len(),
        }
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Reply {
    Simple(&'static str),
    Integer(i64),
    Bulk(String),
    Nil,
    Array(Vec<String>),
}
use Reply::*;

impl Reply {
    pub fn render(&self) -> String {
        match self {
            Simple(t) => t.to_string(),
            Integer(n) => format!("(integer) {n}"),
            Nil => "(nil)".into(),
            Bulk(t) => format!("{t:?}"),
            Array(items) if items.is_empty() => "(empty array)".into(),
            Array(items) => {
                let width = items.len().to_string().len();
                items
                    .iter()
                    .enumerate()
                    .map(|(i, x)| format!("{:>width$}) {x:?}", i + 1))
                    .collect::<Vec<_>>()
                    .join("\n")
            }
        }
    }
}
#[derive(Debug)]
pub(crate) struct Failure(pub String, pub &'static str);
type Result<T> = std::result::Result<T, Failure>;
fn error(text: &str, why: &'static str) -> Failure {
    Failure(format!("(error) ERR {text}"), why)
}
fn syntax() -> Failure {
    error(
        "syntax error",
        tr("检查参数顺序和选项，输入 help 加命令名查看本地支持的语法。"),
    )
}
fn wrong_type() -> Failure {
    Failure(
        "(error) WRONGTYPE Operation against a key holding the wrong kind of value".into(),
        tr("键里存放的数据类型不匹配。先用 TYPE 查看类型。"),
    )
}
fn integer_error() -> Failure {
    error(
        "value is not an integer or out of range",
        tr("请输入范围内的十进制整数，不能有多余的前导零。"),
    )
}
fn int(s: &str) -> Result<i64> {
    let n = s.parse::<i64>().map_err(|_| integer_error())?;
    if s != n.to_string() {
        return Err(integer_error());
    }
    Ok(n)
}
fn range(len: usize, start: &str, stop: &str) -> Result<Range<usize>> {
    let len = len as i64;
    let offset = |i: i64| if i < 0 { len + i } else { i };
    let lo = offset(int(start)?).clamp(0, len);
    let end = offset(int(stop)?).saturating_add(1).clamp(lo, len);
    Ok(lo as usize..end as usize)
}
// Redis glob wildcards operate on bytes. The lessons use only * and ?.
fn glob(pattern: &str, key: &str) -> bool {
    let (pat, key) = (pattern.as_bytes(), key.as_bytes());
    let (mut i, mut j, mut star, mut retry) = (0, 0, None, 0);
    while j < key.len() {
        match pat.get(i) {
            Some(b'*') => {
                i += 1;
                star = Some(i);
                retry = j;
            }
            Some(p) if *p == b'?' || *p == key[j] => {
                i += 1;
                j += 1;
            }
            _ => {
                if let Some(pos) = star {
                    retry += 1;
                    j = retry;
                    i = pos;
                } else {
                    return false;
                }
            }
        }
    }
    pat[i..].iter().all(|b| *b == b'*')
}

fn score(text: &str) -> Result<f64> {
    let bad = || {
        error(
            "value is not a valid float",
            tr("分数要写在成员之前。本地练习支持有限的浮点数。"),
        )
    };
    let value = text.parse::<f64>().map_err(|_| bad())?;
    if !value.is_finite()
        || (value == 0.
            && text
                .split(['e', 'E'])
                .next()
                .unwrap_or("")
                .contains(|c: char| matches!(c, '1'..='9')))
    {
        return Err(bad());
    }
    Ok(if value == 0. { 0. } else { value })
}
fn get(value: Option<&String>) -> (Reply, String) {
    match value {
        Some(v) => (
            Bulk(v.clone()),
            tr("返回的是字符串，外层引号不属于值。").into(),
        ),
        None => (Nil, tr("键或字段不存在，也可能已经过期。").into()),
    }
}

impl Database {
    pub fn advance(&mut self, ms: i64) -> usize {
        self.now = self.now.saturating_add(ms);
        let n = self.keys.len();
        self.keys
            .retain(|_, v| v.until.is_none_or(|t| t > self.now));
        n - self.keys.len()
    }
    // Stage mutations on a single key. Invalid later pairs cannot partially
    // update a hash or ranking, or accidentally clear an existing TTL.
    fn put(&mut self, key: &str, value: Value, until: Option<i64>) -> Result<()> {
        if (!self.keys.contains_key(key) && self.keys.len() >= 64) || value.len() > 128 {
            return Err(Failure(
                tr("# 练习容量已满，每个环境最多 64 个键，每个集合最多 128 项。").into(),
                tr("用 DEL 移除不需要的键，或用 :reset 重新开始。"),
            ));
        }
        self.keys.insert(key.into(), Entry { value, until });
        Ok(())
    }
    fn set(&mut self, key: &str, value: &str, options: &[String]) -> Result<(Reply, String)> {
        let old = self.keys.get(key);
        let prev = old.and_then(|e| e.until);
        let (mut condition, mut expiry, mut until) = (None, false, None);
        let mut args = options.iter();
        while let Some(arg) = args.next() {
            match arg.to_ascii_uppercase().as_str() {
                op @ ("NX" | "XX") if condition.is_none() => condition = Some(op == "NX"),
                op @ ("EX" | "PX" | "KEEPTTL") if !expiry => {
                    expiry = true;
                    until = if op == "KEEPTTL" {
                        prev
                    } else {
                        let n = int(args.next().ok_or_else(syntax)?)?;
                        let at = n
                            .checked_mul(if op == "EX" { 1000 } else { 1 })
                            .and_then(|n| self.now.checked_add(n));
                        Some(at.filter(|&at| at > self.now).ok_or_else(|| {
                            error(
                                "invalid expire time in 'set' command",
                                tr("过期时间必须为正整数，EX 使用秒，PX 使用毫秒。"),
                            )
                        })?)
                    }
                }
                _ => return Err(syntax()),
            }
        }
        if condition == Some(old.is_some()) {
            return Ok((
                Nil,
                if old.is_some() {
                    tr("键已存在，NX 条件不成立。原值和过期时间均未改变。")
                } else {
                    tr("键不存在，XX 要求键已经存在。")
                }
                .into(),
            ));
        }
        let why = if old.is_none() {
            tr("已创建新键。")
        } else if prev.is_some() && until.is_none() {
            tr("写入成功，普通 SET 清除了原有效期。")
        } else {
            tr("原值已被覆盖。")
        };
        self.put(key, Value::Text(value.into()), until)?;
        Ok((
            Simple("OK"),
            format!(
                "{why}{}",
                if let Some(t) = until {
                    tf!(" 剩余有效期 {} 毫秒。", " {} ms remaining.", t - self.now)
                } else {
                    String::new()
                }
            ),
        ))
    }
    fn expire(&mut self, key: &str, seconds: &str, options: &[String]) -> Result<(Reply, String)> {
        let delay = int(seconds)?.checked_mul(1000).ok_or_else(integer_error)?;
        let when = self.now.checked_add(delay).ok_or_else(integer_error)?;
        let mut nx = false;
        let mut xx = false;
        let mut gt = false;
        let mut lt = false;
        for opt in options {
            match opt.to_ascii_uppercase().as_str() {
                "NX" => nx = true,
                "XX" => xx = true,
                "GT" => gt = true,
                "LT" => lt = true,
                _ => return Err(syntax()),
            }
        }
        if (nx && (xx || gt || lt)) || (gt && lt) {
            return Err(syntax());
        }
        let Some(entry) = self.keys.get_mut(key) else {
            return Ok((Integer(0), tr("目标键不存在。").into()));
        };
        let prev = entry.until;
        if (nx && prev.is_some())
            || (xx && prev.is_none())
            || (gt && prev.is_none_or(|t| when <= t))
            || (lt && prev.is_some_and(|t| when >= t))
        {
            return Ok((Integer(0), tr("条件不满足，原有效期不变。").into()));
        }
        if delay <= 0 {
            self.keys.remove(key);
            return Ok((Integer(1), tr("非正秒数会立即删除键。").into()));
        }
        entry.until = Some(when);
        Ok((
            Integer(1),
            tf!(
                "已将有效期更新为 {seconds} 秒。",
                "Expiry set to {seconds} s."
            ),
        ))
    }
    pub fn run(&mut self, cmd: &str, args: &[String]) -> Result<(Reply, String)> {
        let arity = || {
            error(
                &format!(
                    "wrong number of arguments for '{}' command",
                    cmd.to_ascii_lowercase()
                ),
                tr("参数数量不对。输入 help 加命令名查看用法。"),
            )
        };
        match (cmd, args) {
            ("PING", []) => {
                return Ok((
                    Simple("PONG"),
                    tr("这是本地模拟响应，不会探测真实服务器。").into(),
                ));
            }
            ("PING", [v]) => return Ok((Bulk(v.clone()), tr("PING 带参数时回显字符串。").into())),
            (_, []) => return Err(arity()),
            ("DEL", _) => {
                let n = args
                    .iter()
                    .filter(|k| self.keys.remove(*k).is_some())
                    .count();
                return Ok((Integer(n as i64), tr("只有实际删除的键才会被计数。").into()));
            }
            ("EXISTS", _) => {
                let n = args.iter().filter(|k| self.keys.contains_key(*k)).count();
                return Ok((
                    Integer(n as i64),
                    tr("每个参数单独计数，重复键可能多次计入。").into(),
                ));
            }
            _ => {}
        }
        let key = &args[0];
        let old = self.keys.get(key);
        let value = old.map(|e| &e.value);
        let until = old.and_then(|e| e.until);
        use Value::*;
        Ok(match (cmd, &args[1..]) {
            ("TYPE", []) => (
                Simple(value.map_or("none", Value::kind)),
                tr("返回当前数据类型，none 表示键不存在。").into(),
            ),
            ("KEYS", []) => {
                if key.contains(['[', ']', '\\']) {
                    return Err(Failure(
                        tr("# 本地模拟仅支持 * 和 ? 通配符。").into(),
                        tr("使用 * 匹配任意长度，? 匹配单个字节。"),
                    ));
                }
                (
                    Array(self.keys.keys().filter(|k| glob(key, k)).cloned().collect()),
                    tr("仅列出当前练习中匹配的键。").into(),
                )
            }
            ("SET", [v, opts @ ..]) => return self.set(key, v, opts),
            ("EXPIRE", [seconds, opts @ ..]) => return self.expire(key, seconds, opts),
            ("TTL", []) => match (old, until) {
                (None, _) => (Integer(-2), tr("键不存在或已过期。").into()),
                (_, None) => (Integer(-1), tr("键存在，没有设置过期时间。").into()),
                (_, Some(t)) => (
                    Integer((t - self.now).saturating_add(500) / 1000),
                    tr("剩余时间按秒显示。用 :time 60 快进 60 秒。").into(),
                ),
            },
            ("GET", []) => match value {
                Some(Text(s)) => get(Some(s)),
                None => get(None),
                _ => return Err(wrong_type()),
            },
            ("INCR", []) => {
                let n = match value {
                    Some(Text(s)) => int(s)?,
                    None => 0,
                    _ => return Err(wrong_type()),
                };
                let next = n.checked_add(1).ok_or_else(|| {
                    error(
                        "increment or decrement would overflow",
                        tr("加一后的数值超出 64 位有符号整数范围。原值不变。"),
                    )
                })?;
                self.put(key, Text(next.to_string()), until)?;
                (
                    Integer(next),
                    tf!(
                        "计数从 {n} 变为 {next}，返回整数。",
                        "Counter changed from {n} to {next}. Integer reply."
                    ),
                )
            }
            ("HSET", pairs) if !pairs.is_empty() && pairs.len().is_multiple_of(2) => {
                let mut m = match value {
                    Some(Hash(m)) => m.clone(),
                    None => BTreeMap::new(),
                    _ => return Err(wrong_type()),
                };
                let size = m.len();
                for pair in pairs.as_chunks::<2>().0 {
                    m.insert(pair[0].clone(), pair[1].clone());
                }
                let added = m.len() - size;
                self.put(key, Hash(m), until)?;
                (
                    Integer(added as i64),
                    tr("只计算新增的字段。已有字段即使更新也不会计入。").into(),
                )
            }
            ("HGET", [field]) => match value {
                Some(Hash(m)) => get(m.get(field)),
                None => get(None),
                _ => return Err(wrong_type()),
            },
            ("HGETALL", []) => {
                let items = match value {
                    Some(Hash(m)) => m.iter().flat_map(|(k, v)| [k.clone(), v.clone()]).collect(),
                    None => vec![],
                    _ => return Err(wrong_type()),
                };
                (Array(items), tr("奇数项为字段名，偶数项为字段值。").into())
            }
            ("LPUSH", items) if !items.is_empty() => {
                let mut list: Vec<_> = items.iter().rev().cloned().collect();
                match value {
                    Some(List(v)) => list.extend_from_slice(v),
                    None => {}
                    _ => return Err(wrong_type()),
                }
                let len = list.len();
                self.put(key, List(list), until)?;
                (
                    Integer(len as i64),
                    tr("返回列表总长度，最后传入的元素在最左侧。").into(),
                )
            }
            ("LRANGE", [start, stop]) => {
                let list: &[String] = match value {
                    Some(List(v)) => v,
                    None => &[],
                    _ => return Err(wrong_type()),
                };
                (
                    Array(list[range(list.len(), start, stop)?].to_vec()),
                    tr("下标从 0 开始，包含两端，负数从尾部计算。").into(),
                )
            }
            ("SADD", items) if !items.is_empty() => {
                let mut set = match value {
                    Some(Set(v)) => v.clone(),
                    None => BTreeSet::new(),
                    _ => return Err(wrong_type()),
                };
                let size = set.len();
                set.extend(items.iter().cloned());
                let added = set.len() - size;
                self.put(key, Set(set), until)?;
                (
                    Integer(added as i64),
                    tf!(
                        "新增 {added} 个成员，忽略了 {} 个重复项。",
                        "Added {added} members. Ignored {} duplicates.",
                        items.len() - added
                    ),
                )
            }
            ("SMEMBERS", []) => {
                let items = match value {
                    Some(Set(v)) => v.iter().cloned().collect(),
                    None => vec![],
                    _ => return Err(wrong_type()),
                };
                (Array(items), tr("集合只保证成员唯一，不保证顺序。").into())
            }
            ("ZADD", pairs) if !pairs.is_empty() && pairs.len().is_multiple_of(2) => {
                let mut m = match value {
                    Some(ZSet(v)) => v.clone(),
                    None => BTreeMap::new(),
                    _ => return Err(wrong_type()),
                };
                let size = m.len();
                let mut why = tr("默认只计算新增成员，更新已有成员的分数不计入。").to_string();
                for pair in pairs.as_chunks::<2>().0 {
                    let n = score(&pair[0])?;
                    if let Some(old) = m.insert(pair[1].clone(), n)
                        && pairs.len() == 2
                    {
                        why = tf!(
                            "{} 已经在榜上。分数从 {old} 改为 {n}，新增成员数为 0。",
                            "{} already ranked. Score changed from {old} to {n}. No new member.",
                            pair[1]
                        );
                    }
                }
                let added = m.len() - size;
                self.put(key, ZSet(m), until)?;
                (Integer(added as i64), why)
            }
            ("ZCARD", []) => {
                let size = match value {
                    Some(ZSet(v)) => v.len(),
                    None => 0,
                    _ => return Err(wrong_type()),
                };
                (Integer(size as i64), tr("只统计不同的成员。").into())
            }
            ("ZSCORE", [member]) => match value {
                Some(ZSet(v)) => get(v.get(member).map(f64::to_string).as_ref()),
                None => get(None),
                _ => return Err(wrong_type()),
            },
            ("ZRANGE", [start, stop, opts @ ..]) => {
                let (mut rev, mut scores) = (false, false);
                for opt in opts {
                    match opt.to_ascii_uppercase().as_str() {
                        "REV" => rev = true,
                        "WITHSCORES" => scores = true,
                        _ => return Err(syntax()),
                    }
                }
                let mut rows: Vec<_> = match value {
                    Some(ZSet(v)) => v.iter().collect(),
                    None => vec![],
                    _ => return Err(wrong_type()),
                };
                rows.sort_by(|(ka, a), (kb, b)| a.total_cmp(b).then_with(|| ka.cmp(kb)));
                if rev {
                    rows.reverse()
                }
                let mut result = vec![];
                for &(member, score) in &rows[range(rows.len(), start, stop)?] {
                    result.push(member.clone());
                    if scores {
                        result.push(score.to_string())
                    }
                }
                let order = if rev {
                    tr("REV 让高分排在前面。")
                } else {
                    tr("默认从低分排到高分。")
                };
                let extra = if scores {
                    tr("WITHSCORES 让每个成员后面跟着分数。")
                } else {
                    ""
                };
                (
                    Array(result),
                    tf!(
                        "{order}下标 {start} 到 {stop} 包含两端。{extra}",
                        "{order} Inclusive range {start} to {stop}. {extra}"
                    ),
                )
            }
            _ => return Err(arity()),
        })
    }
}
