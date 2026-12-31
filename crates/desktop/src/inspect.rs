//! Local, read-only projections. Never feed a decoded representation back into an editor.
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::*};
use chrono::{Local, Utc};
use desk_core::i18n::tr;
use desk_core::tf;
use flate2::read::{MultiGzDecoder, ZlibDecoder};
use std::{
    collections::{BTreeMap, HashSet},
    io::Read,
    ops::Range,
    time::Duration,
};

const LIMIT: usize = 2 * 1024 * 1024;
const TREE_LIMIT: usize = 8192;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Auto,
    Raw,
    Json,
    Base64,
    Url,
    Compressed,
    Time,
    Hex,
}
impl Mode {
    pub const ALL: [(Self, &'static str); 8] = [
        (Self::Auto, "自动"),
        (Self::Raw, "原文"),
        (Self::Json, "JSON"),
        (Self::Base64, "Base64"),
        (Self::Url, "URL"),
        (Self::Compressed, "Gzip / Zlib"),
        (Self::Time, "时间戳"),
        (Self::Hex, "HEX"),
    ];
}

fn inflate(input: &[u8]) -> Result<Vec<u8>> {
    let decoder: Box<dyn Read + '_> = if input.starts_with(&[31, 139]) {
        Box::new(MultiGzDecoder::new(input))
    } else {
        Box::new(ZlibDecoder::new(input))
    };
    let mut out = Vec::new();
    decoder
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut out)
        .context(tr("压缩数据不完整或格式不正确"))?;
    ensure!(out.len() <= LIMIT, tr("解压后超过 2 MiB，已停止预览"));
    Ok(out)
}

