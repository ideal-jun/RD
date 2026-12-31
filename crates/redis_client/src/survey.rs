//! Read-only, bounded sampling. Retain key names and measurements, never values.
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use std::{
    collections::{HashSet, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

const BATCH: usize = 64;
const MAX_NAMES: usize = 32 * 1024 * 1024;
const MAX_ROUNDS: usize = 10_000;

#[derive(Clone, Debug)]
pub struct SurveyOptions {
    pub pattern: String,
    pub min_bytes: u64,
    pub min_members: u64,
    pub limit: usize,
}
impl Default for SurveyOptions {
    fn default() -> Self {
        Self {
            pattern: "*".into(),
            min_bytes: 1 << 20,
            min_members: 10_000,
            limit: 10_000,
        }
    }
}
impl SurveyOptions {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=100_000).contains(&self.limit),
            tr("扫描上限应在 1 到 100000 之间")
        );
        ensure!(
            self.min_bytes > 0 || self.min_members > 0,
            tr("请至少启用一个阈值")
        );
        Ok(())
    }
}
#[derive(Default)]
pub struct SurveyProgress {
    stop: AtomicBool,
    scanned: AtomicUsize,
    rounds: AtomicUsize,
}
impl SurveyProgress {
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    pub fn scanned(&self) -> usize {
        self.scanned.load(Ordering::Relaxed)
    }
    pub fn rounds(&self) -> usize {
        self.rounds.load(Ordering::Relaxed)
    }
}

pub struct KeySample {
    pub key: Arc<[u8]>,
    pub node: String,
    pub kind: String,
    pub memory: Option<u64>,
    pub length: Option<u64>,
    pub ttl: Option<i64>,
}
impl KeySample {
    pub fn members(&self) -> Option<u64> {
        self.length.filter(|_| self.kind != "string")
    }
    pub fn exceeds(&self, o: &SurveyOptions) -> bool {
        (o.min_bytes > 0 && self.memory.is_some_and(|n| n >= o.min_bytes))
            || (o.min_members > 0 && self.members().is_some_and(|n| n >= o.min_members))
    }
}
#[derive(Default, Debug)]
pub struct Allocation {
    pub keys: usize,
    pub bytes: u64,
}
#[derive(Default)]
pub struct Survey {
    pub options: SurveyOptions,
    pub scanned: usize,
    pub rounds: usize,
    pub skipped: usize,
    pub measured: usize,
    pub bytes: u64,
    pub hits: usize,
    pub rows: Vec<KeySample>,
    pub groups: [Vec<(String, Allocation)>; 4],
    pub warnings: Vec<String>,
    pub partial: Option<&'static str>,
}
impl Survey {
    fn warn(&mut self, reason: String) {
        if self.warnings.len() < 8 && !self.warnings.contains(&reason) {
            self.warnings.push(reason);
        }
    }
    fn aggregate(&mut self) {
        let mut groups: [HashMap<String, Allocation>; 4] = Default::default();
        for sample in &self.rows {
            self.hits += usize::from(sample.exceeds(&self.options));
            let Some(bytes) = sample.memory else { continue };
            self.measured += 1;
            self.bytes = self.bytes.saturating_add(bytes);
            let lifetime = match sample.ttl {
                Some(-1) => tr("永久"),
                Some(0..=3599) => tr("不足 1 小时"),
                Some(3600..=86399) => tr("1 小时至 1 天"),
                Some(86400..) => tr("1 天及以上"),
                _ => tr("TTL 未知"),
            };
            let prefix = match sample.key.iter().position(|b| *b == b':') {
                None => tr("无目录").into(),
                Some(end) => {
                    let part = &sample.key[..=end];
                    match std::str::from_utf8(part) {
                        Ok(s) if !s.chars().any(char::is_control) => s.to_owned(),
                        _ => tr("二进制目录").into(),
                    }
                }
            };
            for (g, label) in groups.iter_mut().zip([
                sample.kind.clone(),
                prefix,
                lifetime.into(),
                sample.node.clone(),
            ]) {
                let bucket = g.entry(label).or_default();
                bucket.keys += 1;
                bucket.bytes = bucket.bytes.saturating_add(bytes);
            }
        }
        self.groups = groups.map(|g| {
            let mut rows = g.into_iter().collect::<Vec<_>>();
            rows.sort_unstable_by(|a, b| b.1.bytes.cmp(&a.1.bytes).then(a.0.cmp(&b.0)));
            if rows.len() > 12 {
                let mut rest = Allocation::default();
                for (_, v) in rows.drain(11..) {
                    rest.bytes = rest.bytes.saturating_add(v.bytes);
                    rest.keys += v.keys;
                }
                rows.push((tr("其他").into(), rest));
            }
            rows
        });
        self.rows
            .sort_unstable_by(|a, b| b.memory.cmp(&a.memory).then(a.key.cmp(&b.key)));
    }
}

