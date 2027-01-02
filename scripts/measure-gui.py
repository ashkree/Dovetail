#!/usr/bin/env python3
"""Measures the window's memory and processor use, on the real core and a chat of 2,000 messages.

    cargo build --release -p dovetail -p dovetail-gui     # after `npm run build` in its ui/
    scripts/measure-gui.py [--driver] [--messages N] [--shot FOLDER] [--app FOLDER]

It costs nothing and touches nothing of yours: every folder is a scratch one, and a stand-in plays
`claude`. The window runs in a virtual display (Xvfb, xdotool), which has no graphics card, so
`--driver` shows what the driver costs in memory, not how a real screen feels.
Run one at a time, and with no other WebKitGTK window open: they would share libraries.

Memory is PSS (shared libraries split between the processes that use them), summed over the window
with its core and the web engine's processes. Sessions are not counted. Linux only.
"""
import argparse, json, os, pathlib, shutil, signal, socket, sqlite3, subprocess, sys, tempfile, threading, time

REPO = pathlib.Path(__file__).resolve().parent.parent

# Sessions run in systemd units named after the project, so the name must be nobody else's.
PROJECT = f"measure-{os.getpid()}"

# Plays `claude`: answers the coordinator; a worker writes its to-do list, reads a file and never
# finishes, so its row keeps moving.
CLAUDE = r'''#!/usr/bin/env python3
import json, os, pathlib, subprocess, sys
if "--version" in sys.argv:
    print("2.1.300 (Claude Code)"); sys.exit()
args = sys.argv
sid = next((args[i + 1] for i, a in enumerate(args) if a in ("--session-id", "--resume")), "x")
lines = [json.loads(line) for line in open("@FIXTURE@")]
lines = [line["msg"] for line in lines if line["dir"] == "out"]
worker = "--worktree" in args
if worker:
    # As Claude Code does: the hook makes the worktree and prints its folder.
    name = args[args.index("--worktree") + 1]
    made = subprocess.run(["@DOVETAIL@", "hook", "worktree-create"], input=json.dumps({"name": name, "cwd": os.getcwd()}), capture_output=True, text=True)
    os.chdir(made.stdout.strip().splitlines()[-1])
def put(msg): print(json.dumps(msg), flush=True)
for raw in sys.stdin:
    msg = json.loads(raw)
    if msg.get("type") == "control_request":
        put({"type": "control_response", "response": {"subtype": "success", "request_id": msg["request_id"], "response": {}}})
    if msg.get("type") != "user":
        continue
    for line in lines:
        if line.get("subtype") == "session_title_changed" or (worker and line["type"] == "result"):
            continue
        line = json.loads(json.dumps(line))
        line["session_id"] = sid
        if "cwd" in line:
            line["cwd"] = os.getcwd()
        if worker and line["type"] == "assistant":
            folder = pathlib.Path.home() / ".claude/tasks" / os.environ.get("CLAUDE_CODE_TASK_LIST_ID", sid)
            folder.mkdir(parents=True, exist_ok=True)
            for n, status in enumerate(["completed", "completed", "in_progress", "pending", "pending"], 1):
                (folder / f"{n}.json").write_text(json.dumps({"id": str(n), "subject": f"Step {n}", "status": status}))
            line["message"]["content"] = [{"type": "tool_use", "id": "toolu_1", "name": "Read", "input": {"file_path": "src/main.rs"}}]
        put(line)
'''

ANSWER = """Message {n}: the parser now keeps the **last good state**, so a half-written line no longer clears the view.

- `state.rs` folds every event in order, and asks once when one is missing
- the window shows what it had until the *fresh* state is here

```rust
fn receive(&mut self, msg: ServerMsg) -> Received {{
    match msg {{
        ServerMsg::Snapshot(snap) => self.replace(snap),
        ServerMsg::Event {{ seq, event }} => self.fold(seq, event), // {n}
    }}
}}
```

| Case | Before | Now |
|---|---|---|
| Missed event | stale view | asks again |
| Closed socket | hangs | joins again |

See [the notes](https://example.com/{n}) for the rest. """ + "It holds for long chats as well, because only the rows near the screen are ever sent. " * 3


def tree(root):
    parents = {}
    for p in pathlib.Path("/proc").glob("[0-9]*"):
        try:
            stat = (p / "stat").read_text()
            parents[int(p.name)] = int(stat[stat.rindex(")") + 2:].split()[1])
        except OSError:
            pass
    found = [root]
    for pid in found:
        found += [child for child, parent in parents.items() if parent == pid]
    return found


