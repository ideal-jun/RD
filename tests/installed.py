"""Smoke-test an installed RD binary against a private, non-persistent Redis."""
import argparse
import os
from pathlib import Path
import re
import socket
import sqlite3
import subprocess as sp
import sys
import tempfile
import time


def wait_for(check, timeout, label):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            if check():
                return
        except sp.CalledProcessError:
            pass
        time.sleep(.15)
    raise RuntimeError("Timeout waiting for " + label)


def stop(child):
    if child.poll() is None:
        child.terminate()
        try:
            child.wait(8)
        except sp.TimeoutExpired:
            child.kill()
            child.wait()


def test(executable, profile=None, soak=0, reconnect=False):
    with tempfile.TemporaryDirectory(prefix="rd-package-") as root:
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = str(s.getsockname()[1])
        server = sp.Popen(["redis-server", "--bind", "127.0.0.1", "--port", port,
                           "--save", "", "--appendonly", "no"], cwd=root, stdout=sp.DEVNULL)
        try:
            def cli(*args, db=2):
                if server.poll() is not None:
                    raise RuntimeError("Private Redis stopped")
                return sp.check_output(["redis-cli", "-h", "127.0.0.1", "-p", port, "--raw",
                                        "-n", str(db), *args], text=True, stderr=sp.DEVNULL).strip()

            wait_for(lambda: f"process_id:{server.pid}" in cli("INFO", "server").splitlines(),
                     10, "private server identity")
            if cli("SET", "rd:package:check", "ok") != "OK":
                raise RuntimeError("Fixture creation failed")
            home = str(profile.resolve()) if profile else root
            env = {**os.environ, "HOME": home, "APPDATA": home, "LOCALAPPDATA": home,
                   "XDG_DATA_HOME": home, "XDG_CONFIG_HOME": home}
            databases = list(range(8)) if soak else [2]
            command = [str(executable.resolve())]
            for db in databases:
                if soak:
                    cli("EVAL", "for i=1,512 do redis.call('SET','sample:'..i,ARGV[1]) end return 1",
                        "0", str(db), db=db)
                command.extend(["--connect", "127.0.0.1:" + port, "--db", str(db)])
            app = sp.Popen(command, cwd=root, env=env)
            try:
                def connections():
                    return [dict(field.split("=", 1) for field in line.split() if "=" in field)
                            for line in cli("CLIENT", "LIST").splitlines() if "name=RD " in line]

                def scans():
                    match = re.search(r"cmdstat_scan:calls=(\d+)", cli("INFO", "commandstats"))
                    return int(match[1]) if match else 0

                def ready():
                    if app.poll() is not None:
                        raise RuntimeError(f"RD exited early ({app.returncode})")
                    clients = connections()
                    stats = cli("INFO", "commandstats")
                    return {str(db) for db in databases} <= {c["db"] for c in clients} and all(
                        re.search(f"cmdstat_{op}:calls=[1-9]", stats) for op in ("scan", "type"))

                wait_for(ready, 60, "workspace connection, DB selection, SCAN and TYPE")
                time.sleep(3)
                if reconnect:
                    old = {c["id"] for c in connections() if c["db"] == "2"}
                    before = scans()
                    if not old or not before:
                        raise RuntimeError("No live DB 2 connection to interrupt")
                    for client_id in old:
                        if cli("CLIENT", "KILL", "ID", client_id) != "1":
                            raise RuntimeError("Failed to interrupt the private connection")
                    wait_for(lambda: ready() and scans() > before and
                             old.isdisjoint(c["id"] for c in connections()), 30,
                             "new DB 2 connection and a fresh scan")
                    print("PASS reconnected to DB 2 and refreshed the workspace")
                if soak:
                    begin = time.monotonic()
                    samples = []
                    while time.monotonic() - begin < soak:
                        if not ready():
                            raise RuntimeError("Lost a workspace connection")
                        rss = int(sp.check_output(["ps", "-o", "rss=", "-p", str(app.pid)]))
                        samples.append(rss)
                        if len(samples) % 12 == 1:
                            print(f"elapsed={time.monotonic()-begin:.0f}s RSS_KiB={rss}", flush=True)
                        time.sleep(min(5, soak))
                    print(f"8 DBs, RSS_KiB warm={samples[0]} peak={max(samples)} final={samples[-1]}")
                    print(next(line for line in cli('INFO', 'commandstats').splitlines()
                               if line.startswith('cmdstat_ping:')))
                    for db in databases:
                        if cli("GET", "sample:1", db=db) != str(db):
                            raise RuntimeError("Unexpected write in a different DB")
                if not ready() or cli("GET", "rd:package:check") != "ok":
                    raise RuntimeError("Workspace disconnected or modified the fixture")
                print(f"PASS {executable.name} connected, selected DB 2, scanned and read types")
            finally:
                stop(app)
        finally:
            stop(server)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--soak", type=int, default=0, help="Exercise eight DBs for N seconds (Unix)")
    parser.add_argument("--reconnect", action="store_true", help="Interrupt and verify the private DB 2 session")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--seed", type=Path, help="Create a synthetic macOS or Linux upgrade profile")
    mode.add_argument("--upgrade", type=Path, help="Check the profile created by --seed")
    args = parser.parse_args()
    home = args.seed or args.upgrade
    if home and sys.platform not in ("darwin", "linux"):
        parser.error("An isolated upgrade profile requires macOS or Linux")
    if args.seed:
        args.seed.mkdir()
    if args.soak < 0:
        parser.error("--soak must be nonnegative")
    test(args.binary, home, args.soak, args.reconnect)
    if home:
        data_dir = home / "Library/Application Support" if sys.platform == "darwin" else home
        db = data_dir / "RedisDesk/profiles.sqlite3"
        if not db.is_file():
            raise RuntimeError("No isolated profile database")
        with sqlite3.connect(db) as connection:
            if args.seed:
                connection.execute("INSERT INTO preferences VALUES ('rd-upgrade-check', 'preserved')")
            elif connection.execute("SELECT value FROM preferences WHERE name='rd-upgrade-check'").fetchone() != ("preserved",):
                raise RuntimeError("Existing preference was lost during upgrade")
            if connection.execute("PRAGMA integrity_check").fetchone() != ("ok",):
                raise RuntimeError("Corrupt profile database")
