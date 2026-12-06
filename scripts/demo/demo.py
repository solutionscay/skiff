#!/usr/bin/env python3
"""Runs the simulated Skiff demo. See README.md beside this file.

Three private Hosts (skiffd + skiff-host each, on their own socket and state),
reached by the dev app over ssh to a private sshd on 127.0.0.1. The agents are
fakes (bin/claude) that play scenario.py. Nothing touches the live daemon,
~/.config/skiff, ~/skiff-agent or the person's Hosts list.
"""
import argparse
import fcntl
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time

HERE = os.path.dirname(os.path.realpath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)
import scenario  # noqa: E402

HOSTS = ["nimbus", "granite", "lantern"]
PORTS = {"nimbus": 2231, "granite": 2232, "lantern": 2233}
DEV_PORT = 1451
UID = os.getuid()
RUN = f"/tmp/skiff-demo-{UID}"
# The run lock: outside RUN, so a stale RUN can go while it is held.
LOCK = f"/tmp/skiff-demo-{UID}.lock"
KEEP = os.path.join(os.environ.get("XDG_STATE_HOME") or os.path.expanduser("~/.local/state"), "skiff-demo")
MARK = "skiff-demo"
lock_fd = None  # held for the life of the run: see fresh_run_dir()


def host_id(host):
    """The app's id for a demo Host. The app makes ids "h_<destination>" or
    "h_<hex>", so this one cannot be a real Host's, nor its forward folder."""
    return f"demo_{host}"

procs = []  # (name, Popen)
PYTHON = None  # macOS: see demo_python()
WORK = 1.0  # --work: how many times longer a worker's steps take
stopping = threading.Event()


def log(msg):
    try:
        print(f"[demo {time.strftime('%H:%M:%S')}] {msg}", flush=True)
    except OSError:
        pass


def sh(cmd, env=None, check=True, timeout=60, **kw):
    try:
        p = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=timeout, **kw)
    except subprocess.TimeoutExpired:
        if check:
            raise SystemExit(f"{' '.join(cmd)} took over {timeout} s")
        return subprocess.CompletedProcess(cmd, 124, "", "timed out")
    if check and p.returncode != 0:
        raise SystemExit(f"{' '.join(cmd)} failed ({p.returncode}): {p.stderr.strip() or p.stdout.strip()}")
    return p


def target_dir():
    return os.path.abspath(os.environ.get("CARGO_TARGET_DIR") or os.path.join(REPO, "target"))


def bins():
    return os.path.join(target_dir(), "debug")


def sock(host):
    return f"{RUN}/{host}/skiff/skiffd.sock"


def demo_python():
    """macOS: a python whose process name starts with "python", for the fake
    agents (see bin/claude). The system one runs as "Python"."""
    if sys.platform != "darwin":
        return None
    if os.environ.get("SKIFF_DEMO_PYTHON"):
        return os.environ["SKIFF_DEMO_PYTHON"]
    if shutil.which("uv"):
        p = sh(["uv", "python", "find", ">=3.9"], check=False).stdout.strip()
        if p and "Python.framework" not in os.path.realpath(p) and "Python3.framework" not in os.path.realpath(p):
            return p
    raise SystemExit("On macOS the fake agents need a python that is not a framework build: install one with `uv python install`, or set SKIFF_DEMO_PYTHON.")


def host_env(host, speed):
    env = dict(os.environ)
    env.update({
        "SKIFF_SOCKET": sock(host),
        "SKIFF_SHELL_ENV": "0",
        "SKIFF_DEMO_HOST": host,
        "SKIFF_DEMO_SPEED": str(speed),
        "SKIFF_DEMO_WORK": str(WORK),
        "SKIFF_DEMO_SRC": f"{RUN}/{host}/src",
        "PATH": f"{HERE}/bin:{bins()}:/usr/local/bin:/usr/bin:/bin",
        "SHELL": "/bin/bash",
    })
    if PYTHON:
        env["SKIFF_DEMO_PYTHON"] = PYTHON
    for k in ("SKIFF_CONFIG", "SKIFF_STATE", "SKIFF_LEDGER", "SKIFF_REAL_STATE", "SKIFF_SESSION", "SKIFF_DAEMON"):
        env.pop(k, None)
    return env


