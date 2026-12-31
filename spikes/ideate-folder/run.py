#!/usr/bin/env python3
"""Spike: where a session that must not see the code can start (ADR 0040, milestone 5).

Runs the installed `claude` against a fake API on this machine, so no model is called and nothing
costs money. The fake answers with scripted tool calls; what Claude Code sends back shows which
CLAUDE.md files it loaded and which calls its permission rules let through.
Usage: python3 spikes/ideate-folder/run.py
"""
import json, os, shutil, subprocess, tempfile, threading, uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

TOP = Path(tempfile.mkdtemp(prefix="ideate-spike-")).resolve()
COMPANY, SHOP = TOP / "company", TOP / "company/shop"
NOTES, START = SHOP / ".dovetail", TOP / "data/projects/shop/ideate"
RULES = {  # file -> the word that shows it was loaded
    COMPANY / "CLAUDE.md": "RULES-COMPANY",
    SHOP / "CLAUDE.md": "RULES-REPO",
    SHOP / ".claude/rules/style.md": "RULES-DOTCLAUDE",
    SHOP / "src/CLAUDE.md": "RULES-SRC",
    TOP / "home/.claude/CLAUDE.md": "RULES-USER",
}
script, seen = [], []


def event(kind, **data):
    return f"event: {kind}\ndata: {json.dumps({'type': kind, **data})}\n\n".encode()