def parts(root):
    """The window and the web engine's processes: pid and name. Sessions and their tools are left out."""
    for pid in tree(root):
        try:
            name = pathlib.Path(f"/proc/{pid}/comm").read_text().strip()
        except OSError:
            continue
        if pid == root or name.startswith(("WebKit", "bwrap", "xdg-dbus-proxy")):
            yield pid, name


def memory(root):
    """PSS in MB by process name."""
    out = {}
    for pid, name in parts(root):
        try:
            rollup = pathlib.Path(f"/proc/{pid}/smaps_rollup").read_text()
        except OSError:
            continue
        pss = next(int(line.split()[1]) for line in rollup.splitlines() if line.startswith("Pss:"))
        out[name] = out.get(name, 0) + pss / 1024
    return out


def cpu(root):
    """Processor seconds used so far, by process name."""
    out = {}
    for pid, name in parts(root):
        try:
            stat = pathlib.Path(f"/proc/{pid}/stat").read_text()
        except OSError:
            continue
        ticks = sum(int(t) for t in stat[stat.rindex(")") + 2:].split()[11:13])
        out[name] = out.get(name, 0) + ticks / os.sysconf("SC_CLK_TCK")
    return out


class Screen:
    """One more screen on the window's core, to give it commands."""

    def __init__(self, path, build):
        deadline = time.time() + 20
        while True:
            try:
                self.sock = socket.socket(socket.AF_UNIX)
                self.sock.connect(str(path))
                break
            except OSError:
                if time.time() > deadline:
                    sys.exit(f"no core on {path}")
                time.sleep(0.2)
        self.send({"id": 1, "body": {"kind": "attach", "build": build}})
        threading.Thread(target=self.read, daemon=True).start()

    def send(self, value):
        self.sock.sendall((json.dumps(value) + "\n").encode())

    def read(self):
        for line in self.sock.makefile():
            if "command_failed" in line:
                print("the core says:", line.strip()[:400], file=sys.stderr)