def skiff(host, *args, speed=1, check=True):
    return sh([f"{bins()}/skiff", *args], env=host_env(host, speed), check=check)


def request(host, req):
    """One request to a Host's skiffd on its socket; the reply."""
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(5)
    s.connect(sock(host))
    f = s.makefile("rw")
    f.write(json.dumps({"id": 1, **req}) + "\n")
    f.flush()
    while True:
        line = f.readline()
        if not line:
            return None
        msg = json.loads(line)
        if msg.get("id") == 1:
            s.close()
            return msg


def sessions(host):
    try:
        r = request(host, {"cmd": "list_sessions"})
        return (r or {}).get("sessions", [])
    except OSError:
        return []


# ---- setup ---------------------------------------------------------------

def build():
    log("building skiffd, skiff and skiff-host")
    env = dict(os.environ, CARGO_BUILD_JOBS="8")
    p = subprocess.run(["cargo", "build", "-q", "-p", "skiffd", "-p", "skiff-cli", "-p", "skiff-host"], cwd=REPO, env=env)
    if p.returncode != 0:
        raise SystemExit("cargo build failed")


def fresh_run_dir():
    """Takes the run lock, then clears what a run that ended left. The lock
    is the kernel's: it goes with the process, so a crashed run leaves none."""
    global lock_fd
    fd = os.open(LOCK, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        pid = os.read(fd, 32).decode(errors="replace").strip() or "?"
        os.close(fd)
        raise SystemExit(f"A demo runs already (pid {pid}). Stop it first.")
    os.ftruncate(fd, 0)
    os.write(fd, str(os.getpid()).encode())
    lock_fd = fd
    if os.path.exists(RUN):
        stop_leftovers()
        shutil.rmtree(RUN, ignore_errors=True)
    os.makedirs(RUN, mode=0o700)


def git(cwd, *args):
    sh(["git", "-C", cwd, "-c", "user.name=Demo", "-c", "user.email=demo@example.invalid", *args])


PROJECT_FILES = {
    "ledger-api": ["src/routes/invoices.ts", "src/db/invoices.ts", "tests/invoices.test.ts", "package.json"],
    "billing-web": ["src/pages/Invoices.tsx", "src/api/invoices.ts", "package.json"],
    "kestrel-mobile": ["app/src/auth/SessionManager.kt", "app/src/auth/TokenRefresher.kt", "build.gradle.kts"],
    "kestrel-api": ["db/schema.sql", "migrations/0041_add_currency.sql", "Makefile"],
    "usage-pipeline": ["jobs/aggregate_usage.py", "jobs/compare.py", "pyproject.toml"],
    "docs-site": ["reports/q2-usage.md", "components/UsageChart.astro", "package.json"],
}


def make_host(host):
    base = f"{RUN}/{host}"
    os.makedirs(f"{base}/skiff", mode=0o700)
    os.makedirs(f"{base}/home", mode=0o700)
    for proj, *_ in scenario.HOSTS[host]["handoffs"]:
        src = f"{base}/src/{proj}"
        os.makedirs(src)
        git(src, "init", "-q", "-b", "main")
        with open(f"{src}/README.md", "w") as f:
            f.write(f"# {proj}\n")
        for rel in PROJECT_FILES.get(proj, []):
            os.makedirs(os.path.dirname(f"{src}/{rel}") or src, exist_ok=True)
            with open(f"{src}/{rel}", "w") as f:
                f.write(f"// {rel}\n")
        git(src, "add", "-A")
        git(src, "commit", "-qm", "Initial commit")


# `projects add` gives each project a theme of its own, some of them light.
# The demo drops them: every project takes the app theme, so all screens
# share one look.
def app_theme_only(path):
    lines = [l for l in open(path).read().splitlines() if not l.startswith("theme = ")]
    with open(path, "w") as f:
        f.write("\n".join(lines) + "\n")


def start_host(host, speed):
    env = host_env(host, speed)
    base = f"{RUN}/{host}"
    out = open(f"{base}/skiffd.out", "w")
    p = subprocess.Popen([f"{bins()}/skiffd"], env=env, cwd=base, stdout=out, stderr=out, start_new_session=True)
    procs.append((f"skiffd {host}", p))
    for _ in range(100):
        if os.path.exists(sock(host)):
            break
        time.sleep(0.1)
    else:
        raise SystemExit(f"skiffd for {host} did not start: see {base}/skiffd.out")
    hout = open(f"{base}/skiff-host.out", "w")
    p = subprocess.Popen([f"{bins()}/skiff-host", "--session-socket", sock(host)], env=env, cwd=base, stdout=hout, stderr=hout, start_new_session=True)
    procs.append((f"skiff-host {host}", p))
    for proj, *_ in scenario.HOSTS[host]["handoffs"]:
        skiff(host, "projects", "add", f"{base}/src/{proj}")
    app_theme_only(f"{base}/skiff/skiffd.state/config/projects.toml")
    admiral = skiff(host, "skipper", "--no-attach", speed=speed).stdout.strip().split()[-1]
    log(f"{host}: skiffd and skiff-host on {sock(host)}, Admiral {admiral}")
    return admiral


# ---- ssh -----------------------------------------------------------------

def host_key():
    os.makedirs(KEEP, mode=0o700, exist_ok=True)
    key = f"{KEEP}/ssh_host_ed25519_key"
    if not os.path.exists(key):
        sh(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", MARK, "-f", key])
    return key


def known_hosts_lines(key):
    pub = " ".join(open(key + ".pub").read().split()[:2])
    names = ",".join(f"[127.0.0.1]:{PORTS[h]}" for h in HOSTS)
    return f"{names} {pub} {MARK}\n"


def trust(key):
    """The three demo Hosts in ~/.ssh/known_hosts: the app's ssh checks it."""
    path = os.path.expanduser("~/.ssh/known_hosts")
    line = known_hosts_lines(key)
    have = open(path).read() if os.path.exists(path) else ""
    if line in have:
        return
    lines = [l for l in have.splitlines(True) if not l.rstrip().endswith(" " + MARK)]
    if lines and not lines[-1].endswith("\n"):
        lines[-1] += "\n"
    os.makedirs(os.path.dirname(path), mode=0o700, exist_ok=True)
    write_whole(path, lines + [line])
    log(f"added the demo host key for 127.0.0.1 ports {', '.join(str(PORTS[h]) for h in HOSTS)} to {path} (remove: run.sh --forget)")


def write_whole(path, lines):
    """Writes `path` in one step: a temp file beside it, then a rename over
    it, so a reader or an interrupt never sees it half written. A line ssh
    adds between the read and the rename is still lost; the window is the
    write of a few lines. The file keeps its mode."""
    tmp = f"{path}.skiff-demo-{os.getpid()}"
    mode = os.stat(path).st_mode & 0o777 if os.path.exists(path) else 0o600
    try:
        with open(os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL, mode), "w") as f:
            f.writelines(lines)
            f.flush()
            os.fsync(f.fileno())
        os.replace(tmp, path)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def forget():
    path = os.path.expanduser("~/.ssh/known_hosts")
    if os.path.exists(path):
        lines = open(path).readlines()
        keep = [l for l in lines if not l.rstrip().endswith(" " + MARK)]
        write_whole(path, keep)
        print(f"removed {len(lines) - len(keep)} demo line(s) from {path}")
    shutil.rmtree(KEEP, ignore_errors=True)
    print(f"removed {KEEP}")


def start_sshd(key):
    d = f"{RUN}/ssh"
    os.makedirs(f"{d}/bin", mode=0o700)
    keys = sh(["ssh-add", "-L"], check=False).stdout
    for pub in sorted(os.listdir(os.path.expanduser("~/.ssh"))):
        if pub.endswith(".pub"):
            keys += "\n" + open(os.path.expanduser(f"~/.ssh/{pub}")).read()
    keys = "\n".join(sorted({l.strip() for l in keys.splitlines() if l.strip().startswith(("ssh-", "ecdsa-", "sk-"))})) + "\n"
    with open(f"{d}/authorized_keys", "w") as f:
        f.write(keys)
    # The probe over ssh runs `skiff status`: this one reads the Host's own state.
    with open(f"{d}/bin/skiff", "w") as f:
        f.write(f"#!/bin/sh\nXDG_RUNTIME_DIR={os.environ.get('XDG_RUNTIME_DIR', f'/run/user/{UID}')} exec {bins()}/skiff \"$@\"\n")
    os.chmod(f"{d}/bin/skiff", 0o755)
    for host in HOSTS:
        env_sh = f"{d}/{host}-env.sh"
        with open(env_sh, "w") as f:
            f.write(
                "#!/bin/sh\n"
                f"# A login to the demo Host {host}: its runtime folder holds its skiffd socket.\n"
                f"export XDG_RUNTIME_DIR={RUN}/{host} HOME={RUN}/{host}/home PATH={d}/bin:/usr/bin:/bin\n"
                # macOS has no XDG runtime folder: without this, skiff finds the person's own skiffd.
                f"export SKIFF_SOCKET={sock(host)}\n"
                'if [ -n "${SSH_ORIGINAL_COMMAND:-}" ]; then exec /bin/sh -c "$SSH_ORIGINAL_COMMAND"; fi\n'
                "exec /bin/sh -i\n")
        os.chmod(env_sh, 0o755)
        conf = f"{d}/{host}.conf"
        with open(conf, "w") as f:
            f.write(f"""Port {PORTS[host]}
ListenAddress 127.0.0.1
HostKey {key}
PidFile {d}/{host}.pid
AuthorizedKeysFile {d}/authorized_keys
UsePAM no
StrictModes no
PasswordAuthentication no
KbdInteractiveAuthentication no
PubkeyAuthentication yes
AllowTcpForwarding yes
AllowStreamLocalForwarding yes
StreamLocalBindUnlink yes
ForceCommand {env_sh}
""")
        out = open(f"{d}/{host}.log", "w")
        p = subprocess.Popen(["/usr/sbin/sshd", "-D", "-e", "-f", conf], stdout=out, stderr=out, start_new_session=True)
        procs.append((f"sshd {host}", p))
    time.sleep(0.5)
    for host in HOSTS:
        p = sh(["ssh", "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=yes", "-p", str(PORTS[host]), "127.0.0.1", "test -S $XDG_RUNTIME_DIR/skiff/skiffd.sock && echo ok"], check=False)
        if p.stdout.strip() != "ok":
            raise SystemExit(f"ssh to the demo Host {host} failed: {p.stderr.strip()} (see {d}/{host}.log)")
    log("ssh to 127.0.0.1 ports 2231-2233 reaches the three Hosts")


# ---- the app ---------------------------------------------------------------

def app_state():
    return f"{RUN}/app/skiff/skiffd.state"


def write_hosts():
    os.makedirs(f"{RUN}/app/skiff", mode=0o700)
    os.makedirs(f"{app_state()}/config", exist_ok=True)
    with open(f"{app_state()}/config/hosts.toml", "w") as f:
        f.write(f'selected = "{host_id(HOSTS[0])}"\n')
        for host in HOSTS:
            f.write(f'\n[[host]]\nid = "{host_id(host)}"\nname = "{host}"\ndestination = "127.0.0.1"\nport = {PORTS[host]}\nauto_update = false\n')
    # The app opens with the three Hosts connected, and not this computer.
    with open(f"{app_state()}/config/connected-hosts.json", "w") as f:
        json.dump([host_id(h) for h in HOSTS], f)


def start_app(speed):
    desktop = os.path.join(REPO, "apps", "desktop")
    if not os.path.isdir(os.path.join(desktop, "node_modules")):
        raise SystemExit(f"Run `pnpm install` in {desktop} first.")
    env = dict(os.environ)
    for k in ("SKIFF_STATE", "SKIFF_LEDGER", "SKIFF_REAL_STATE", "SKIFF_SESSION", "SKIFF_DAEMON"):
        env.pop(k, None)
    env.update({
        "SKIFF_SOCKET": f"{RUN}/app/skiff/skiffd.sock",
        "SKIFF_CONFIG": f"{app_state()}/config/projects.toml",
        "SKIFF_SHELL_ENV": "0",
        "SKIFF_DEMO_SPEED": str(speed),
        # This computer's own private Host runs fakes too, never a real agent.
        "PATH": f"{HERE}/bin:{env.get('PATH', '')}",
        "CARGO_BUILD_JOBS": "8",
    })
    if PYTHON:
        env["SKIFF_DEMO_PYTHON"] = PYTHON
    conf = json.dumps({"build": {
        "devUrl": f"http://127.0.0.1:{DEV_PORT}",
        "beforeDevCommand": f"cargo build -p skiffd -p skiff-cli -p skiff-host && pnpm dev --port {DEV_PORT} --strictPort",
    }})
    out = open(f"{RUN}/app.out", "w")
    p = subprocess.Popen(["pnpm", "tauri", "dev", "--config", conf], cwd=desktop, env=env, stdout=out, stderr=out, start_new_session=True)
    procs.append(("app", p))
    log(f"dev app starting (log: {RUN}/app.out)")
    return p


# ---- the timeline ------------------------------------------------------------

def sizer():
    """A session that no client has sized yet (a Skipper a hand-off started)
    gets the app's size for an unmeasured pane, so its screen can show a paste."""
    while not stopping.is_set():
        for host in HOSTS:
            for s in sessions(host):
                if not s.get("cols"):
                    try:
                        request(host, {"cmd": "resize", "session": s["id"], "cols": 120, "rows": 36})
                    except OSError:
                        pass
        stopping.wait(0.5)


def approver(after):
    """For a rehearsal without a person: answers an approval prompt after `after` s."""
    seen = {}
    while not stopping.is_set():
        for host in HOSTS:
            for s in sessions(host):
                ps = s.get("program_status") or {}
                if ps.get("state") == "blocked":
                    t = seen.setdefault(s["id"], time.time())
                    if time.time() - t >= after:
                        log(f"{host}: approving the prompt in {s.get('name') or s['id']}")
                        request(host, {"cmd": "write", "session": s["id"], "data": "MQ==", "origin": "terminal"})  # "1", as a person types it
                        seen.pop(s["id"], None)
                else:
                    seen.pop(s["id"], None)
        stopping.wait(1)


def plan_rows(host):
    p = skiff(host, "ledger", "ls", "--all", "--json", check=False)
    try:
        rows = json.loads(p.stdout or "[]")
    except ValueError:
        return []
    return rows.get("tasks", rows.get("rows", [])) if isinstance(rows, dict) else rows


def finished(host):
    rows = plan_rows(host)
    plans = [r for r in rows if r.get("kind") == "plan"]
    return bool(plans) and all(r.get("reported_at") or r.get("closed_at") for r in plans) and all(
        r.get("state") == "done" for r in rows)


STARTS = {"nimbus": 3, "granite": 20, "lantern": 38}


def parse_starts(text):
    """`granite=0,nimbus=12,lantern=18`: when each Host's command goes out, in s."""
    starts = dict(STARTS)
    for part in text.split(","):
        host, _, secs = part.partition("=")
        if host.strip() not in starts:
            raise SystemExit(f"--starts: no Host {host.strip()!r} (Hosts: {', '.join(HOSTS)})")
        starts[host.strip()] = float(secs)
    return starts


def play(admirals, speed, starts):
    t0 = time.time()
    sent = set()
    waiting_logged = set()
    while not stopping.is_set():
        el = (time.time() - t0) * speed
        for host in HOSTS:
            if host not in sent and el >= starts[host]:
                sent.add(host)
                log(f"{host}: the command goes to Admiral")
                p = skiff(host, "send", admirals[host], scenario.HOSTS[host]["command"], "--enter", check=False)
                if p.returncode != 0:
                    log(f"{host}: send exited {p.returncode}: {p.stderr.strip()}")
            for s in sessions(host):
                ps = s.get("program_status") or {}
                if ps.get("state") == "blocked" and s["id"] not in waiting_logged:
                    waiting_logged.add(s["id"])
                    log(f"{host}: '{s.get('name')}' waits for approval. In the Recorder, click its amber row and press Enter to open the pane, then press Enter (1. Yes).")
        if len(sent) == len(HOSTS) and all(finished(h) for h in HOSTS):
            log(f"scenario finished in {int(time.time() - t0)} s")
            return True
        stopping.wait(1)
    return False


def summary():
    for host in HOSTS:
        print(f"\n== {host}: skiff ledger ls --all")
        print(skiff(host, "ledger", "ls", "--all", check=False).stdout.rstrip())


# ---- cleanup -----------------------------------------------------------------

def demo_pids():
    """Processes that serve a demo socket: watchers, agents, daemons."""
    if not os.path.isdir("/proc"):
        return demo_pids_ps()
    out = []
    for d in os.listdir("/proc"):
        if not d.isdigit() or int(d) in (os.getpid(), os.getppid()):
            continue
        try:
            env = open(f"/proc/{d}/environ", "rb").read()
            cmd = open(f"/proc/{d}/cmdline", "rb").read()
        except OSError:
            continue
        sshd = cmd.startswith((b"/usr/sbin/sshd", b"sshd:")) and f"{RUN}/ssh/".encode() in cmd
        if f"SKIFF_SOCKET={RUN}/".encode() in env or sshd:
            out.append(int(d))
    return out


def demo_pids_ps():
    """demo_pids on macOS, which has no /proc: `ps -E` appends each process's
    environment to its command line (for this account's processes)."""
    out = []
    ps = sh(["ps", "-E", "-ww", "-U", str(UID), "-o", "pid=,command="], check=False).stdout
    for line in ps.splitlines():
        pid, _, cmd = line.strip().partition(" ")
        if not pid.isdigit() or int(pid) in (os.getpid(), os.getppid()):
            continue
        sshd = cmd.startswith(("/usr/sbin/sshd", "sshd:")) and f"{RUN}/ssh/" in cmd
        if f"SKIFF_SOCKET={RUN}/" in cmd or sshd:
            out.append(int(pid))
    return out


def signal_all(pids, sig):
    for p in pids:
        try:
            os.kill(p, sig)
        except OSError:
            pass


def stop_leftovers():
    signal_all(demo_pids(), signal.SIGKILL)


def forward_dirs():
    """The app's ssh forward folders for the demo Hosts (see `forward_dir` in
    skiff-client). Their ids are the demo's own, so the folders are too."""
    out = []
    for host in HOSTS:
        h = 0xcbf29ce484222325
        for b in host_id(host).encode():
            h = ((h ^ b) * 0x100000001b3) & 0xFFFFFFFFFFFFFFFF
        out.append(os.path.join(os.environ.get("TMPDIR", "/tmp"), f"skiff-{UID}-{h & 0xFFFFFFFF:08x}"))
    return out


def cleanup(keep, grace=3.0):
    """Bounded: SIGTERM every demo process, wait at most `grace` s, SIGKILL
    the rest, remove the temp folders. A second signal does not stop it."""
    for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, signal.SIG_IGN)
    stopping.set()
    log("cleaning up")
    groups = [p.pid for _, p in procs if p.poll() is None]
    for g in groups:
        try:
            os.killpg(g, signal.SIGTERM)
        except OSError:
            pass
    signal_all(demo_pids(), signal.SIGTERM)
    end = time.time() + grace
    while time.time() < end and (demo_pids() or any(p.poll() is None for _, p in procs)):
        time.sleep(0.2)
    for g in groups:
        try:
            os.killpg(g, signal.SIGKILL)
        except OSError:
            pass
    stop_leftovers()
    for _, p in procs:
        try:
            p.wait(timeout=1)
        except subprocess.TimeoutExpired:
            pass
    for d in forward_dirs():
        shutil.rmtree(d, ignore_errors=True)
    if keep:
        log(f"kept {RUN} for inspection")
    else:
        shutil.rmtree(RUN, ignore_errors=True)
        log(f"removed {RUN}")


