"""Compare release builds on the same private Redis dataset. Requires Redis 7+."""
import argparse
import os
from pathlib import Path
import secrets
import socket
import subprocess as sp
import tempfile
import time


def run(server, port, password, args):
    def cli(*cmd, db=0):
        assert server.poll() is None
        return sp.check_output(["redis-cli", "-e", "--raw", "-h", "127.0.0.1", "-p", str(port),
                                "-n", str(db), *cmd], text=True, stderr=sp.DEVNULL,
                               env={**os.environ, "REDISCLI_AUTH": password}).strip()
    for _ in range(100):
        try:
            if f"process_id:{server.pid}" in cli("INFO", "server").splitlines():
                break
        except sp.CalledProcessError:
            time.sleep(.05)
    else:
        raise RuntimeError("Private fixture did not start")
    for start in range(0, 1000000, 5000):
        cli("EVAL", """local a=tonumber(ARGV[1])
            for i=a,a+4999 do
              redis.call('SET','order:'..i,i)
              if i<100000 then
                redis.call('HSET','hash',i,i)
                redis.call('RPUSH','list',i)
              end
            end
            return 1""", "0", str(start))
    assert cli("DBSIZE") == "1000002"
    for db in range(1, 9):
        cli("SET", "same", str(db), db=db)
    for exe in args.binaries:
        print("benchmark", exe, flush=True)
        with sp.Popen([str(exe.resolve())], env={**os.environ, "RD_BENCH_PORT": str(port),
                       "RD_BENCH_PASSWORD": password, "RD_BENCH_SECONDS": str(args.seconds)}) as process:
            try:
                start = time.monotonic()
                samples = []
                while process.poll() is None:
                    try:
                        samples.append(int(sp.check_output(["ps", "-o", "rss=", "-p", str(process.pid)])))
                    except (ValueError, sp.CalledProcessError):
                        pass  # Last poll can coincide with process exit.
                    if time.monotonic() - start > args.seconds + 120:
                        raise TimeoutError(exe)
                    time.sleep(.5 if args.seconds else .05)
                if process.returncode:
                    raise RuntimeError(f"Benchmark failed {process.returncode}")
                if len(samples) > 3:
                    print(f"RSS_KiB warm={samples[2]} peak={max(samples)} final={samples[-1]}", flush=True)
            finally:
                if process.poll() is None:
                    process.kill()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, default=0, help="Extra multi-DB soak per binary")
    parser.add_argument("binaries", type=Path, nargs="*", default=[Path("target/release/examples/latency")])
    options = parser.parse_args()
    with tempfile.TemporaryDirectory() as root, socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
        s.close()
        password = secrets.token_hex()
        node = sp.Popen(["redis-server", "--bind", "127.0.0.1", "--port", str(port), "--dir", root,
                         "--save", "", "--appendonly", "no", "--requirepass", password], stdout=sp.DEVNULL)
        try:
            run(node, port, password, options)
        finally:
            node.terminate()
            node.wait(10)
