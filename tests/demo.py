"""Run RD against disposable loopback data. No writes to existing servers."""
import argparse
import base64
import gzip
import os
import socket
import subprocess
import tempfile
import time
from pathlib import Path
from urllib.parse import quote

ROOT = Path(__file__).resolve().parents[1]


def demo():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="只检查演示数据")
    parser.add_argument("--bundle", action="store_true", help="使用已打包的 macOS 应用")
    parser.add_argument("--workspace", action="store_true", help="同时打开 DB 0 和 DB 1，演示连接隔离")
    parser.add_argument("--ops", action="store_true", help="加入大 Key 和可断开的演示客户端")
    options = parser.parse_args()
    if options.bundle:
        app = ROOT / "dist" / "RD.app" / "Contents" / "MacOS" / "RD"
        if not app.is_file():
            parser.error("请先运行 packaging/macos/bundle.sh debug")
    else:
        app = ROOT / "target" / "debug" / ("redis-desk.exe" if os.name == "nt" else "redis-desk")
        if not options.check:
            subprocess.run(["cargo", "build", "--locked"], cwd=ROOT, check=True)

    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = str(sock.getsockname()[1])

    with tempfile.TemporaryDirectory(prefix="redis-desk-demo-") as work:
        args = ["redis-server", "--port", port, "--bind", "127.0.0.1",
                "--save", "", "--appendonly", "no"]
        module = os.environ.get("REDIS_JSON_MODULE")
        if module:
            args += ["--loadmodule", str(Path(module).resolve())]

        with subprocess.Popen(args, cwd=work, stdout=subprocess.DEVNULL) as server:
            def redis(*cmd):
                return subprocess.check_output(
                    ["redis-cli", "-h", "127.0.0.1", "-p", port, "--raw", *cmd],
                    stderr=subprocess.DEVNULL, timeout=3, text=True,
                ).strip()

            clients = []
            try:
                for _ in range(100):
                    if server.poll() is not None:
                        raise RuntimeError("演示实例启动失败，请检查 Redis 和模块路径")
                    try:
                        if f"process_id:{server.pid}" in redis("INFO", "server").splitlines():
                            break
                    except subprocess.CalledProcessError:
                        pass
                    time.sleep(0.05)
                else:
                    raise RuntimeError("无法确认演示实例的身份")

                redis("SET", "order:1042", '{"status":"待发货","city":"深圳","total":268}')
                redis("SET", "order:1043", '{"status":"已完成","city":"杭州","total":93}')
                redis("SET", "order:pending:1044", '{"status":"待付款","city":"成都","total":76}')
                redis("SET", "order:pending:1045", '{"status":"待付款","city":"宁波","total":182}')
                redis("SET", "currency", "CNY")
                redis("HSET", "customer:137", "name", "陈雨", "level", "gold")
                redis("RPUSH", "queue:shipping", "1042", "1057")
                redis("SADD", "tags:1042", "包邮", "次日达")
                redis("ZADD", "rank:weekly", "93", "华东", "108", "华南")
                stream = "events:orders"
                for order, event in [("1042", "paid"), ("1043", "shipped"), ("1044", "created")]:
                    redis("XADD", stream, "*", "id", order, "event", event)
                redis("XGROUP", "CREATE", stream, "dispatch", "0")
                redis("XREADGROUP", "GROUP", "dispatch", "worker-1", "COUNT", "2", "STREAMS", stream, ">")
                redis("XGROUP", "CREATE", stream, "archive", "$")
                if redis("XPENDING", stream, "dispatch").splitlines()[0] != "2":
                    raise RuntimeError("演示消费组初始化失败")
                preview = '{"order":1042,"shipping":{"city":"深圳","items":["茶叶","咖啡"]}}'
                redis("SET", "viewer:base64", base64.b64encode(preview.encode()).decode())
                redis("SET", "viewer:url", quote(preview, safe=""))
                redis("SET", "viewer:timestamp", "1700000000123")
                subprocess.run(
                    ["redis-cli", "-h", "127.0.0.1", "-p", port, "-x", "SET", "viewer:gzip"],
                    input=gzip.compress(preview.encode()), check=True, capture_output=True, timeout=3,
                )
                if module:
                    redis("JSON.SET", "receipt:1042", ".", '{"shipping":{"city":"深圳"}}')
                if redis("DBSIZE") != ("15" if module else "14"):
                    raise RuntimeError("演示数据校验失败")
                print(f"临时实例 127.0.0.1:{port}，可搜索 order:*", flush=True)
                if options.ops:
                    redis("SETRANGE", "assets:catalog", str(2 * 1024 * 1024 - 1), "x")
                    redis("EXPIRE", "assets:catalog", "7200")
                    redis("SETRANGE", "cache:search", str(450 * 1024 - 1), "x")
                    redis("RPUSH", "queue:delivery", *["parcel"] * 12000)
                    if redis("LLEN", "queue:delivery") != "12000" or redis("STRLEN", "assets:catalog") != "2097152":
                        raise RuntimeError("大 Key 演示数据校验失败")
                    for name in ["demo-idle", "demo-worker"]:
                        peer = socket.create_connection(("127.0.0.1", int(port)), timeout=3)
                        clients.append(peer)
                        peer.sendall(f"CLIENT SETNAME {name}\r\n".encode())
                        with peer.makefile("rb") as response:
                            if response.readline(32) != b"+OK\r\n":
                                raise RuntimeError("演示客户端连接失败")
                    clients[-1].sendall(b"BLPOP demo:waiting 0\r\n")
                    print("运维演示 · assets:catalog 为 2 MiB，queue:delivery 含 12000 项，可断开 demo-idle", flush=True)
                extra = []
                if options.workspace:
                    redis("-n", "1", "SET", "currency", "USD")
                    redis("-n", "1", "HSET", "customer:200", "name", "Alex", "level", "silver")
                    redis("-n", "1", "SET", "order:1042", '{"status":"已付款","city":"纽约","total":39}')
                    if redis("-n", "1", "GET", "currency") != "USD" or redis("GET", "currency") != "CNY":
                        raise RuntimeError("多连接演示数据校验失败")
                    print("工作区演示 · currency 在 DB 0 为 CNY，在 DB 1 为 USD", flush=True)
                    extra = ["--connect", f"127.0.0.1:{port}", "--db", "1"]
                if not options.check:
                    subprocess.run([app, "--connect", f"127.0.0.1:{port}", *extra], check=True)
            finally:
                for client in clients:
                    client.close()
                if server.poll() is None:
                    server.terminate()
                    try:
                        server.wait(4)
                    except subprocess.TimeoutExpired:
                        server.kill()


if __name__ == "__main__":
    demo()
