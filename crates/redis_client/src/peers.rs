//! CLIENT LIST is scoped to a server, not a logical database. A client ID
//! only identifies a connection on the exact node that reported it.
use super::*;
use desk_core::APP_NAME;
use desk_core::i18n::tr;
use desk_core::tf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub node: String,
    pub id: u64,
    pub addr: String,
    pub name: String,
    pub user: String,
    pub db: Option<u32>,
    pub flags: String,
    pub command: String,
    pub age: Option<u64>,
    pub idle: Option<u64>,
    pub memory: Option<u64>,
    pub output: Option<u64>,
    pub subscriptions: u64,
    pub caller: Option<u64>,
}
impl Peer {
    fn is_workspace(&self) -> bool {
        // Older clients can still be connected to the same server.
        matches!(self.name.as_str(), APP_NAME | "RedisDesk")
    }

    pub fn protected(&self) -> Option<&'static str> {
        if self.caller == Some(self.id) {
            Some(tr("当前连接"))
        } else if self.caller.is_none() {
            Some(tr("无法核对自身 ID"))
        } else if self.is_workspace() {
            Some(tr("工作区连接"))
        } else if self.flags.contains(['M', 'S', 'O']) {
            Some(tr("复制或监控连接"))
        } else if self.flags.is_empty() || self.id == 0 || self.db.is_none() {
            Some(tr("身份信息不完整"))
        } else {
            None
        }
    }
    pub fn category(&self) -> &'static str {
        if self.caller == Some(self.id) {
            tr("当前连接")
        } else if self.is_workspace() {
            tr("工作区")
        } else if self.flags.contains('M') {
            tr("主节点")
        } else if self.flags.contains('S') {
            tr("副本")
        } else if self.flags.contains('O') {
            tr("监控")
        } else if self.flags.contains('b') {
            tr("阻塞")
        } else if self.flags.contains('P') || self.subscriptions > 0 {
            tr("订阅")
        } else {
            tr("普通")
        }
    }
    fn check_target(&self, latest: &Self) -> Result<()> {
        ensure!(
            self.protected().is_none() && latest.protected().is_none(),
            tr("此连接受保护")
        );
        ensure!(
            self.node == latest.node
                && self.caller == latest.caller
                && self.id == latest.id
                && self.addr == latest.addr
                && self.user == latest.user
                && self.name == latest.name
                && self.db == latest.db
                && self.category() == latest.category(),
            tr("连接信息已变化，请刷新后重新选择")
        );
        Ok(())
    }
}
#[derive(Default)]
pub struct PeerList {
    pub rows: Vec<Peer>,
    pub warnings: Vec<String>,
}
fn parse_peer(node: &str, line: &str, caller: Option<u64>) -> Option<Peer> {
    let fields: HashMap<_, _> = line
        .split_ascii_whitespace()
        .filter_map(|part| part.split_once('='))
        .collect();
    let get = |k: &str| fields.get(k).copied().unwrap_or("");
    let number = |k: &str| get(k).parse::<u64>().ok();
    let id = number("id")?;
    let addr = get("addr");
    if addr.is_empty() {
        return None;
    }
    Some(Peer {
        node: node.into(),
        id,
        addr: addr.into(),
        name: get("name").into(),
        user: get("user").into(),
        db: get("db").parse().ok(),
        flags: get("flags").into(),
        command: get("cmd").into(),
        age: number("age"),
        idle: number("idle"),
        memory: number("tot-mem"),
        output: number("omem"),
        subscriptions: ["sub", "psub", "ssub"]
            .iter()
            .filter_map(|k| number(k))
            .fold(0, u64::saturating_add),
        caller,
    })
}
async fn list_node(node: &str, conn: &mut Conn) -> Result<PeerList> {
    let caller = cmd("CLIENT").arg("ID").query_async::<u64>(conn).await.ok();
    let raw = cmd("CLIENT")
        .arg("LIST")
        .query_async::<Vec<u8>>(conn)
        .await?;
    let mut result = PeerList::default();
    let mut invalid = 0;
    for line in String::from_utf8_lossy(&raw)
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        match parse_peer(node, line, caller) {
            Some(p) => result.rows.push(p),
            None => invalid += 1,
        }
    }
    if invalid > 0 {
        result.warnings.push(tf!(
            "{node} · 已跳过 {invalid} 条不完整记录",
            "{node} · Skipped {invalid} incomplete entries"
        ));
    }
    if caller.is_none() {
        result.warnings.push(tf!(
            "{node} · 缺少 CLIENT ID，禁用断开操作",
            "{node} · Missing CLIENT ID. Disconnect disabled."
        ));
    }
    Ok(result)
}
impl Client {
    // Best-effort identification of other open workspaces. A restricted
    // ACL may refuse SETNAME, so CLIENT ID is checked independently.
    pub async fn identify_workspace(&mut self) {
        for n in self.nodes.values_mut() {
            let _ = cmd("CLIENT")
                .arg("SETNAME")
                .arg(APP_NAME)
                .query_async::<()>(&mut n.conn)
                .await;
        }
    }
    pub async fn peers(&mut self) -> PeerList {
        let mut result = PeerList {
            warnings: self.issues.clone(),
            ..Default::default()
        };
        for (addr, node) in &mut self.nodes {
            match list_node(addr, &mut node.conn).await {
                Ok(mut list) => {
                    result.rows.append(&mut list.rows);
                    result.warnings.append(&mut list.warnings);
                }
                Err(e) => result
                    .warnings
                    .push(format!("{addr} · CLIENT LIST · {e:#}")),
            }
        }
        result
    }
    pub async fn disconnect_peer(&mut self, peer: &Peer) -> Result<()> {
        ensure!(peer.protected().is_none(), tr("此连接受保护"));
        let node = self
            .nodes
            .get_mut(&peer.node)
            .context(tr("来源节点已改变，请刷新"))?;
        let list = list_node(&peer.node, &mut node.conn).await?;
        let row = list
            .rows
            .iter()
            .find(|p| p.id == peer.id)
            .context(tr("目标已离线，请刷新列表"))?;
        peer.check_target(row)?;
        let killed = cmd("CLIENT")
            .arg("KILL")
            .arg("ID")
            .arg(peer.id)
            .arg("ADDR")
            .arg(&peer.addr)
            .arg("SKIPME")
            .arg("YES")
            .query_async::<u64>(&mut node.conn)
            .await
            .map_err(|e| {
                if e.is_timeout() || e.is_io_error() {
                    anyhow::anyhow!(crate::recovery::UnknownOutcome("断开结果未知，请刷新核对"))
                } else {
                    e.into()
                }
            })?;
        ensure!(killed == 1, tr("目标已离线或状态已变化，请刷新列表"));
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protect_current_and_legacy_workspace_names() {
        for name in ["RD", "RedisDesk"] {
            let line = format!("id=8 addr=127.0.0.1:1000 name={name} db=0 flags=N");
            let peer = parse_peer("a", &line, Some(1)).unwrap();
            assert_eq!(peer.category(), "工作区");
            assert_eq!(peer.protected(), Some("工作区连接"));
            assert!(peer.check_target(&peer).is_err());
        }
    }

    #[test]
    fn parse_future_fields_and_recheck_identity() {
        let p = parse_peer("a","id=45 addr=[::1]:234 name=app=v1 user=default db=3 flags=P ssub=1 sub=2 new=x=4 idle=0 cmd=get",Some(2)).unwrap();
        assert_eq!(p.name, "app=v1");
        assert_eq!(p.category(), "订阅");
        assert_eq!(p.subscriptions, 3);
        assert_eq!(p.memory, None);
        assert!(p.check_target(&p).is_ok());
        for flags in ["M", "S", "O", ""] {
            assert!(
                Peer {
                    flags: flags.into(),
                    ..p.clone()
                }
                .protected()
                .is_some()
            );
        }
        for q in [
            Peer {
                addr: "a".into(),
                ..p.clone()
            },
            Peer {
                node: "b".into(),
                ..p.clone()
            },
            Peer {
                db: Some(0),
                ..p.clone()
            },
            Peer {
                caller: Some(45),
                ..p.clone()
            },
            Peer {
                caller: None,
                ..p.clone()
            },
            Peer {
                name: "RedisDesk".into(),
                ..p.clone()
            },
        ] {
            assert!(p.check_target(&q).is_err());
        }
        assert!(parse_peer("a", "invalid", None).is_none());
    }
}
