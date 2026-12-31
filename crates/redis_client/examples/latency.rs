//! Run via tests/performance.py. The client only reads the isolated fixture.
use anyhow::{Result, ensure};
use desk_core::{Profile, Secrets};
use desk_redis_client::{Client, ExpirationFilter, KeyFilter, Scan};
use std::{
    env,
    time::{Duration, Instant},
};

fn report(label: &str, mut t: Vec<u128>) {
    t.sort_unstable();
    println!(
        "{label} n={} median_us={} p95_us={}",
        t.len(),
        t[(t.len() - 1) / 2],
        t[(t.len() * 95).div_ceil(100) - 1]
    );
}
async fn open(db: u32) -> Result<Client> {
    let port = env::var("RD_BENCH_PORT")?.parse::<u16>()?;
    Client::open(
        Profile {
            address: format!("127.0.0.1:{port}"),
            db,
            ..Profile::local()
        },
        Secrets {
            password: env::var("RD_BENCH_PASSWORD")?,
            ..Default::default()
        },
    )
    .await
}
async fn bench() -> Result<()> {
    let mut c = open(0).await?;
    let mut clients = Vec::new();
    for db in 1..=8 {
        clients.push(open(db).await?)
    }
    let filter = KeyFilter {
        kinds: vec!["string".into()],
        expiration: ExpirationFilter::Permanent,
    };
    let mut scan = Scan::default();
    let (mut h, mut l) = (0, 0);
    let mut samples: [Vec<u128>; 5] = Default::default();
    for i in 0..210 {
        let start = Instant::now();
        let hit = c
            .lookup(b"order:999999".to_vec(), &KeyFilter::default())
            .await?;
        ensure!(hit.keys.len() == 1 && hit.next.is_none());
        let exact = start.elapsed();
        let start = Instant::now();
        let batch = c.scan_filtered("order:*", scan, &filter).await?;
        ensure!(
            !batch.keys.is_empty()
                && batch
                    .keys
                    .iter()
                    .all(|k| k.starts_with(b"order:") && batch.kinds[k] == "string")
        );
        scan = batch.next.unwrap_or_default();
        let page = start.elapsed();
        let start = Instant::now();
        let hash = c.document(b"hash".to_vec(), h, String::new()).await?;
        ensure!(hash.total == Some(100_000) && !hash.rows.is_empty());
        h = hash.next.unwrap_or(0);
        let hash_time = start.elapsed();
        let start = Instant::now();
        let list = c.document(b"list".to_vec(), l, String::new()).await?;
        ensure!(
            list.total == Some(100_000)
                && list.rows.len() == 50
                && list.rows[0].text == l.to_string()
        );
        l = list.next.unwrap_or(0);
        let list_time = start.elapsed();
        let start = Instant::now();
        parallel(&mut clients).await?;
        if i >= 10 {
            for (v, d) in
                samples
                    .iter_mut()
                    .zip([exact, page, hash_time, list_time, start.elapsed()])
            {
                v.push(d.as_micros())
            }
        }
    }
    for (name, t) in [
        "exact",
        "filtered_page",
        "hash_page",
        "list_page",
        "eight_dbs",
    ]
    .into_iter()
    .zip(samples)
    {
        report(name, t)
    }
    let seconds = env::var("RD_BENCH_SECONDS")?.parse()?;
    if seconds > 0 {
        let clock = Instant::now();
        let mut rounds = 0;
        while clock.elapsed() < Duration::from_secs(seconds) {
            parallel(&mut clients).await?;
            rounds += 1;
            if rounds % 100 == 0 {
                let page = c.document(b"hash".to_vec(), h, String::new()).await?;
                ensure!(page.total == Some(100_000));
                h = page.next.unwrap_or_default();
                c.ping().await?;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        println!(
            "isolation_ok seconds={seconds} verified_reads={}",
            rounds * 8
        );
    }
    Ok(())
}
async fn parallel(clients: &mut [Client]) -> Result<()> {
    let docs = futures_util::future::try_join_all(
        clients
            .iter_mut()
            .map(|v| v.document(b"same".to_vec(), 0, String::new())),
    )
    .await?;
    for (index, d) in docs.iter().enumerate() {
        ensure!(d.rows[0].text == (index + 1).to_string(), "wrong DB")
    }
    Ok(())
}
fn main() -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(bench())
}
