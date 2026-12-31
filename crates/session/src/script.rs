use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::{Duration, Instant};

pub struct ScriptProgress {
    pub total: usize,
    done: AtomicUsize,
    cancelled: AtomicBool,
}
impl ScriptProgress {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
    pub fn done(&self) -> usize {
        self.done.load(Ordering::Relaxed)
    }
}

#[derive(Clone)]
struct Line {
    number: usize,
    args: Vec<String>,
    recall: Option<String>,
}
#[derive(Clone)]
pub struct Script {
    lines: Vec<Line>,
    multi: bool,
    pub progress: Arc<ScriptProgress>,
}
// Only retain ordinary lookups and known data commands in this session.
// Never retain authentication, administrative, scripting or unknown commands.
fn recallable(args: &[String]) -> bool {
    match args[0].to_ascii_uppercase().as_str() {
        "COMMAND" | "ECHO" => false,
        "PING" => args.len() == 1,
        _ => risk(args) != Risk::Confirm,
    }
}
// Only known verb names are safe. Never echo unknown verbs or arguments.
pub(super) fn safe_verb(args: &[String]) -> String {
    let name = args[0].to_ascii_uppercase();
    match name.as_str() {
        "SET" | "DEL" | "UNLINK" | "SETEX" | "PSETEX" | "MSET" | "HSET" | "HDEL" | "SADD"
        | "SREM" | "ZADD" | "ZREM" | "RPUSH" | "LPUSH" | "LSET" | "JSON.SET" | "XADD" | "XACK"
        | "XCLAIM" | "PUBLISH" | "INCR" | "INCRBY" | "DECR" | "APPEND" | "EXPIRE" | "PEXPIRE"
        | "PERSIST" | "FLUSHDB" | "FLUSHALL" | "RENAME" | "COPY" => name,
        _ => tr("1 条命令").into(),
    }
}
impl Script {
    pub(super) fn audit_scope(&self) -> String {
        if self.lines.len() == 1 {
            safe_verb(&self.lines[0].args)
        } else {
            tf!(
                "{} 条命令 · {} 条可能写入",
                "{} commands · {} possible writes",
                self.lines.len(),
                self.lines
                    .iter()
                    .filter(|l| risk(&l.args) != Risk::Read)
                    .count()
            )
        }
    }
    pub fn parse(source: &str, multi: bool) -> Result<Self> {
        ensure!(source.len() <= 256 * 1024, tr("命令内容超过 256 KiB"));
        ensure!(
            multi || !source.contains(['\r', '\n']),
            tr("多行命令请切换到脚本模式")
        );
        let mut lines = Vec::new();
        for (i, line) in source.lines().enumerate() {
            let text = line.trim_start();
            if text.is_empty() || (multi && text.starts_with('#')) {
                continue;
            }
            let number = i + 1;
            ensure!(lines.len() < 100, tr("每次最多执行 100 条命令"));
            let args = parse(text).with_context(|| {
                tf!(
                    "第 {number} 行的命令格式有误",
                    "Invalid command on line {number}"
                )
            })?;
            ensure!(
                !args[0].is_empty(),
                tf!(
                    "第 {number} 行的命令名称为空",
                    "Missing command on line {number}"
                )
            );
            if args[0].eq_ignore_ascii_case("SELECT") {
                ensure!(
                    !multi,
                    tf!(
                        "第 {number} 行不能在脚本中切换 DB，请用单条 SELECT 或顶部 DB 菜单",
                        "Line {number} switches DB. Use a standalone SELECT or the DB menu."
                    )
                );
                ensure!(args.len() == 2, tr("用法为 SELECT 加一个 DB 编号"));
            }
            if multi {
                ensure!(
                    !matches!(
                        args[0].to_ascii_uppercase().as_str(),
                        "MULTI"
                            | "EXEC"
                            | "DISCARD"
                            | "WATCH"
                            | "UNWATCH"
                            | "AUTH"
                            | "HELLO"
                            | "SUBSCRIBE"
                            | "PSUBSCRIBE"
                            | "SSUBSCRIBE"
                            | "MONITOR"
                    ),
                    tf!(
                        "第 {number} 行需要持续连接，脚本每行使用独立连接",
                        "Line {number} needs a persistent connection. Each line runs separately."
                    )
                );
            }
            let recall = (text.len() <= 4096 && recallable(&args)).then(|| text.to_owned());
            lines.push(Line {
                number,
                args,
                recall,
            });
        }
        ensure!(!lines.is_empty(), tr("请输入命令"));
        Ok(Self {
            progress: Arc::new(ScriptProgress {
                total: lines.len(),
                done: AtomicUsize::new(0),
                cancelled: AtomicBool::new(false),
            }),
            lines,
            multi,
        })
    }
    /// Echo only commands allowed by the in-memory history policy.
    pub fn interactive_line(&self) -> Option<&str> {
        if self.multi {
            return None;
        }
        Some(self.lines[0].recall.as_deref().unwrap_or("…"))
    }
    // SELECT belongs to the persistent workspace, not a one-shot command socket.
    pub fn database_target(&self) -> Option<&str> {
        let args = &self.lines[0].args;
        args[0]
            .eq_ignore_ascii_case("SELECT")
            .then(|| args[1].as_str())
    }
    pub fn risk(&self) -> Risk {
        if !self.multi {
            return risk(&self.lines[0].args);
        }
        if self.lines.iter().any(|line| risk(&line.args) != Risk::Read) {
            Risk::Confirm
        } else {
            Risk::Read
        }
    }
    pub fn warning(&self) -> String {
        let verb = |l: &Line| {
            l.args[0]
                .chars()
                .take(24)
                .collect::<String>()
                .to_ascii_uppercase()
        };
        if !self.multi {
            return tf!(
                "确认执行 {} 命令？此操作可能修改或删除数据。",
                "Run {}? This may change or delete data.",
                verb(&self.lines[0])
            );
        }
        let writes = self
            .lines
            .iter()
            .filter(|l| risk(&l.args) != Risk::Read)
            .collect::<Vec<_>>();
        let names = writes
            .iter()
            .take(5)
            .map(|l| tf!("第 {} 行 {}", "Line {} · {}", l.number, verb(l)))
            .collect::<Vec<_>>();
        tf!(
            "执行 {} 条命令，其中 {} 条可能写入或删除数据（{}）？各行独立执行，出错即停，已执行的命令不会回滚。",
            "Run {} commands including {} possible writes or deletions ({})? Each runs independently. Stops on error without rollback.",
            self.lines.len(),
            writes.len(),
            names.join("、")
        )
    }
}
pub struct CommandRecord {
    pub line: String,
    pub elapsed: Duration,
    pub ok: bool,
}
#[derive(Default)]
pub struct ConsoleReport {
    pub node: String,
    pub text: String,
    pub elapsed: Duration,
    pub records: Vec<CommandRecord>,
    pub completed: usize,
    pub total: usize,
    pub error: bool,
    pub uncertain: bool,
}
impl ConsoleReport {
    pub fn failed(message: String) -> Self {
        Self {
            error: true,
            text: message,
            ..Default::default()
        }
    }
}
pub(super) async fn execute(
    a: &mut Active,
    script: Script,
    confirmed: bool,
    epoch: (&AtomicU64, u64),
) -> Result<Event> {
    use std::fmt::Write;
    a.guard.check(script.risk(), confirmed)?;
    for line in &script.lines {
        a.guard.check(risk(&line.args), confirmed)?;
    }
    let start = Instant::now();
    let mut report = ConsoleReport {
        total: script.lines.len(),
        ..Default::default()
    };
    let stop = || epoch.0.load(Ordering::SeqCst) != epoch.1 || script.progress.cancelled();
    for line in script.lines {
        if stop() {
            break;
        }
        if risk(&line.args) != Risk::Read && a.profile.production && a.client.ping().await.is_err()
        {
            a.guard.lock();
            return Ok(Event::Lost(tf!(
                "第 {} 行执行前连接中断，已停止。此前成功 {} 条，未回滚。",
                "Disconnected before line {}. Stopped. {} succeeded without rollback.",
                line.number,
                report.completed
            )));
        }
        if stop() {
            break;
        }
        let now = Instant::now();
        let result = if script.multi {
            a.client.console(&line.args).await
        } else {
            a.client.interactive(&line.args).await
        };
        let elapsed = now.elapsed();
        if let Some(text) = line.recall {
            report.records.push(CommandRecord {
                line: text,
                elapsed,
                ok: result.is_ok(),
            });
        }
        let (node, output) = match &result {
            Ok(s) => {
                report.completed += 1;
                script
                    .progress
                    .done
                    .store(report.completed, Ordering::Relaxed);
                s.split_once('\n').unwrap_or(("", s))
            }
            Err(e) => {
                report.error = true;
                report.uncertain = desk_redis_client::uncertain(e);
                (
                    "",
                    &*if script.multi {
                        tf!("错误 · {e:#}", "Error · {e:#}")
                    } else {
                        format!("{e:#}")
                    },
                )
            }
        };
        if script.multi {
            if !report.text.is_empty() {
                report.text.push_str("\n\n");
            }
            let _ = writeln!(
                report.text,
                "[{}] {}    {}    {:.2} ms",
                line.number,
                line.args[0].to_ascii_uppercase(),
                node,
                elapsed.as_secs_f64() * 1000.
            );
        } else {
            report.node = node.to_owned();
        }
        report.text.push_str(output);
        if report.text.len() > 1024 * 1024 {
            report
                .text
                .truncate(report.text.floor_char_boundary(1024 * 1024));
            report
                .text
                .push_str(tr("\n… 输出超过 1 MiB，已截断并停止后续命令。"));
            report.error = true;
        }
        if report.error {
            break;
        }
    }
    if !report.error && report.completed < report.total {
        report.error = true;
        let _ = write!(
            report.text,
            "{}",
            tf!(
                "\n已停止，跳过 {} 条命令，之前的操作未回滚。",
                "\nStopped. Skipped {} commands. Earlier operations were not rolled back.",
                report.total - report.completed
            )
        );
    }
    report.elapsed = start.elapsed();
    Ok(Event::Ran(report))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn select_is_only_a_standalone_workspace_command() {
        let select = Script::parse(" sElEcT '7' ", false).unwrap();
        assert_eq!(select.database_target(), Some("7"));
        for command in ["SELECT", "select 0 1", "SELECT 1\nGET x"] {
            assert!(Script::parse(command, false).is_err());
        }
        assert!(Script::parse("SELECT 1", true).is_err());
        assert_eq!(
            Script::parse("GET SELECT", false)
                .unwrap()
                .database_target(),
            None
        );
    }
    #[test]
    fn parses_before_execution_and_requires_confirmation_for_all_script_writes() {
        let s = Script::parse("# comment\n  \nGET 'a b'\nSET x y", true).unwrap();
        assert_eq!(s.risk(), Risk::Confirm);
        assert_eq!(s.lines[0].args[1], "a b");
        assert!(s.warning().contains("第 4 行 SET"));
        assert_eq!(
            Script::parse("GET a\nPING", true).unwrap().risk(),
            Risk::Read
        );
        assert_eq!(Script::parse("SET x y", false).unwrap().risk(), Risk::Write);
        for input in [
            "# empty",
            "SET x v\nGET 'bad",
            "MULTI\nGET x\nEXEC",
            "SELECT 2\nGET a",
            &"PING\n".repeat(101),
        ] {
            assert!(Script::parse(input, true).is_err());
        }
        assert!(Script::parse("GET a\nDEL a", false).is_err());
    }
    #[test]
    fn excludes_credentials_from_history() {
        for input in [
            "AUTH abc",
            "HELLO 3 AUTH a b",
            "MIGRATE a b c d e AUTH pw",
            "CONFIG SET requirepass secret",
            "acl setuser admin >secret",
            "unknown p",
            "ECHO pass",
        ] {
            let script = Script::parse(input, false).unwrap();
            assert!(script.lines[0].recall.is_none());
            assert_eq!(script.interactive_line(), Some("…"));
        }
    }
}
