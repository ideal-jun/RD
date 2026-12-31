//! One subscription socket per connected workspace. The bounded inbox keeps
//! traffic out of the request/reply lane even when the desktop is paused.
use super::*;
use desk_core::i18n::tr;
use futures_util::StreamExt;
use redis::aio::{PubSub, PubSubSink};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::SystemTime,
};

const MAX_BODY: usize = 64 * 1024;
const MAX_BUFFER: usize = 4 * 1024 * 1024;
const MAX_MESSAGES: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Topic {
    pub name: String,
    pub pattern: bool,
}
fn valid_channel(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && name.len() <= 4096 && !name.chars().any(char::is_control),
        tr("频道或模式须为 1 到 4096 字节，不能含控制字符")
    );
    Ok(())
}
#[derive(Clone)]
pub struct Publication {
    pub channel: String,
    pub body: String,
}
impl Publication {
    pub fn validate(&self) -> Result<()> {
        valid_channel(&self.channel)?;
        ensure!(
            self.body.len() <= 512 * 1024,
            tr("发布内容不能超过 512 KiB")
        );
        Ok(())
    }
}
pub struct Packet {
    pub at: SystemTime,
    pub channel: Vec<u8>,
    pub pattern: Option<String>,
    pub data: Vec<u8>,
    pub length: usize,
}
impl Packet {
    fn size(&self) -> usize {
        self.channel.len() + self.pattern.as_ref().map_or(0, String::len) + self.data.len()
    }
}
#[derive(Default)]
struct Buffer {
    items: VecDeque<Packet>,
    bytes: usize,
    missed: u64,
    closed: bool,
}
impl Buffer {
    fn push(&mut self, item: Packet) {
        self.bytes += item.size();
        self.items.push_back(item);
        while self.items.len() > MAX_MESSAGES || self.bytes > MAX_BUFFER {
            let Some(old) = self.items.pop_front() else {
                break;
            };
            self.bytes -= old.size();
            self.missed += 1;
        }
    }
}
#[derive(Default, Clone)]
pub struct Inbox(Arc<Mutex<Buffer>>);
impl Inbox {
    pub fn same_channel(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub fn drain(&self) -> (VecDeque<Packet>, u64, bool) {
        let mut b = self.0.lock().unwrap();
        b.bytes = 0;
        (
            std::mem::take(&mut b.items),
            std::mem::take(&mut b.missed),
            b.closed,
        )
    }
    pub fn pending(&self) -> (u64, bool) {
        let b = self.0.lock().unwrap();
        (b.items.len() as u64 + b.missed, b.closed)
    }
}
pub struct Subscription {
    pub topics: Vec<Topic>,
    pub inbox: Inbox,
}
pub struct Subscriber {
    sink: PubSubSink,
    task: tokio::task::JoinHandle<()>,
    _tunnel: Option<desk_transport::Tunnel>,
    inbox: Inbox,
    topics: Vec<Topic>,
}
impl Drop for Subscriber {
    fn drop(&mut self) {
        self.task.abort();
        self.inbox.0.lock().unwrap().closed = true;
    }
}
impl Client {
    fn messaging_node(&self) -> Result<&str> {
        self.nodes
            .keys()
            .next()
            .map(String::as_str)
            .context(tr("连接已断开"))
    }
    async fn subscriber(&self) -> Result<Subscriber> {
        let addr = self.messaging_node()?;
        let (sub, tunnel) = timeout(Duration::from_secs(9), async {
            let (stream, tunnel) = desk_transport::connect(addr, &self.p, &self.s).await?;
            let sub = PubSub::new(&connection_info(&self.p, &self.s, false), stream).await?;
            Ok::<_, anyhow::Error>((sub, tunnel))
        })
        .await
        .context(tr("订阅连接超时"))??;
        let (sink, mut messages) = sub.split();
        let inbox = Inbox::default();
        let reader = inbox.clone();
        let task = tokio::spawn(async move {
            while let Some(m) = messages.next().await {
                let data = m.get_payload_bytes();
                let Ok(channel) = m.get_channel::<Vec<u8>>() else {
                    continue;
                };
                let packet = Packet {
                    at: SystemTime::now(),
                    channel,
                    pattern: m.get_pattern::<Option<String>>().unwrap_or_default(),
                    data: data[..data.len().min(MAX_BODY)].to_vec(),
                    length: data.len(),
                };
                reader.0.lock().unwrap().push(packet);
            }
            reader.0.lock().unwrap().closed = true;
        });
        Ok(Subscriber {
            sink,
            task,
            _tunnel: tunnel,
            inbox,
            topics: vec![],
        })
    }

    pub async fn listen(
        &self,
        slot: &mut Option<Subscriber>,
        topic: Topic,
        add: bool,
    ) -> Result<Option<Subscription>> {
        valid_channel(&topic.name)?;
        if slot.as_ref().is_some_and(|s| s.task.is_finished()) {
            *slot = None;
        }
        if slot.is_none() {
            ensure!(add, tr("订阅已断开"));
            *slot = Some(self.subscriber().await?);
        }
        let s = slot.as_mut().unwrap();
        ensure!(
            s.topics.contains(&topic) != add,
            tr("已订阅或已取消，请检查列表")
        );
        ensure!(
            !add || s.topics.len() < 32,
            tr("每个连接最多同时订阅 32 项")
        );
        let result = timeout(Duration::from_secs(6), async {
            let name = &topic.name;
            match (topic.pattern, add) {
                (false, true) => s.sink.subscribe(name).await,
                (true, true) => s.sink.psubscribe(name).await,
                (false, false) => s.sink.unsubscribe(name).await,
                (true, false) => s.sink.punsubscribe(name).await,
            }
        })
        .await;
        match result {
            Err(_) => {
                *slot = None;
                bail!(tr("订阅操作超时，订阅连接已关闭"))
            }
            Ok(Err(e)) => {
                if s.topics.is_empty() || s.task.is_finished() {
                    *slot = None;
                }
                return Err(e.into());
            }
            Ok(Ok(())) => {}
        }
        if add {
            s.topics.push(topic)
        } else {
            s.topics.retain(|t| *t != topic)
        }
        if s.topics.is_empty() {
            *slot = None;
            return Ok(None);
        }
        Ok(Some(Subscription {
            topics: s.topics.clone(),
            inbox: s.inbox.clone(),
        }))
    }
    pub async fn publish(&self, publication: &Publication) -> Result<u64> {
        publication.validate()?;
        let mut node = dial(self.messaging_node()?, &self.p, &self.s, false).await?;
        if self.p.mode == Mode::Sentinel {
            primary(&mut node).await?;
        }
        Ok(cmd("PUBLISH")
            .arg(&publication.channel)
            .arg(&publication.body)
            .query_async(&mut node.conn)
            .await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inbox_keeps_recent_packets_and_counts_overflow() {
        let inbox = Inbox::default();
        for n in 0..550 {
            inbox.0.lock().unwrap().push(Packet {
                at: SystemTime::now(),
                channel: vec![1],
                pattern: None,
                data: vec![0; 10000],
                length: n,
            });
        }
        let (items, loss, closed) = inbox.drain();
        assert!(!closed);
        assert_eq!(items.len() as u64 + loss, 550);
        assert!(items.len() * 10001 <= MAX_BUFFER);
        assert_eq!(items.back().unwrap().length, 549);
        assert_eq!(inbox.pending(), (0, false));
    }
}
