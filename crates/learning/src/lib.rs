//! Offline learning sessions. The only serializable state is a small set of
//! catalog identifiers. Neither the terminal nor the engine owns a connection.
use desk_core::i18n::tr;
use desk_core::tf;
mod catalog;
mod engine;
mod labs;
mod line;

pub use catalog::*;
use engine::{Database, Failure};
pub use labs::{LABS, Lab, Task};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, VecDeque},
    time::Instant,
};

pub fn command(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|d| d.name.eq_ignore_ascii_case(name))
}
impl Command {
    pub fn matches(&self, q: &str) -> bool {
        let g = &GROUPS[self.group];
        let q = q.trim().to_ascii_lowercase();
        [
            self.name,
            tr(self.title),
            tr(self.description),
            tr(g.title),
            g.kind,
            g.tag,
        ]
        .iter()
        .any(|t| t.to_ascii_lowercase().contains(&q))
            || self.examples.iter().any(|ex| {
                tr(ex.title).to_ascii_lowercase().contains(&q)
                    || tr(ex.note).to_ascii_lowercase().contains(&q)
            })
    }
    pub fn help(&self) -> String {
        let mut text = tf!(
            "{} {}\n{} · Redis {} 起 · {}\n{}",
            "{} {}\n{} · Since Redis {} · {}\n{}",
            self.name,
            self.syntax,
            if self.write {
                tr("写入")
            } else {
                tr("只读")
            },
            self.since,
            tr(self.cost),
            tr(self.description)
        );
        for (heading, rows) in HEADINGS.iter().zip(self.details) {
            text.push_str(&format!("\n{}", tr(heading)));
            for (k, v) in rows {
                text.push_str(&format!("\n  {}   {}", tr(k), tr(v)))
            }
        }
        for ex in self.examples {
            text.push_str(&format!("\n  {}", ex.line))
        }
        text
    }
}
fn help(query: &str) -> String {
    if query.is_empty() {
        let mut text = String::from(tr(
            "# help SET 查看用法，help @string 查看分类，:lab 列出练习。",
        ));
        for (id, g) in GROUPS.iter().enumerate() {
            let names = COMMANDS
                .iter()
                .filter(|d| d.group == id)
                .map(|d| d.name)
                .collect::<Vec<_>>()
                .join("  ");
            text.push_str(&format!("\n{:<14} {names}", g.tag))
        }
        text.push_str(tr("\n# :why 解释结果   :time 60 快进   clear 清屏   :reset 重置数据\n# :hint 提示   :answer 填入答案   :retry 重试   :exit 返回自由练习"));
        return text;
    }
    if let Some(d) = command(query) {
        return d.help();
    }
    let group = GROUPS.iter().position(|g| {
        g.tag.eq_ignore_ascii_case(query)
            || g.kind.eq_ignore_ascii_case(query.trim_start_matches('@'))
    });
    let lines = COMMANDS
        .iter()
        .filter(|d| group.map_or_else(|| d.matches(query), |g| d.group == g))
        .map(|d| format!("{:<11} {}  ·  {}", d.name, tr(d.title), tr(d.cost)))
        .collect::<Vec<_>>();
    if lines.is_empty() {
        tr("# 未找到相关命令，输入 help 查看支持范围。").into()
    } else {
        lines.join("\n")
    }
}

#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Progress {
    pub favorites: BTreeSet<String>,
    pub practiced: BTreeSet<String>,
    pub completed: BTreeSet<usize>,
}

#[derive(Debug)]
pub struct Exchange {
    pub id: usize,
    pub line: String,
    pub output: String,
}

#[derive(Default)]
pub struct Room {
    db: Database,
    checkpoint: Database,
    step: usize,
    why: Option<String>,
    history: VecDeque<String>,
    recall: Option<(usize, String)>,
    log: VecDeque<Exchange>,
    serial: usize,
    log_bytes: usize,
}
impl Room {
    pub fn log(&self) -> &VecDeque<Exchange> {
        &self.log
    }
    pub fn step(&self) -> usize {
        self.step
    }
    pub fn clear(&mut self) {
        self.log.clear();
        self.log_bytes = 0;
    }
    pub fn stop_recall(&mut self) {
        self.recall = None;
    }
    pub fn recall(&mut self, up: bool, current: &str) -> Option<String> {
        if self.history.is_empty() {
            return None;
        }
        if self
            .recall
            .as_ref()
            .is_some_and(|(idx, _)| self.history[*idx] != current)
        {
            self.recall = None
        }
        match self.recall.take() {
            None if !up => return None,
            None => self.recall = Some((0, current.to_string())),
            Some((i, draft)) if up => {
                self.recall = Some(((i + 1).min(self.history.len() - 1), draft))
            }
            Some((0, draft)) => return Some(draft),
            Some((i, draft)) => self.recall = Some((i - 1, draft)),
        }
        Some(self.history[self.recall.as_ref()?.0].clone())
    }
    fn record(&mut self, line: &str, output: String) {
        self.serial += 1;
        self.log_bytes += line.len() + output.len();
        self.log.push_back(Exchange {
            id: self.serial,
            line: line.into(),
            output,
        });
        while self.log.len() > 120 || (self.log.len() > 1 && self.log_bytes > 256 * 1024) {
            if let Some(old) = self.log.pop_front() {
                self.log_bytes -= old.line.len() + old.output.len()
            }
        }
    }
    fn reset(&mut self) {
        self.db = Database::default();
        self.checkpoint = Database::default();
        self.step = 0;
        self.why = None;
    }
}