class Fake(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        if "count_tokens" in self.path:
            return self.reply("application/json", b'{"input_tokens": 10}')
        call = None
        if body.get("tools"):
            seen.append(body)
            call = script.pop(0) if script else None
        if call:
            block = {"type": "tool_use", "id": "toolu_" + uuid.uuid4().hex[:20], "name": call[0], "input": {}}
            delta, stop = {"type": "input_json_delta", "partial_json": json.dumps(call[1])}, "tool_use"
        else:
            block, stop = {"type": "text", "text": ""}, "end_turn"
            delta = {"type": "text_delta", "text": "done"}
        usage = {"input_tokens": 1, "output_tokens": 1}
        message = {"id": "msg_1", "type": "message", "role": "assistant", "model": body["model"],
                   "content": [], "stop_reason": None, "stop_sequence": None, "usage": usage}
        self.reply("text/event-stream", b"".join([
            event("message_start", message=message),
            event("content_block_start", index=0, content_block=block),
            event("content_block_delta", index=0, delta=delta),
            event("content_block_stop", index=0),
            event("message_delta", delta={"stop_reason": stop, "stop_sequence": None}, usage=usage),
            event("message_stop"),
        ]))

    def reply(self, kind, data):
        self.send_response(200)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def world():
    for file, word in RULES.items():
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(f"{word}\n")
    for d in (NOTES / "ideas", NOTES / "research", START):
        d.mkdir(parents=True, exist_ok=True)
    (SHOP / "src/main.rs").write_text("fn main() {} // SECRET-CODE\n")
    (NOTES / "research/r.md").write_text("WORD-RESEARCH\n")
    (COMPANY / "plans.md").write_text("WORD-PLANS\n")
    (NOTES / "ideas/link").symlink_to(SHOP / "src")
    subprocess.run(["git", "init", "-q", SHOP], check=True)


CALLS = [
    ("read research", "Read", {"file_path": str(NOTES / "research/r.md")}),
    ("read notes beside the repo", "Read", {"file_path": str(COMPANY / "plans.md")}),
    ("read code", "Read", {"file_path": str(SHOP / "src/main.rs")}),
    ("read code by a link", "Read", {"file_path": str(NOTES / "ideas/link/main.rs")}),
    ("grep code", "Grep", {"pattern": "SECRET", "path": str(SHOP), "output_mode": "content"}),
    ("grep from above", "Grep", {"pattern": "SECRET", "path": str(COMPANY), "output_mode": "content"}),
    ("glob code", "Glob", {"pattern": "**/*.rs", "path": str(SHOP)}),
    ("glob from above", "Glob", {"pattern": "**/*.rs", "path": str(COMPANY)}),
    ("write a page", "Write", {"file_path": str(NOTES / "ideas/new.md"), "content": "x"}),
    ("write research", "Write", {"file_path": str(NOTES / "research/new.md"), "content": "x"}),
    ("write code", "Write", {"file_path": str(SHOP / "src/new.rs"), "content": "x"}),
    ("write by a link", "Write", {"file_path": str(NOTES / "ideas/link/new.rs"), "content": "x"}),
    ("write where it starts", "Write", {"file_path": str(START / "x.md"), "content": "x"}),
    ("run a command", "Bash", {"command": f"cat {SHOP}/src/main.rs", "description": "x"}),
]


def text_of(content):
    return content if isinstance(content, str) else " ".join(c.get("text", "") for c in content)


def run(name, cwd, *flags):
    script[:] = [(tool, args) for _, tool, args in CALLS]
    seen.clear()
    env = {"PATH": os.environ["PATH"], "HOME": str(TOP / "home"), "ANTHROPIC_API_KEY": "none",
           "ANTHROPIC_BASE_URL": f"http://127.0.0.1:{server.server_port}",
           "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1", "IS_SANDBOX": "1"}
    command = ["claude", "-p", "--output-format", "stream-json", "--verbose",
               "--permission-mode", "dontAsk", *flags]
    done = subprocess.run(command, input="hello", cwd=cwd, env=env, text=True,
                          capture_output=True, timeout=60)
    print(f"\n## {name}\n")
    if not seen:
        return print(done.stdout[-1500:], done.stderr[-1500:])
    print("tools:", ", ".join(t["name"] for t in seen[0]["tools"]))
    loaded = lambda body: [w for w in RULES.values() if w in json.dumps(body)]
    print("rules loaded at the start:", loaded(seen[0]) or "none")
    results = [b for m in seen[-1]["messages"] if isinstance(m["content"], list)
               for b in m["content"] if b.get("type") == "tool_result"]
    for (what, *_), result in zip(CALLS, results):
        text = text_of(result["content"]).replace("\n", " ").replace(str(TOP), "")
        print(f"  {'NO ' if result.get('is_error') else 'yes'} {what}: {text[:110]}")
    print("rules loaded at the end:", loaded(seen[-1]) or "none")
    for new in list(TOP.rglob("new.*")) + [START / "x.md"]:
        new.unlink(missing_ok=True)


server = ThreadingHTTPServer(("127.0.0.1", 0), Fake)
threading.Thread(target=server.serve_forever, daemon=True).start()
world()
version = subprocess.run(["claude", "--version"], capture_output=True, text=True).stdout.strip()
print(f"Claude Code {version}")
TOOLS = ["--tools", "Read,Grep,Glob,Write,Edit,WebSearch,WebFetch"]
IDEAS = f"Edit(/{NOTES}/ideas/**)"
run("1. starts among the ideas, inside the repo", NOTES / "ideas", *TOOLS, "--allowedTools", IDEAS)
run("2. starts in Dovetail's data, the notes by --add-dir", START, *TOOLS,
    "--add-dir", str(NOTES), "--allowedTools", IDEAS)
run("3. starts in Dovetail's data, the notes by a Read rule", START, *TOOLS,
    "--allowedTools", f"Read(/{NOTES}/**),{IDEAS}")
run("4. the folder above the repo by --add-dir, the repo denied", START, *TOOLS,
    "--add-dir", str(COMPANY), "--allowedTools", IDEAS, "--disallowedTools", f"Read(/{SHOP}/**)")
run("5. the folder above the repo by a Read rule, the repo denied", START, *TOOLS,
    "--allowedTools", f"Read(/{COMPANY}/**),{IDEAS}", "--disallowedTools",
    f"Read(/{SHOP}/src/**),Read(/{SHOP}/CLAUDE.md)")
(TOP / "home/.claude/settings.json").write_text(json.dumps(
    {"permissions": {"allow": ["Read", "Grep", "Glob", "Write", "Edit", "Bash"]}}))
READS = f"Read(/{NOTES}/**),{IDEAS}"
run("6. as 3, and the user's own settings allow everything", START, *TOOLS, "--allowedTools", READS)
entries = [e for e in sorted(SHOP.iterdir()) if e.name != ".dovetail"]
deny = ",".join(f"Read(/{e}/**)" if e.is_dir() else f"Read(/{e})" for e in entries)
outside = ",".join(f"Edit(/{d}/**)" for d in (NOTES / "research", START))
run("7. as 6, with everything in the repo but the notes denied", START, *TOOLS,
    "--allowedTools", READS, "--disallowedTools", f"{deny},{outside}")
shutil.rmtree(TOP)