def interrupted(*_):
    raise KeyboardInterrupt


def logins(host):
    try:
        return open(f"{RUN}/ssh/{host}.log").read().count("Accepted publickey")
    except OSError:
        return 0


def wait_for_app(app, before, limit=900):
    """Until the app has logged in to each Host over ssh (bounded). The first
    run builds the app, which takes some minutes."""
    log("waiting for the app to start and reach the three Hosts")
    end = time.time() + limit
    while time.time() < end:
        if app.poll() is not None:
            raise SystemExit(f"the app exited: see {RUN}/app.out")
        if all(logins(h) > before[h] for h in HOSTS):
            log("the app reaches nimbus, granite and lantern")
            return
        time.sleep(1)
    raise SystemExit(f"the app did not reach the Hosts in {limit} s: see {RUN}/app.out")


def main():
    ap = argparse.ArgumentParser(description="Simulated Skiff demo: three Hosts, fake agents, a scripted run.")
    ap.add_argument("--speed", type=float, default=1.0, help="2 plays twice as fast, 0.5 half as fast (default 1)")
    ap.add_argument("--headless", action="store_true", help="no app: run the scenario on the Hosts only")
    ap.add_argument("--go", action="store_true", help="start the scenario at once, not on Enter")
    ap.add_argument("--auto-approve", type=float, metavar="SECS", help="answer the approval prompt after SECS (a rehearsal with no person)")
    ap.add_argument("--exit-when-done", action="store_true", help="clean up and exit when the scenario ends")
    ap.add_argument("--lead-in", type=float, default=5, metavar="SECS", help="with --go: seconds between the Hosts being up and the first command (default 5)")
    ap.add_argument("--starts", metavar="HOST=SECS,...", help="when each Host's command goes out (default nimbus=3,granite=20,lantern=38)")
    ap.add_argument("--work", type=float, default=1.0, metavar="N", help="workers' steps take N times longer: 14 gives a run of about 16 minutes (default 1)")
    ap.add_argument("--keep", action="store_true", help=f"keep {RUN} after exit, for inspection")
    ap.add_argument("--no-build", action="store_true", help="skip cargo build")
    ap.add_argument("--forget", action="store_true", help="remove the demo host key from ~/.ssh/known_hosts and exit")
    a = ap.parse_args()
    if a.forget:
        forget()
        return
    if a.speed <= 0:
        raise SystemExit("--speed must be above 0")
    if a.work <= 0:
        raise SystemExit("--work must be above 0")
    global PYTHON, WORK
    PYTHON = demo_python()
    WORK = a.work
    for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, interrupted)
    if not a.no_build:
        try:
            build()
        except KeyboardInterrupt:
            return
    fresh_run_dir()
    code = 0
    try:
        admirals = {}
        for host in HOSTS:
            make_host(host)
            admirals[host] = start_host(host, a.speed)
        threading.Thread(target=sizer, daemon=True).start()
        if a.auto_approve is not None:
            threading.Thread(target=approver, args=(a.auto_approve,), daemon=True).start()
        app = None
        if not a.headless:
            key = host_key()
            trust(key)
            start_sshd(key)
            before = {h: logins(h) for h in HOSTS}
            write_hosts()
            app = start_app(a.speed)
            wait_for_app(app, before)
        if not a.go and sys.stdin.isatty():
            input("[demo] Ready. In the app: Mission control (Ctrl+Shift+A), Recorder, = until the window reads 5m. Start recording, then press Enter here. ")
        else:
            log(f"lead-in: the first command goes out in {a.lead_in:g} s")
            time.sleep(a.lead_in)
        log("scenario starts")
        done = play(admirals, a.speed, parse_starts(a.starts) if a.starts else STARTS)
        if done:
            summary()
        if not a.exit_when_done:
            log("the app stays up. Press Ctrl+C here to stop and clean up.")
            while app is None or app.poll() is None:
                time.sleep(1)
            log("the app exited")
    except SystemExit as e:
        if e.code not in (None, 0):
            log(str(e.code))
            code = e.code if isinstance(e.code, int) else 1
    except KeyboardInterrupt:
        print()
    finally:
        cleanup(a.keep)
    if code:
        sys.exit(code)


if __name__ == "__main__":
    main()