class Trial:
    def __init__(self, args):
        self.args = args
        self.root = pathlib.Path(tempfile.mkdtemp(prefix="dvgui."))
        self.app = None
        for name in ("home", "data", "config/roles", "state", "run", PROJECT):
            (self.root / name).mkdir(parents=True)
        for role in (REPO / "config/roles").glob("*.md"):
            shutil.copy(role, self.root / "config/roles")
        claude = self.root / "claude"
        claude.write_text(CLAUDE.replace("@FIXTURE@", str(REPO / "crates/dovetail-driver/tests/fixtures/plain_turn.ndjson")).replace("@DOVETAIL@", str(args.app / "dovetail")))
        claude.chmod(0o755)
        driver = "true" if args.driver else "false"
        (self.root / "config/config.toml").write_text(f'claude = "{claude}"\n[window]\ngraphics_driver = {driver}\n')
        git = ["git", "-C", self.root / PROJECT, "-c", "user.name=t", "-c", "user.email=t@example.invalid"]
        subprocess.run([*git, "init", "-q"], check=True)
        subprocess.run([*git, "commit", "-q", "--allow-empty", "-m", "start"], check=True)
        self.display = f":{os.getpid() % 5000 + 100}"
        self.server = subprocess.Popen(["Xvfb", self.display, "-screen", "0", "1440x900x24"], stderr=subprocess.DEVNULL)
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("DOVETAIL_") and k != "WAYLAND_DISPLAY"}
        self.env |= {"DISPLAY": self.display, "GDK_BACKEND": "x11", "HOME": str(self.root / "home"),
                     "XDG_DATA_HOME": str(self.root / "home/share"), "XDG_CACHE_HOME": str(self.root / "home/cache"),
                     "SHELL": "/bin/false"}
        for name in ("data", "config", "state"):
            self.env[f"DOVETAIL_{name.upper()}_DIR"] = str(self.root / name)
        self.env["DOVETAIL_RUNTIME_DIR"] = str(self.root / "run")
        version = subprocess.run([args.app / "dovetail", "--version"], capture_output=True, text=True, check=True).stdout
        self.build = version.split("(build ")[1].split(")")[0]
        time.sleep(1)

    def start(self, *target):
        log = (self.root / "window.out").open("a")
        self.app = subprocess.Popen([self.args.app / "dovetail-gui", *target], env=self.env, stdin=subprocess.DEVNULL, stdout=log, stderr=log)

    def stop(self):
        """Ends the window the way its core gets time to stop."""
        if self.app and self.app.poll() is None:
            self.app.terminate()
            self.app.wait()
        time.sleep(1)

    def page(self, key, seconds):
        """Goes through the chat a page at a time, about as fast as the page follows."""
        subprocess.run(["xdotool", "key", "--repeat", str(int(seconds / 0.15)), "--delay", "150", key], env=self.env, check=True)

    def shot(self, name):
        if self.args.shot:
            from PIL import ImageGrab  # only for --shot
            ImageGrab.grab(xdisplay=self.display).save(self.args.shot / f"{name}.png")

    def report(self, name):
        used = memory(self.app.pid)
        detail = ", ".join(f"{n} {v:.0f}" for n, v in sorted(used.items(), key=lambda x: -x[1]))
        print(f"{name:34} {sum(used.values()):4.0f} MB  ({detail})", flush=True)

    def busy(self, name, seconds):
        before = cpu(self.app.pid)
        time.sleep(seconds)
        after = cpu(self.app.pid)
        used = {n: (after[n] - before.get(n, 0)) / seconds * 100 for n in after}
        detail = ", ".join(f"{n} {v:.1f}" for n, v in sorted(used.items(), key=lambda x: -x[1]))
        print(f"{name:34} {sum(used.values()):4.1f} % of one processor core  ({detail})", flush=True)

    def run(self):
        # Home registers the project, one start makes its database, then the messages go in.
        self.start()
        homes = lambda: list((self.root / "run").glob("home-*.sock"))
        while not homes():
            time.sleep(0.2)
        screen = Screen(homes()[0], self.build)
        screen.send({"project": {"register": {"path": str(self.root / PROJECT)}}})
        time.sleep(2)
        self.stop()
        self.start(PROJECT)
        Screen(self.root / f"run/{PROJECT}.sock", self.build)
        time.sleep(2)
        self.stop()
        with sqlite3.connect(self.root / f"data/projects/{PROJECT}/state.db") as db:
            for n in range(1, self.args.messages + 1):
                kind, text = ("user", f"Message {n}: what changed in the parser?") if n % 2 else ("assistant", ANSWER.format(n=n))
                db.execute("INSERT INTO conversation_entries (agent_id, turn, at_ms, kind, text) VALUES ('coordinator', ?, ?, ?, ?)", (n // 2, 1793523600000 + n * 1000, kind, text))

        self.start(PROJECT)
        screen = Screen(self.root / f"run/{PROJECT}.sock", self.build)
        peak, done = [0.0], threading.Event()

        def watch():
            while not done.wait(0.5):
                peak[0] = max(peak[0], sum(memory(self.app.pid).values()))

        threading.Thread(target=watch, daemon=True).start()
        time.sleep(8)
        self.shot("open")
        self.report("chat open")
        self.busy("nothing happens", 20)
        subprocess.run(["xdotool", "mousemove", "700", "300", "click", "1"], env=self.env, check=True)
        for key, name in (("Page_Up", "top"), ("Page_Down", "bottom")):
            used, began = sum(cpu(self.app.pid).values()), time.time()
            self.page(key, self.args.messages * 0.115)
            took = time.time() - began
            print(f"{'scrolling to the ' + name:34} {(sum(cpu(self.app.pid).values()) - used) / took * 100:4.1f} % of one processor core, {took:.0f} s")
            self.shot(name)
            self.report("right after it")
        time.sleep(30)
        self.report("30 s later")
        for name in ("parser", "window", "notes"):
            screen.send({"area": {"start_helper": {"task": None, "repo": None, "name": name, "brief": f"Work on the {name}."}}})
        time.sleep(25)
        self.shot("workers")
        self.report("three workers moving")
        self.busy("three workers moving", 20)
        done.set()
        print(f"{'most at any moment':34} {peak[0]:4.0f} MB")

    def close(self):
        self.stop()
        self.server.terminate()
        self.server.wait()
        if self.args.keep:
            print(f"kept {self.root}")
        else:
            shutil.rmtree(self.root, ignore_errors=True)


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument("--driver", action="store_true", help="with the graphics driver")
    args.add_argument("--messages", type=int, default=2000)
    args.add_argument("--shot", type=pathlib.Path, help="save pictures into this folder")
    args.add_argument("--app", type=pathlib.Path, default=REPO / "target/release", help="where both programs are")
    args.add_argument("--keep", action="store_true", help="keep the scratch folder")
    trial = Trial(args.parse_args())
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("stopped"))
    try:
        trial.run()
    finally:
        trial.close()


main()