fn length_command(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "string" => "STRLEN",
        "list" => "LLEN",
        "hash" => "HLEN",
        "set" => "SCARD",
        "zset" => "ZCARD",
        "stream" => "XLEN",
        _ => return None,
    })
}
type Reply<T> = redis::RedisResult<T>;
async fn measure(
    node: &str,
    conn: &mut Conn,
    keys: &[Arc<[u8]>],
    report: &mut Survey,
) -> Result<()> {
    let mut pipe = redis::pipe();
    for key in keys {
        pipe.cmd("TYPE").arg(key.as_ref());
    }
    let types: Vec<Reply<String>> = pipe.ignore_errors().query_async(conn).await?;
    ensure!(types.len() == keys.len(), tr("TYPE 响应数量不符"));
    let mut pending = Vec::new();
    let mut pipe = redis::pipe();
    for (key, raw) in keys.iter().zip(types) {
        let kind = match raw {
            Ok(v) if v != "none" => data::kind(&v),
            Ok(_) => {
                report.skipped += 1;
                continue;
            }
            Err(e) => {
                report.skipped += 1;
                report.warn(format!("{node} · TYPE · {e}"));
                continue;
            }
        };
        pipe.cmd("MEMORY")
            .arg("USAGE")
            .arg(key.as_ref())
            .arg("SAMPLES")
            .arg(5);
        pipe.cmd("TTL").arg(key.as_ref());
        if let Some(op) = length_command(&kind) {
            pipe.cmd(op).arg(key.as_ref());
        }
        pending.push((key.clone(), kind));
    }
    if pending.is_empty() {
        return Ok(());
    }
    let values: Vec<Reply<Option<i64>>> = pipe.ignore_errors().query_async(conn).await?;
    let mut values = values.into_iter();
    for (key, kind) in pending {
        let memory = values.next().context(tr("缺少 MEMORY 响应"))?;
        let ttl = values.next().context(tr("缺少 TTL 响应"))?;
        let len = length_command(&kind).map(|op| (op, values.next()));
        if matches!(memory, Ok(None)) || matches!(ttl, Ok(Some(-2))) {
            report.skipped += 1;
            continue;
        }
        let mut read = |op: &str, v: Reply<Option<i64>>| {
            v.unwrap_or_else(|e| {
                report.warn(format!("{node} · {op} · {e}"));
                None
            })
        };
        let memory = read("MEMORY USAGE", memory).and_then(|v| u64::try_from(v).ok());
        let ttl = read("TTL", ttl);
        let length = match len {
            Some((op, n)) => {
                read(op, n.context(tr("缺少长度响应"))?).and_then(|v| u64::try_from(v).ok())
            }
            None => None,
        };
        report.rows.push(KeySample {
            key,
            kind,
            memory,
            ttl,
            length,
            node: node.to_owned(),
        });
    }
    Ok(())
}

