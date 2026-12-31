"""Isolated local integration fixtures. No user Redis, ssh config or credential store is used."""
import getpass, json, os, random, socket, subprocess as sp, sys, tempfile, time
from contextlib import ExitStack
from pathlib import Path

def free_port():
    for _ in range(100):
        p = random.randrange(17000, 29000)
        try:
            with ExitStack() as stack:
                for i in (0, 1, 2, 3, 10000, 10001, 10002, 10003):
                    stack.enter_context(socket.socket()).bind(("127.0.0.1", p+i))
            return p
        except OSError:
            continue
    raise RuntimeError("No free port range")

def fixture(case, binary):
    port = free_port()
    with tempfile.TemporaryDirectory(prefix="redis-desk-") as tmp, ExitStack() as stack:
        root = Path(tmp)
        def run(*args, **kw):
            return sp.run(list(map(str,args)), check=True, cwd=root, stdout=sp.PIPE, **kw).stdout
        def start(*args):
            proc = sp.Popen(list(map(str,args)),cwd=root, stdout=sp.DEVNULL)
            def stop():
                proc.terminate()
                try: proc.wait(4)
                except sp.TimeoutExpired:
                    proc.kill()
                    proc.wait()
            stack.callback(stop)
            return proc
        def ready(proc, n):
            for _ in range(100):
                if proc.poll() is not None: raise RuntimeError(f"process exited {proc.returncode}")
                try:
                    with socket.create_connection(("127.0.0.1",port+n),timeout=.2): return
                except OSError: time.sleep(.05)
            raise RuntimeError("start timeout")
        def redis(n,*extra):
            p = start("redis-server","--port",port+n,"--bind","127.0.0.1","--save","","--appendonly","no","--dbfilename",f"db-{n}.rdb",*extra)
            ready(p,n)
        if case=="cluster":
            for n in range(3):
                redis(n,"--cluster-enabled","yes","--cluster-config-file",f"nodes-{n}.conf","--cluster-announce-ip","127.0.0.1")
            run("redis-cli","--cluster","create",*[f"127.0.0.1:{port+n}" for n in range(3)],"--cluster-yes",timeout=35)
            time.sleep(2)
        elif case=="failover":
            for n in range(4):
                redis(n, "--cluster-enabled", "yes", "--cluster-config-file", f"nodes-{n}.conf",
                      "--cluster-announce-ip", "127.0.0.1", "--cluster-node-timeout", 3000,
                      "--repl-diskless-sync-delay", 0)
            run("redis-cli", "--cluster", "create", *[f"127.0.0.1:{port+n}" for n in range(3)],
                "--cluster-yes", timeout=35)

            def cli(n, *args):
                return run("redis-cli", "-e", "-p", port+n, "--raw", *args).decode().strip()

            def until(condition):
                for _ in range(150):
                    if condition():
                        return
                    time.sleep(.1)
                raise RuntimeError("Cluster did not converge")

            primary = cli(0, "CLUSTER", "MYID")
            cli(3, "CLUSTER", "MEET", "127.0.0.1", port)
            until(lambda: primary in cli(3, "CLUSTER", "NODES"))
            cli(3, "CLUSTER", "REPLICATE", primary)
            replica = cli(3, "CLUSTER", "MYID")
            # Redis 7 can finish replication before the primary knows that
            # this node is its replica. It then ignores the failover request.
            def ready_for_failover(n):
                nodes = cli(n, "CLUSTER", "NODES").splitlines()
                return ("cluster_state:ok" in cli(n, "CLUSTER", "INFO")
                        and any(row[0] == replica and row[3] == primary
                                and row[7] == "connected" for row in map(str.split, nodes)))

            until(lambda: "master_link_status:up" in cli(3, "INFO", "replication")
                  and all(ready_for_failover(n) for n in range(4)))
        elif case=="sentinel":
            redis(0,"--repl-diskless-sync-delay","0")
            redis(1,"--replicaof","127.0.0.1",port)
            (root/"sentinel.conf").write_text(f"bind 127.0.0.1\nport {port+2}\ndir {tmp}\nsentinel monitor orders 127.0.0.1 {port} 1\nsentinel down-after-milliseconds orders 1000\n")
            ready(start("redis-server","sentinel.conf","--sentinel"),2)
            for _ in range(150):
                if b"slave0" in run("redis-cli","-p",port,"INFO","replication") and b"127.0.0.1" in run("redis-cli","-p",port+2,"SENTINEL","replicas","orders"): break
                time.sleep(.1)
            time.sleep(1)
        elif case=="json":
            redis(0,"--loadmodule",os.environ["REDIS_JSON_MODULE"])
        elif case=="tls":
            run("openssl","req","-x509","-newkey","rsa:2048","-nodes","-keyout","ca.key","-out","ca.crt","-days","1","-subj","/CN=Test CA",stderr=sp.DEVNULL)
            for name in ("server","client"):
                run("openssl","req","-newkey","rsa:2048","-nodes","-keyout",name+".key","-out",name+".csr","-subj","/CN="+name,stderr=sp.DEVNULL)
                (root/"ext").write_text("subjectAltName=IP:127.0.0.1\nextendedKeyUsage="+name+"Auth\n")
                run("openssl","x509","-req","-in",name+".csr","-CA","ca.crt","-CAkey","ca.key","-CAcreateserial","-extfile","ext","-out",name+".crt","-days","1")
            redis(0,"--port","0","--tls-port",port,"--tls-cert-file","server.crt","--tls-key-file","server.key","--tls-ca-cert-file","ca.crt","--tls-auth-clients","yes")
        elif case=="ssh":
            redis(0)
            for name in ("user","host"):
                run("ssh-keygen","-q","-t","ed25519","-N","","-f",name)
            (root/".ssh").mkdir(mode=0o700)
            (root/".ssh"/"known_hosts").write_text(f"[127.0.0.1]:{port+1} "+(root/"host.pub").read_text())
            (root/"sshd_config").write_text(f"""Port {port+1}
ListenAddress 127.0.0.1
HostKey {tmp}/host
PidFile {tmp}/sshd.pid
AuthorizedKeysFile {tmp}/user.pub
PasswordAuthentication no
KbdInteractiveAuthentication no
AllowUsers {getpass.getuser()}
AllowTcpForwarding local
PermitOpen 127.0.0.1:{port}
MaxSessions 0
""")
            ready(start("/usr/sbin/sshd","-e","-D","-f",root/"sshd_config"),1)
        else:
            raise ValueError(case)
        sp.run([binary,"--ignored","--nocapture"],env={**os.environ,"HOME":tmp,"DESK_FIXTURE":tmp,"DESK_PORT":str(port),"DESK_CASE":case,"DESK_USER":getpass.getuser()},check=True,timeout=55,cwd=tmp)

if __name__=="__main__":
    binary = os.environ.get("DESK_TEST_BINARY")
    if not binary:
        out=sp.check_output(["cargo","test","--locked","--workspace","--test","network","--no-run","--message-format=json"])
        binary=next(x["executable"] for x in map(json.loads,out.splitlines()) if x.get("executable") and x["target"]["name"]=="network")
    for case in sys.argv[1:] or ["cluster","failover","sentinel","tls"]:
        print("Testing",case,flush=True)
        fixture(case,binary)
