//! Exercise the full worker handshake against two independent loopback processes.
use anyhow::{Result, ensure};
use desk_core::{Profile, Secrets};
use desk_session::{Event, Reply, Request as R, Worker};
use std::{
    net::TcpListener,
    process::{Child, Command, Stdio},
    time::Duration,
};
use tokio::runtime::Runtime;

pub struct TestNode {
    server: Child,
    pub worker: Worker,
    pub rx: async_channel::Receiver<Reply>,
    pub profile: Profile,
}
impl Drop for TestNode {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
    }
}
impl TestNode {
    pub fn launch(rt: &Runtime, production: bool) -> Result<Self> {
        let port = TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
        let server = Command::new("redis-server")
            .args([
                "--bind",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--save",
                "",
                "--appendonly",
                "no",
                "--requirepass",
                &format!("qa-{port}"),
            ])
            .stdout(Stdio::null())
            .spawn()?;
        let (worker, rx) = Worker::start(rt);
        let mut node = Self {
            server,
            worker,
            rx,
            profile: Profile {
                address: format!("127.0.0.1:{port}"),
                production,
                ..Profile::local()
            },
        };
        for _ in 0..50 {
            ensure!(node.server.try_wait()?.is_none(), "isolated Redis exited");
            if matches!(
                node.ask(R::Connect(
                    node.profile.clone(),
                    Some(Secrets {
                        password: format!("qa-{port}"),
                        ..Default::default()
                    })
                )),
                Ok(Event::Connected(..))
            ) {
                return Ok(node);
            }
            std::thread::sleep(Duration::from_millis(45));
        }
        anyhow::bail!("isolated Redis failed to start")
    }
    pub fn ask(&self, req: R) -> Result<Event> {
        self.worker.send(req, None)?;
        let reply = self.rx.recv_blocking()?;
        assert_eq!(reply.session, self.worker.current());
        reply.result
    }
    pub fn cmd(&self, line: &str) -> Result<String> {
        let Event::Output(v) = self.ask(R::Command(line.to_owned(), true))? else {
            panic!()
        };
        Ok(v.split_once('\n').unwrap().1.to_owned())
    }
}
