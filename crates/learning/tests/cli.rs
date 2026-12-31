//! Compare formatted responses against a fresh private Redis instance.
//! This executable is built only for tests. The application never spawns Redis.
#![cfg(unix)]

use desk_learning::Course;
use std::{
    fs, io,
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Fixture(Child, std::path::PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = fs::remove_file(self.1.join("redis.sock"));
        let _ = fs::remove_dir(&self.1);
    }
}

#[test]
#[ignore = "requires redis-server >= 6.2 and redis-cli"]
fn matches_redis_cli() -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("rd-lab-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let mut server = Fixture(
        Command::new("redis-server")
            .args([
                "--port",
                "0",
                "--unixsocket",
                "redis.sock",
                "--unixsocketperm",
                "700",
                "--save",
                "",
                "--appendonly",
                "no",
            ])
            .current_dir(&dir)
            .stdout(Stdio::null())
            .spawn()?,
        dir,
    );
    for _ in 0..100 {
        if server.1.join("redis.sock").exists() {
            break;
        }
        assert!(server.0.try_wait()?.is_none(), "failed to start test Redis");
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut course = Course::new(Default::default());
    course.submit(":reset");
    for line in [
        "PING",
        "GET demo",
        "SET demo 41",
        "INCR demo",
        "GET demo",
        "TYPE demo",
        "SET demo other NX EX 60",
        "TTL demo",
        "EXPIRE demo 90",
        "SET demo other",
        "TTL demo",
        "SET k 3",
        "EXISTS k k demo",
        "KEYS d*",
        "DEL k k",
        "HSET user name Lin",
        "HGET user field",
        "HGETALL user",
        "GET user",
        "LPUSH stack a b c",
        "LRANGE stack -2 -1",
        "LRANGE stack 1 -9",
        "SADD visits a a",
        "SMEMBERS visits",
        "ZADD weekly 92 Lin 85 Bo 98 Tao",
        "ZADD weekly 99 Bo",
        "ZCARD weekly",
        "ZSCORE weekly Lin",
        "ZRANGE weekly 0 1 REV WITHSCORES",
        "ZADD tied 4 a 4 b",
        "ZRANGE tied 0 -1 REV",
    ] {
        let result = Command::new("redis-cli")
            .current_dir(&server.1)
            .args(["-s", "redis.sock", "--no-raw", "-2"])
            .args(line.split_ascii_whitespace())
            .output()?;
        assert!(
            result.status.success(),
            "{line}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        course.submit(line);
        assert_eq!(
            course.room().log().back().unwrap().output,
            String::from_utf8_lossy(&result.stdout).trim_end(),
            "{line}"
        );
    }
    Ok(())
}
