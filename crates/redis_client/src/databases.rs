use super::*;
use desk_core::i18n::tr;
use desk_core::tf;

#[derive(Default, Debug)]
pub struct Databases {
    /// CONFIG and INFO may be authorized independently of SELECT.
    pub limit: Option<u32>,
    pub keys: Option<BTreeMap<u32, u64>>,
}

pub(super) fn key_counts(info: &str) -> BTreeMap<u32, u64> {
    info.lines()
        .filter_map(|line| {
            let (name, values) = line.strip_prefix("db")?.split_once(':')?;
            let count = values.split(',').find_map(|v| v.strip_prefix("keys="))?;
            Some((name.parse().ok()?, count.parse().ok()?))
        })
        .collect()
}

pub enum Selection {
    Applied,
    Rejected(String),
}

impl Client {
    pub async fn databases(&self) -> Databases {
        if self.p.mode == Mode::Cluster {
            return Databases {
                limit: Some(1),
                keys: None,
            };
        }
        let Some(node) = self.nodes.values().next() else {
            return Databases::default();
        };
        let mut config = node.conn.clone();
        let mut info = node.conn.clone();
        let (limit, keys) = tokio::join!(
            async {
                cmd("CONFIG")
                    .arg("GET")
                    .arg("databases")
                    .query_async::<HashMap<String, u32>>(&mut config)
                    .await
                    .ok()?
                    .get("databases")
                    .copied()
                    .filter(|n| *n > 0 && *n <= i32::MAX as u32)
            },
            async {
                let text = cmd("INFO")
                    .arg("keyspace")
                    .query_async::<String>(&mut info)
                    .await
                    .ok()?;
                Some(key_counts(&text))
            }
        );
        Databases { limit, keys }
    }

    /// A Redis rejection leaves the original DB selected. On an ambiguous
    /// network failure the caller must drop this client before any more work.
    pub async fn select_database(&mut self, db: u32) -> Result<Selection> {
        if self.p.mode == Mode::Cluster {
            return Ok(Selection::Rejected(tr("Cluster 仅支持 DB 0").into()));
        }
        if db > i32::MAX as u32 {
            return Ok(Selection::Rejected(tr("DB 编号超出范围").into()));
        }
        if db == self.p.db {
            return Ok(Selection::Applied);
        }
        if std::sync::Arc::strong_count(&self.survey_scope) > 1 {
            return Ok(Selection::Rejected(
                tr("请先停止大 Key 检测或等待检测完成").into(),
            ));
        }
        let node = self.nodes.values_mut().next().context(tr("未连接"))?;
        match cmd("SELECT")
            .arg(db)
            .query_async::<Value>(&mut node.conn)
            .await
        {
            Ok(Value::Okay) => {
                self.p.db = db;
                Ok(Selection::Applied)
            }
            Err(e) if e.code().is_some() => {
                let message = match e.code() {
                    Some("NOPERM") => tr("当前账号没有 SELECT 权限").into(),
                    _ if e.to_string().contains("DB index is out of range") => {
                        tf!(
                            "DB {db} 超出服务器支持的范围",
                            "DB {db} out of server range"
                        )
                    }
                    _ => tf!("切换 DB {db} 失败 · {e}", "Cannot switch to DB {db} · {e}"),
                };
                Ok(Selection::Rejected(message))
            }
            Err(e) => Err(e.into()),
            Ok(_) => bail!(tr("SELECT 响应异常")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyspace_skips_unrelated_lines_and_handles_sparse_databases() {
        let counts = key_counts(
            "# Keyspace\r\ndb0:keys=5,expires=1\r\ndb79:expires=2,keys=420\r\ndb4:keys=x\ndb_bad:keys=1\n",
        );
        assert_eq!(counts, BTreeMap::from([(0, 5), (79, 420)]));
    }
}