pub struct Course {
    pub progress: Progress,
    pub hints: bool,
    rooms: Vec<Room>,
    current: usize,
    last_tick: Instant,
}

impl Course {
    pub fn new(mut progress: Progress) -> Self {
        progress.completed.retain(|i| *i < LABS.len());
        progress.favorites.retain(|s| command(s).is_some());
        progress.practiced.retain(|s| command(s).is_some());
        let mut s = Self {
            progress,
            hints: true,
            rooms: (0..=LABS.len()).map(|_| Room::default()).collect(),
            current: 0,
            last_tick: Instant::now(),
        };
        let saved = s.progress.practiced.clone();
        s.submit("ZADD weekly 92 Lin 85 Bo 98 Tao");
        s.submit("ZRANGE weekly 0 1 REV WITHSCORES");
        s.progress.practiced = saved;
        s
    }
    pub fn active(&self) -> usize {
        self.current
    }
    pub fn room(&self) -> &Room {
        &self.rooms[self.current]
    }
    pub fn log_len(&self, id: usize) -> usize {
        self.rooms[id].log.len()
    }
    pub fn room_mut(&mut self) -> &mut Room {
        &mut self.rooms[self.current]
    }
    pub fn lab(&self) -> Option<&'static Lab> {
        LABS.get(self.current.checked_sub(1)?)
    }
    pub fn task(&self) -> Option<&'static Task> {
        self.lab()?.tasks.get(self.room().step)
    }
    pub fn switch(&mut self, id: usize) {
        if id < self.rooms.len() {
            self.current = id;
        }
    }
    fn tick(&mut self) {
        let elapsed = self.last_tick.elapsed().as_millis() as i64;
        self.last_tick += std::time::Duration::from_millis(elapsed as u64);
        self.rooms[0].db.advance(elapsed);
    }
    pub fn choices(&mut self, input: &str) -> Vec<String> {
        self.tick();
        line::complete(&self.room().db, input)
    }
    fn stage(&self) -> String {
        let Some(lab) = self.lab() else {
            return String::new();
        };
        let step = self.room().step;
        match lab.tasks.get(step) {
            Some(task) => format!(
                "\n# [{}/{}] {}",
                step + 1,
                lab.tasks.len(),
                tr(task.instruction)
            ),
            None => tr("\n# 挑战完成！:exit 返回自由练习，:reset 重做本题。").into(),
        }
    }
    pub fn answer(&self) -> Option<&'static str> {
        let task = self.task()?;
        if self.current == 1
            && self.room().step == 3
            && self
                .room()
                .checkpoint
                .keys
                .get("sms:42")
                .and_then(|e| e.until)
                .is_some_and(|t| self.room().db.now < t)
        {
            Some(":time 60")
        } else {
            Some(task.answer)
        }
    }
    fn run(&mut self, name: &str, args: &[String]) -> String {
        let lab = self.current.checked_sub(1);
        let room = self.room_mut();
        // A manual DEL is not proof that the rate limit expired.
        let expected_expiry = room.checkpoint.keys.get("sms:42").and_then(|e| e.until);
        let (reply, why) = match room.db.run(name, args) {
            Ok(pair) => pair,
            Err(Failure(text, why)) => {
                room.why = Some(why.into());
                return text;
            }
        };
        room.why = Some(why);
        let mut text = reply.render();
        if let Some(i) = lab
            && room.step < LABS[i].tasks.len()
        {
            let timed = i == 0 && room.step == 3;
            let valid_clock = !timed || expected_expiry.is_some_and(|t| room.db.now >= t);
            if valid_clock && labs::passes(i, room.step, &room.db, name, args, &reply) {
                room.step += 1;
                room.checkpoint = room.db.clone();
                text.push_str(&tf!(
                    "\n# ✓ 第 {} 步通过",
                    "\n# ✓ Step {} passed",
                    room.step
                ));
                if room.step == LABS[i].tasks.len() {
                    self.progress.completed.insert(i);
                }
                text.push_str(&self.stage());
            } else {
                text.push_str(tr("\n# 尚未完成本步。:hint 查看提示，:retry 恢复本步。"));
            }
        }
        self.progress.practiced.insert(name.into());
        text
    }

    /// Returns a draft for the prompt only when explicitly requested.
    /// The caller keeps a separate editable field and cursor per room.
    pub fn submit(&mut self, line: &str) -> Option<&'static str> {
        let raw = line.trim();
        self.tick();
        let origin = self.current;
        let room = self.room_mut();
        room.stop_recall();
        if raw.is_empty() {
            return None;
        }
        if line.len() > 2048 || line.contains(['\n', '\r']) {
            room.record("…", tr("# 请一次输入一行，最多 2048 字节。").into());
            return None;
        }
        let parsed = line::parse(raw);
        let first = parsed
            .as_ref()
            .and_then(|v| v.first().map(String::as_str))
            .unwrap_or_else(|| {
                raw.split_whitespace()
                    .next()
                    .unwrap_or("")
                    .trim_matches(['\'', '"'])
            });
        let cmd = first.to_ascii_uppercase();
        if matches!(
            cmd.as_str(),
            "AUTH" | "HELLO" | "ACL" | "CONFIG" | "MIGRATE" | "REPLICAOF" | "SLAVEOF"
        ) || raw.to_ascii_lowercase().contains("redis://")
            || raw.to_ascii_lowercase().contains("rediss://")
        {
            room.record(
                "…",
                tr("# 练习不接受凭据、连接地址或配置命令，未记录参数。").into(),
            );
            return None;
        }
        // A cleared terminal should recall the last meaningful command.
        if cmd == "CLEAR" && parsed.as_ref().is_some_and(|words| words.len() == 1) {
            room.clear();
            return None;
        }
        if room.history.front().is_none_or(|v| v != raw) {
            room.history.push_front(raw.into());
            room.history.truncate(120);
        }
        let Some(words) = parsed else {
            room.why = Some(tr("检查引号是否闭合，练习环境只支持 UTF-8 文本。").into());
            room.record(raw, "Invalid argument(s)".into());
            return None;
        };
        let args = &words[1..];
        let mut draft = None;
        let text = match (cmd.as_str(), args) {
            ("HELP" | "?", _) => help(&args.join(" ")),
            (":WHY", []) => format!(
                "# {}",
                room.why.as_deref().unwrap_or(tr("先执行一条 Redis 命令。"))
            ),
            (":LAB", []) => {
                let mut text = String::from(tr("# 选择一个独立场景"));
                for (i, l) in LABS.iter().enumerate() {
                    text.push_str(&format!(
                        "\n:lab {}   {}   {}",
                        i + 1,
                        tr(l.title),
                        l.commands
                    ))
                }
                text
            }
            (":LAB", [n]) => match n.parse::<usize>() {
                Ok(id) if (1..=LABS.len()).contains(&id) => {
                    self.switch(id);
                    tf!(
                        "# 进入{}，:exit 可返回。",
                        "# Entering {}. Type :exit to return.",
                        tr(LABS[id - 1].title)
                    )
                }
                _ => tr("# 输入 :lab 查看可用场景。").into(),
            },
            (":EXIT", []) => {
                self.switch(0);
                tr("# 已返回自由练习。").into()
            }
            (":TIME", [n]) => match n.parse::<i64>() {
                Ok(secs @ 1..=86400) => {
                    let expired = room.db.advance(secs * 1000);
                    tf!(
                        "# 时钟前进 {secs} 秒，{expired} 个键过期。",
                        "# Advanced {secs} s. Expired keys: {expired}."
                    )
                }
                _ => tr("# 用法为 :time 60，范围 1 到 86400 秒。").into(),
            },
            (":SET", [opt])
                if opt.eq_ignore_ascii_case("hints") || opt.eq_ignore_ascii_case("nohints") =>
            {
                self.hints = opt.eq_ignore_ascii_case("hints");
                if self.hints {
                    tr("# 已开启语法提示。").into()
                } else {
                    tr("# 已关闭语法提示。").into()
                }
            }
            (":RESET", []) => {
                room.reset();
                tf!(
                    "# 当前环境的数据已重置。{}",
                    "# Data reset.{}",
                    self.stage()
                )
            }
            (":HINT" | ":ANSWER" | ":RETRY", []) if origin == 0 => {
                tr("# 输入 :lab 选择练习。").into()
            }
            (":RETRY", []) => {
                room.db = room.checkpoint.clone();
                room.why = None;
                tf!(
                    "# 已恢复本步初始状态。{}",
                    "# Step restored.{}",
                    self.stage()
                )
            }
            (":HINT" | ":ANSWER", []) => match self.answer() {
                Some(line) if cmd == ":ANSWER" => {
                    draft = Some(line);
                    tr("# 已填入参考答案，按回车执行。").into()
                }
                Some(line) => {
                    let hint = command(line.split_whitespace().next().unwrap_or(""))
                        .map(|d| format!("{} {}", d.name, d.syntax))
                        .unwrap_or_else(|| tr(":time 秒数").into());
                    format!("# {hint}{}", self.stage())
                }
                None => tr("# 挑战已完成，:reset 可重新练习。").into(),
            },
            (name, _) if command(name).is_some() => self.run(name, args),
            _ => {
                room.why = Some(tr("学习终端仅执行本地支持的命令，输入 help 查看列表。").into());
                tr("# 本地模拟未收录该命令或用法，输入 help 查看支持范围。").into()
            }
        };
        self.rooms[origin].record(raw, text);
        draft
    }
}
