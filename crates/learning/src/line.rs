//! Interactive prompt helpers. A Redis argument containing # is data, not a shell comment.
use super::{COMMANDS, GROUPS, command, engine::Database};

pub fn parse(line: &str) -> Option<Vec<String>> {
    let mut chars = line.chars().peekable();
    let mut args = vec![];
    while let Some(c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut word = String::new();
        while let Some(ch) = chars.next() {
            match ch {
                '"' | '\'' => {
                    let quote = ch;
                    loop {
                        let ch = chars.next()?;
                        if ch == quote {
                            break;
                        }
                        if ch == '\\' && (quote == '"' || chars.peek() == Some(&'\'')) {
                            word.push(match chars.next()? {
                                'n' => '\n',
                                't' => '\t',
                                'r' => '\r',
                                'a' => '\x07',
                                'b' => '\x08',
                                'x' => {
                                    let hi = chars.next()?.to_digit(16)?;
                                    let lo = chars.next()?.to_digit(16)?;
                                    let byte = (hi * 16 + lo) as u8;
                                    if !byte.is_ascii() {
                                        return None;
                                    }
                                    byte as char
                                }
                                other => other,
                            });
                        } else {
                            word.push(ch)
                        }
                    }
                    if chars.peek().is_some_and(|c| !c.is_whitespace()) {
                        return None;
                    }
                    break;
                }
                x if x.is_whitespace() => break,
                _ => word.push(ch),
            }
        }
        args.push(word)
    }
    Some(args)
}

const LOCAL: &[&str] = &[
    "HELP", "CLEAR", ":why", ":lab", ":hint", ":answer", ":time", ":retry", ":reset", ":exit",
    ":set",
];
pub(crate) fn complete(db: &Database, line: &str) -> Vec<String> {
    let prefix = line.rsplit(char::is_whitespace).next().unwrap_or("");
    let words: Vec<_> = line[..line.len() - prefix.len()]
        .split_whitespace()
        .collect();
    let cmd = words.first().copied().unwrap_or("").to_ascii_uppercase();
    let mut opts = Vec::new();
    match (cmd.as_str(), words.len()) {
        ("", 0) if !prefix.is_empty() => {
            opts.extend(COMMANDS.iter().map(|d| d.name));
            opts.extend_from_slice(LOCAL)
        }
        ("HELP" | "?", 1) => {
            opts.extend(COMMANDS.iter().map(|d| d.name));
            opts.extend(GROUPS.iter().map(|g| g.tag));
        }
        (":LAB", 1) => opts.extend(["1", "2", "3"]),
        (":SET", 1) => opts.extend(["hints", "nohints"]),
        ("SET", 3..) => opts.extend(["EX", "PX", "NX", "XX", "KEEPTTL"]),
        ("EXPIRE", 3..) => opts.extend(["NX", "XX", "GT", "LT"]),
        ("ZRANGE", 4..) => opts.extend(["REV", "WITHSCORES"]),
        (name, 1) if command(name).is_some() && name != "PING" => {
            return db
                .keys
                .iter()
                .filter(|(k, e)| k.starts_with(prefix) && e.until.is_none_or(|t| t > db.now))
                .map(|(k, _)| {
                    if k.is_empty()
                        || k.contains(['\'', '"', '\\'])
                        || k.chars().any(|c| c.is_control() || c.is_whitespace())
                    {
                        format!("{k:?}")
                    } else {
                        k.clone()
                    }
                })
                .collect();
        }
        _ => {}
    }
    opts.into_iter()
        .filter(|x| {
            x.to_ascii_uppercase()
                .starts_with(&prefix.to_ascii_uppercase())
        })
        .map(str::to_owned)
        .collect()
}