fn unescape(input: &str) -> Result<Vec<u8>> {
    let mut ret = vec![];
    let mut bytes = input.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let mut digit = || {
                bytes
                    .next()
                    .and_then(|x| (x as char).to_digit(16))
                    .context(tr("无效的 URL 百分号编码"))
            };
            ret.push((digit()? * 16 + digit()?) as u8);
        } else {
            ret.push(b);
        }
    }
    Ok(ret)
}
fn decode64(s: &str) -> Result<Vec<u8>> {
    let clean: String = s.split_ascii_whitespace().collect();
    ensure!(!clean.is_empty(), tr("Base64 内容为空"));
    [STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD]
        .iter()
        .find_map(|e| e.decode(&clean).ok())
        .context(tr("无效的 Base64 编码"))
}
fn timestamp(s: &str) -> Result<String> {
    let s = s.trim();
    let n = s
        .parse::<i64>()
        .context(tr("请输入 Unix 秒、毫秒、微秒或纳秒整数"))?;
    let unit = match s.trim_start_matches(['+', '-']).len() {
        1..=10 => 1_000_000_000,
        11..=13 => 1_000_000,
        14..=16 => 1000,
        17..=19 => 1,
        _ => bail!(tr("无法识别时间戳精度")),
    };
    let per_second = 1_000_000_000 / unit;
    let t = chrono::DateTime::<Utc>::from_timestamp(
        n.div_euclid(per_second),
        (n.rem_euclid(per_second) * unit) as u32,
    )
    .context(tr("时间超出可显示范围"))?;
    Ok(tf!(
        "本地时间    {}\nUTC         {}\n\nUnix 秒     {}\nUnix 毫秒   {}",
        "Local       {}\nUTC         {}\n\nUnix s      {}\nUnix ms     {}",
        t.with_timezone(&Local).to_rfc3339(),
        t.to_rfc3339(),
        t.timestamp(),
        t.timestamp_millis()
    ))
}
fn compressed(b: &[u8]) -> bool {
    matches!(b, [31, 139, ..] | [120, 1 | 94 | 156 | 218, ..])
}
fn readable(b: &[u8]) -> Option<&str> {
    std::str::from_utf8(b).ok().filter(|s| {
        s.chars()
            .all(|v| !v.is_control() || matches!(v, '\t' | '\r' | '\n'))
    })
}
fn hexdump(b: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    for (idx, chunk) in b.chunks(16).enumerate() {
        let _ = write!(s, "{:08x}  ", idx * 16);
        for i in 0..16 {
            if i == 8 {
                s.push(' ')
            }
            if let Some(x) = chunk.get(i) {
                let _ = write!(s, "{x:02x} ");
            } else {
                s.push_str("   ");
            }
        }
        s.push(' ');
        for &x in chunk {
            s.push(if (32..127).contains(&x) {
                x as char
            } else {
                '.'
            });
        }
        s.push('\n');
    }
    s
}
#[derive(Default, Debug, PartialEq)]
pub enum Hint {
    #[default]
    Plain,
    Json,
    Invalid(String),
    Time(String),
    Decode(&'static str),
}
impl Hint {
    pub fn detect(bytes: &[u8], json_mode: bool) -> Self {
        if compressed(bytes) && !json_mode {
            return Self::Decode(tr("解压预览"));
        }
        let Some(text) = readable(bytes) else {
            return Self::Plain;
        };
        let s = text.trim();
        if json_mode || s.starts_with(['{', '[']) {
            return match super::json::validate(text) {
                Ok(()) => Self::Json,
                Err(e) => Self::Invalid(e),
            };
        }
        if bytes.len() > 512 * 1024 {
            return Self::Plain;
        }
        if matches!(s.trim_start_matches('-').len(), 10 | 13 | 16 | 19)
            && let Ok(v) = timestamp(s)
        {
            return Self::Time(v);
        }
        if s.contains('%') && unescape(text).is_ok_and(|d| readable(&d).is_some()) {
            return Self::Decode(tr("URL 解码"));
        }
        if s.len() >= 8
            && !s.chars().any(char::is_whitespace)
            && decode64(s).is_ok_and(|d| compressed(&d) || readable(&d).is_some())
        {
            return Self::Decode(tr("Base64 解码"));
        }
        Self::Plain
    }
}
pub struct Projection {
    pub format: String,
    pub text: String,
    pub tree: Result<Vec<Node>>,
}
impl Projection {
    pub fn build(b: &[u8], mode: Mode) -> Result<Self> {
        let raw = readable(b);
        let require = || raw.context(tr("内容含非文本字节，请使用 HEX 或解压预览"));
        let mut path = vec![];
        let mut data = None;
        let s = raw.unwrap_or_default().trim();
        let time =
            matches!(s.trim_start_matches('-').len(), 10 | 13 | 16 | 19) && timestamp(s).is_ok();
        match mode {
            Mode::Time => return Ok(Self::plain(tr("Unix 时间戳"), timestamp(require()?)?)),
            Mode::Hex => return Ok(Self::plain("HEX", hexdump(b))),
            Mode::Raw => return Ok(Self::plain("UTF-8", require()?.into())),
            Mode::Auto if time => return Ok(Self::plain(tr("Unix 时间戳"), timestamp(s)?)),
            Mode::Base64 => {
                data = Some(decode64(require()?)?);
                path.push("Base64");
            }
            Mode::Url => {
                data = Some(unescape(require()?)?);
                path.push("URL");
            }
            Mode::Auto if s.starts_with(['{', '[']) => {}
            Mode::Auto if s.contains('%') => {
                if let Ok(decoded) = unescape(require()?)
                    && readable(&decoded).is_some()
                {
                    data = Some(decoded);
                    path.push("URL");
                }
            }
            Mode::Auto if s.len() >= 8 && !s.chars().any(char::is_whitespace) => {
                if let Ok(decoded) = decode64(s)
                    && (compressed(&decoded) || readable(&decoded).is_some())
                {
                    data = Some(decoded);
                    path.push("Base64");
                }
            }
            _ => {}
        }
        let input = data.as_deref().unwrap_or(b);
        let unzipped;
        let bytes = if mode == Mode::Compressed || (mode == Mode::Auto && compressed(input)) {
            path.push(if input.starts_with(&[31, 139]) {
                "Gzip"
            } else {
                "Zlib"
            });
            unzipped = inflate(input)?;
            &unzipped
        } else {
            input
        };
        let Some(text) = readable(bytes) else {
            ensure!(mode != Mode::Json, tr("内容无法解析为 UTF-8 JSON"));
            path.push("HEX");
            return Ok(Self::plain(&path.join(" → "), hexdump(bytes)));
        };
        if mode == Mode::Json || text.trim_start().starts_with(['{', '[']) {
            match super::json::Presentation::new(text.to_owned()) {
                Ok(json) => {
                    path.push("JSON");
                    return Ok(Self {
                        format: path.join(" → "),
                        tree: index(&json.pretty),
                        text: json.pretty,
                    });
                }
                Err(e) if mode == Mode::Json => return Err(e.context(tr("JSON 解析失败"))),
                _ => {}
            }
        }
        path.push("UTF-8");
        Ok(Self::plain(&path.join(" → "), text.to_owned()))
    }
    fn plain(format: &str, text: String) -> Self {
        Self {
            format: format.to_owned(),
            text,
            tree: Err(anyhow::anyhow!(tr("文本视图"))),
        }
    }
}

pub struct Node {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub span: Range<usize>,
    pub value: String,
    pub branch: bool,
}

// Input has already been validated. Index the original tokens to preserve number
// precision, object order and escapes, including keys with JSONPath punctuation.
fn index(input: &str) -> Result<Vec<Node>> {
    struct Stack {
        path: String,
        id: usize,
        next: usize,
    }
    let mut stack = Vec::<Stack>::new();
    let mut nodes = Vec::<Node>::new();
    let mut seen = HashSet::new();
    let mut bytes = 0;
    let mut key = None;
    for (span, _) in super::json::tokens(input) {
        let word = &input[span.clone()];
        match word {
            "," | ":" => continue,
            "}" | "]" => {
                let parent = stack.pop().context(tr("无效的 JSON"))?;
                let node = &mut nodes[parent.id];
                node.span.end = span.end;
                node.value = format!(
                    "{} {} {}",
                    &input[node.span.start..node.span.start + 1],
                    parent.next,
                    word
                );
                node.branch = parent.next != 0;
                continue;
            }
            _ if word.starts_with('"') && input[span.end..].trim_start().starts_with(':') => {
                key = Some(serde_json::from_str::<String>(word)?);
                continue;
            }
            _ => {}
        }
        let (name, path) = if let Some(parent) = stack.last_mut() {
            let suffix = match key.take() {
                Some(k) => format!("[{}]", serde_json::to_string(&k)?),
                None => format!("[{}]", parent.next),
            };
            parent.next += 1;
            let path = format!("{}{suffix}", parent.path);
            (suffix, path)
        } else {
            ("$".into(), "$".into())
        };
        bytes += path.len();
        ensure!(
            bytes <= LIMIT && nodes.len() < TREE_LIMIT,
            tr("JSON 结构过大，已切换至文本")
        );
        ensure!(seen.insert(path.clone()), tr("存在重复字段，已切换至文本"));
        let depth = stack.len();
        if matches!(word, "{" | "[") {
            stack.push(Stack {
                path: path.clone(),
                id: nodes.len(),
                next: 0,
            });
        }
        nodes.push(Node {
            path,
            name,
            depth,
            span,
            branch: false,
            value: word.to_string(),
        });
    }
    Ok(nodes)
}

pub fn visible(tree: &[Node], closed: &HashSet<usize>, query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    let mut hide = usize::MAX;
    let mut found = vec![];
    for (id, n) in tree.iter().enumerate() {
        if q.is_empty() {
            if n.depth > hide {
                continue;
            }
            hide = if closed.contains(&id) {
                n.depth
            } else {
                usize::MAX
            };
        } else if !n.path.to_lowercase().contains(&q) && !n.value.to_lowercase().contains(&q) {
            continue;
        }
        found.push(id);
    }
    found
}

#[derive(Debug, PartialEq)]
pub struct Pair {
    pub left: Option<(String, String)>,
    pub right: Option<(String, String)>,
}
impl Pair {
    pub fn changed(&self) -> bool {
        self.left.as_ref().map(|(_, v)| v) != self.right.as_ref().map(|(_, v)| v)
    }
}
fn fields(input: &str) -> Result<BTreeMap<String, String>> {
    ensure!(input.trim_start().starts_with(['{', '[']), tr("文本"));
    serde_json::from_str::<serde_json::Value>(input)?;
    Ok(index(input)?
        .into_iter()
        .map(|n| {
            let v = if n.value.starts_with('{') {
                "{}".to_string()
            } else if n.value.starts_with('[') {
                "[]".to_string()
            } else {
                n.value
            };
            (n.path, v)
        })
        .collect())
}
fn by_path(a: &str, b: &str) -> Result<Vec<Pair>> {
    let a = fields(a)?;
    let mut b = fields(b)?;
    let mut rows = vec![];
    for (k, v) in a {
        rows.push(Pair {
            right: b.remove(&k).map(|v| (k.clone(), v)),
            left: Some((k, v)),
        });
    }
    rows.extend(b.into_iter().map(|kv| Pair {
        left: None,
        right: Some(kv),
    }));
    Ok(rows)
}
fn by_line(a: &str, b: &str) -> Result<Vec<Pair>> {
    let split = |s: &str| s.bytes().filter(|x| *x == b'\n').take(65537).count() <= 65536;
    ensure!(
        split(a) && split(b),
        tr("文本超过 65,536 个换行符，请缩小对比范围")
    );
    let diff = similar::TextDiff::configure()
        .timeout(Duration::from_millis(100))
        .diff_lines(a, b);
    let old = diff.old_slices();
    let new = diff.new_slices();
    let cell = |i: usize, text: &str| ((i + 1).to_string(), text.to_owned());
    let mut rows = vec![];
    for op in diff.ops() {
        let (x, y) = (op.old_range(), op.new_range());
        for i in 0..x.len().max(y.len()) {
            rows.push(Pair {
                left: (i < x.len()).then(|| cell(x.start + i, old[x.start + i])),
                right: (i < y.len()).then(|| cell(y.start + i, new[y.start + i])),
            });
        }
    }
    Ok(rows)
}

// Do not present a page or a filtered scan as a whole collection. Compare the
// read snapshot, with stable names for unordered members and indices for lists.
pub fn collection(doc: &desk_redis_client::Document) -> Option<Vec<u8>> {
    if doc.truncated
        || doc.cursor != 0
        || doc.next.is_some()
        || !doc.filter.is_empty()
        || doc.rows.iter().any(|r| r.binary)
        || doc.total != Some(doc.rows.len() as u64)
        || doc
            .rows
            .iter()
            .map(|r| r.field.len() + r.text.len())
            .sum::<usize>()
            > 512 * 1024
    {
        return None;
    }
    let output = match doc.kind.as_str() {
        "list" => {
            serde_json::to_vec_pretty(&doc.rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>())
        }
        "hash" | "set" | "zset" => {
            let fields = doc
                .rows
                .iter()
                .map(|r| {
                    (
                        r.field.as_str(),
                        if doc.kind == "set" {
                            ""
                        } else {
                            r.text.as_str()
                        },
                    )
                })
                .collect::<BTreeMap<_, _>>();
            if fields.len() != doc.rows.len() {
                return None;
            }
            serde_json::to_vec_pretty(&fields)
        }
        _ => return None,
    }
    .ok()?;
    (output.len() <= 512 * 1024).then_some(output)
}

#[derive(Clone)]
pub struct Source {
    pub title: String,
    pub bytes: std::sync::Arc<[u8]>,
}
#[derive(Default)]
pub struct Comparison {
    pub rows: Vec<Pair>,
    pub visible: Vec<usize>,
    pub kind: &'static str,
    pub summary: String,
    pub notice: String,
}
impl Comparison {
    pub fn build(a: &[u8], b: &[u8], structured: bool) -> Self {
        let mut result = Self::default();
        let lines = if let (Some(a), Some(b)) = (readable(a), readable(b)) {
            if structured
                && a.trim_start().starts_with(['{', '['])
                && b.trim_start().starts_with(['{', '['])
            {
                match by_path(a, b) {
                    Ok(rows) => {
                        result.kind = tr("JSON 路径");
                        return result.finish(rows);
                    }
                    Err(_) => result.notice = tr("JSON 无法逐项对比，已按文本处理").into(),
                }
            }
            result.kind = tr("文本行");
            by_line(a, b)
        } else {
            result.kind = "HEX";
            by_line(&hexdump(a), &hexdump(b))
        };
        match lines {
            Ok(rows) => result.finish(rows),
            Err(e) => {
                result.notice = e.to_string();
                result
            }
        }
    }
    fn finish(mut self, rows: Vec<Pair>) -> Self {
        let (mut add, mut remove, mut change) = (0, 0, 0);
        for item in &rows {
            if item.left.is_none() {
                add += 1;
            } else if item.right.is_none() {
                remove += 1;
            } else if item.changed() {
                change += 1;
            }
        }
        self.summary = tf!(
            "新增 {add}    删除 {remove}    修改 {change}",
            "Added {add}    Removed {remove}    Changed {change}"
        );
        self.rows = rows;
        self.filter(true);
        self
    }
    pub fn filter(&mut self, changes: bool) {
        self.visible = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| !changes || r.changed())
            .map(|(i, _)| i)
            .collect();
    }
    pub fn report(&self, left: &str, right: &str) -> String {
        use std::fmt::Write;
        let mut s = format!("--- {left}\n+++ {right}\n{}  {}\n", self.kind, self.summary);
        for r in self.rows.iter().filter(|r| r.changed()) {
            for (sign, side) in [('-', &r.left), ('+', &r.right)] {
                if let Some((key, value)) = side {
                    let _ = writeln!(
                        s,
                        "{sign} {key}  {}",
                        value.replace('\r', "␍").replace('\n', "↵")
                    );
                }
            }
        }
        s
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn suggestions_are_contextual() {
        use super::Hint;
        assert_eq!(
            Hint::detect(b"SGVsbG8gV29ybGQ=", false),
            Hint::Decode("Base64 解码")
        );
        assert_eq!(
            Hint::detect(b"hello%20you", false),
            Hint::Decode("URL 解码")
        );
        assert_eq!(Hint::detect(&[31, 139, 0], false), Hint::Decode("解压预览"));
        assert_eq!(Hint::detect(b"simple", false), Hint::Plain);
        assert!(matches!(
            Hint::detect(b"1700000000123", false),
            Hint::Time(_)
        ));
        assert!(matches!(Hint::detect(b"broken", true), Hint::Invalid(_)));
        assert_eq!(Hint::detect(b"[]", false), Hint::Json);
    }
    use super::*;
    use std::io::Write;

    #[test]
    fn smart_decode_keeps_large_numbers_and_paths() {
        let s = r#"{"x.y":[1234567890123456789012,"中文"],"a\"b":true}"#;
        let data = STANDARD.encode(s);
        let view = Projection::build(data.as_bytes(), Mode::Auto).unwrap();
        assert_eq!(view.format, "Base64 → JSON");
        let t = view.tree.unwrap();
        assert_eq!(t[2].path, r#"$["x.y"][0]"#);
        assert_eq!(&view.text[t[2].span.clone()], "1234567890123456789012");
        assert_eq!(visible(&t, &HashSet::from([1]), ""), vec![0, 1, 4]);
        assert_eq!(visible(&t, &HashSet::from([1]), "中文"), vec![3]);
        assert_eq!(t[4].path, r#"$["a\"b"]"#);
        assert_eq!(
            Projection::build(data.as_bytes(), Mode::Raw).unwrap().text,
            data
        );
    }
    #[test]
    fn handles_binary_percent_encoding_and_epochs() {
        assert!(
            Projection::build(&[255, 0], Mode::Auto)
                .unwrap()
                .text
                .contains("ff 00")
        );
        assert_eq!(unescape("%E4%B8%AD+%25").unwrap(), "中+%".as_bytes());
        assert!(unescape("%a").is_err());
        assert!(decode64("hello!").is_err());
        assert!(timestamp("-1").unwrap().contains("1969-12-31T23:59:59"));
        assert_eq!(
            timestamp("1700000000").unwrap(),
            timestamp("1700000000000").unwrap()
        );
    }
    #[test]
    fn gzip_zlib_and_expansion_limits() {
        for len in [100, LIMIT + 1] {
            let mut g = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            g.write_all(&vec![65; len]).unwrap();
            let b = g.finish().unwrap();
            assert_eq!(Projection::build(&b, Mode::Auto).is_ok(), len <= LIMIT);
        }
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(b"[42]").unwrap();
        assert_eq!(
            Projection::build(&z.finish().unwrap(), Mode::Auto)
                .unwrap()
                .format,
            "Zlib → JSON"
        );
    }
    #[test]
    fn diff_ignores_key_order_not_precision_or_type() {
        let a = br#"{"k":1234567890123456789012,"v":true,"a":[1]}"#;
        let b = br#"{"a":[1,2],"k":1234567890123456789013,"v":"true"}"#;
        let d = Comparison::build(a, b, true);
        assert_eq!(d.summary, "新增 1    删除 0    修改 2");
        assert!(
            Comparison::build(br#"{"a":1,"b":2}"#, br#"{"b":2,"a":1}"#, true)
                .visible
                .is_empty()
        );
        assert_eq!(
            Comparison::build(br#"{"a":1,"a":2}"#, br#"{"a":2}"#, true).kind,
            "文本行"
        );
    }
    #[test]
    fn snapshot_ignores_set_order_and_rejects_partial_collections() {
        use desk_redis_client::{Document, Row};
        let mut doc = Document {
            kind: "set".into(),
            total: Some(2),
            rows: ["c", "a"]
                .iter()
                .map(|k| Row {
                    field: k.to_string(),
                    text: k.to_string(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let a = collection(&doc).unwrap();
        doc.rows.reverse();
        assert_eq!(collection(&doc).unwrap(), a);
        doc.kind = "list".into();
        let b = collection(&doc).unwrap();
        doc.rows.reverse();
        assert_ne!(collection(&doc).unwrap(), b);
        doc.next = Some(1);
        assert!(collection(&doc).is_none());
        doc.next = None;
        doc.filter = "test*".into();
        assert!(collection(&doc).is_none());
        doc.filter.clear();
        doc.rows[0].binary = true;
        assert!(collection(&doc).is_none());
    }
    #[test]
    fn embedded_percent_escapes_do_not_trigger_decoding_in_json() {
        let s = br#"{"url":"a%20b"}"#;
        let view = Projection::build(s, Mode::Auto).unwrap();
        assert_eq!(view.format, "JSON");
        assert!(view.text.contains("%20"));
    }
    #[test]
    fn diff_tracks_insertions_and_line_endings() {
        let mut d = Comparison::build(b"b\nc\n", b"a\nb\nc", false);
        assert_eq!(d.summary, "新增 1    删除 0    修改 1");
        assert_eq!(d.visible.len(), 2);
        d.filter(false);
        assert_eq!(d.visible.len(), 3);
        assert!(d.report("A", "B").contains("- 2  c↵"));
        assert_eq!(Comparison::build(&[255], &[254], true).visible.len(), 1);
    }
}