// Multiplexed handles share the existing authenticated connections and tunnels.
// A scan can yield between batches without occupying the session's command queue.
pub struct SurveySource {
    _scope: Arc<()>,
    nodes: VecDeque<(String, Conn, u64)>,
    warnings: Vec<String>,
}
impl Client {
    pub fn survey_source(&self) -> SurveySource {
        SurveySource {
            _scope: self.survey_scope.clone(),
            nodes: self
                .nodes
                .iter()
                .map(|(a, n)| (a.clone(), n.conn.clone(), 0))
                .collect(),
            warnings: self.issues.clone(),
        }
    }
}
impl SurveySource {
    pub async fn run(
        mut self,
        options: SurveyOptions,
        progress: &SurveyProgress,
    ) -> Result<Survey> {
        options.validate()?;
        let mut report = Survey {
            options,
            warnings: self.warnings,
            ..Default::default()
        };
        let mut seen = HashSet::<Arc<[u8]>>::new();
        let mut name_bytes = 0;
        'scan: while let Some((node, mut conn, cursor)) = self.nodes.pop_front() {
            if progress.stopped() {
                report.partial = Some(tr("已停止"));
                break;
            }
            if report.rounds >= MAX_ROUNDS {
                report.partial = Some(tr("已达扫描轮次上限"));
                break;
            }
            let pattern = if report.options.pattern.is_empty() {
                "*"
            } else {
                &report.options.pattern
            };
            let reply = cmd("SCAN")
                .arg(cursor)
                .arg("MATCH")
                .arg(pattern)
                .arg("COUNT")
                .arg(BATCH)
                .query_async::<(u64, Vec<Vec<u8>>)>(&mut conn)
                .await;
            report.rounds += 1;
            progress.rounds.store(report.rounds, Ordering::Relaxed);
            let (next, keys) = match reply {
                Ok(v) => v,
                Err(e) => {
                    report.warn(format!("{node} · SCAN · {e}"));
                    continue;
                }
            };
            let mut todo = Vec::new();
            for key in keys {
                if seen.contains(key.as_slice()) {
                    continue;
                }
                if seen.len() >= report.options.limit {
                    report.partial = Some(tr("已达 Key 上限"));
                    break;
                }
                if key.len() > MAX_NAMES - name_bytes {
                    report.partial = Some(tr("已达名称内存上限"));
                    break;
                }
                name_bytes += key.len();
                let key: Arc<[u8]> = key.into();
                seen.insert(key.clone());
                todo.push(key);
            }
            for chunk in todo.chunks(BATCH) {
                if progress.stopped() {
                    report.partial = Some(tr("已停止"));
                    break 'scan;
                }
                let before = report.rows.len();
                report.scanned += chunk.len();
                if let Err(e) = measure(&node, &mut conn, chunk, &mut report).await {
                    report.warn(tf!(
                        "{node} · 元数据读取失败 · {e:#}",
                        "{node} · Metadata read failed · {e:#}"
                    ));
                    report.rows.truncate(before);
                    report.skipped = report.scanned - before;
                    progress.scanned.store(report.scanned, Ordering::Relaxed);
                    continue 'scan;
                }
                progress.scanned.store(report.scanned, Ordering::Relaxed);
            }
            if next != 0 {
                self.nodes.push_back((node, conn, next));
            }
            if report.scanned >= report.options.limit && !self.nodes.is_empty() {
                report.partial = Some(tr("已达 Key 上限"));
            }
            if report.partial.is_some() {
                break;
            }
            if !self.nodes.is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        if report.partial.is_none() && !report.warnings.is_empty() {
            report.partial = Some(tr("部分数据不可用"));
        }
        report.aggregate();
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn threshold_bounds_and_group_totals() {
        let mut s = Survey::default();
        for limit in [0, 100001] {
            assert!(
                SurveyOptions {
                    limit,
                    ..Default::default()
                }
                .validate()
                .is_err()
            );
        }
        s.options.min_members = 0;
        s.options.min_bytes = 0;
        assert!(s.options.validate().is_err());
        s.options.min_bytes = 10;
        for i in 0..16 {
            let key: Vec<u8> = if i == 0 {
                vec![255, 58, 0]
            } else {
                format!("p{i}:x").into_bytes()
            };
            s.rows.push(KeySample {
                key: key.into(),
                node: "n".into(),
                kind: "set".into(),
                memory: Some(i),
                length: Some(20_000),
                ttl: Some(if i < 8 { -1 } else { 3600 }),
            });
        }
        s.aggregate();
        assert_eq!(s.hits, 6);
        assert_eq!(s.groups[1].len(), 12);
        assert_eq!(s.groups[2].len(), 2);
        assert_eq!(s.bytes, 120);
        for g in &s.groups {
            assert_eq!(g.iter().map(|(_, v)| v.bytes).sum::<u64>(), 120);
            assert_eq!(g.iter().map(|(_, v)| v.keys).sum::<usize>(), 16);
        }
    }
}
