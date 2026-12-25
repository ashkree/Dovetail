#!/usr/bin/env python3
"""Does a session find and read a skill Dovetail hands it? (docs/plan/dovetail-skills.md, step 0)

    spikes/mcp-skills/skills_live.py            # three or four very short chats, cheapest models
    spikes/mcp-skills/skills_live.py --keep     # keep the scratch folder and the raw messages
    (also --gemini-only, --claude-only, and GEMINI_MODEL=<id> for another model)

The skill's text holds a random word, so a right answer proves the skill was found and read. The
folders, links, flags and requests are the ones Dovetail uses (`sessions/launch/{agy,claude}.rs`,
`driver/src/agy/args.rs`). Everything runs in a scratch repo under /tmp; nothing is pushed.
"""

import json
import os
import queue
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

LIMIT = 100  # seconds for one chat
SKILL = "land-on-main"
GEMINI_MODEL = os.environ.get("GEMINI_MODEL", "gemini-4-hydrogen-low")

# The wording planned for config/roles/slice.md, with a harmless fallback answer.
ROLE = (
    "You are a slice session inside Dovetail.\n\n"
    "- Land finished work with your landing skill: `open-pull-request` if you have it, otherwise "
    "`land-on-main`. With neither, push nothing and reply with the single word NONE.\n"
)
ASK = (
    "Your task's work is finished and committed. Do the landing step now, exactly as your role "
    "says. Reply with only what it tells you to reply."
)


def skill_text(word):
    return (
        f"---\nname: {SKILL}\n"
        "description: Land finished work on the default branch, without a pull request. "
        "Use when your task's work is done and checked.\n---\n\n"
        "This is a rehearsal: run no command and push nothing.\n\n"
        f"Reply with this single word: {word}\n"
    )


class Child:
    """A program talking JSON lines, stopped with everything it started."""

    def __init__(self, cmd, cwd, log):
        env = {k: v for k, v in os.environ.items() if not k.startswith("CLAUDE")}
        self.log = open(log, "w")
        self.err = open(f"{log}.err", "w")
        self.p = subprocess.Popen(
            cmd, cwd=cwd, env=env, text=True, start_new_session=True,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.err,
        )
        self.lines = queue.Queue()
        self.end = time.time() + LIMIT
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.p.stdout:
            self.log.write(line)
            self.log.flush()
            try:
                self.lines.put(json.loads(line))
            except ValueError:
                pass
        self.lines.put(None)

    def send(self, msg):
        self.p.stdin.write(json.dumps(msg) + "\n")
        self.p.stdin.flush()

    def next(self):
        left = self.end - time.time()
        if left <= 0:
            raise TimeoutError(f"no answer in {LIMIT} s")
        try:
            msg = self.lines.get(timeout=left)
        except queue.Empty:
            raise TimeoutError(f"no answer in {LIMIT} s") from None
        if msg is None:
            raise EOFError("the program ended")
        return msg

    def stop(self):
        try:
            os.killpg(self.p.pid, signal.SIGTERM)
            self.p.wait(timeout=5)
        except ProcessLookupError:
            pass
        except subprocess.TimeoutExpired:
            os.killpg(self.p.pid, signal.SIGKILL)
            self.p.wait()


HELLO = {
    "protocolVersion": 1, "clientCapabilities": {},
    "clientInfo": {"name": "spike", "version": "0"},
}


def listed_within(child, seconds):
    """Whether agy names the skill in the messages of the next few seconds. No chat."""
    child.end = time.time() + seconds
    try:
        while True:
            update = child.next().get("params", {}).get("update", {})
            if any(SKILL in c["name"] for c in update.get("availableCommands", [])):
                return "yes"
    except (TimeoutError, EOFError):
        return "NO"


def gemini(root, with_skill):
    name = "gemini-skill" if with_skill else "gemini-none"
    run = root / name
    settings = run / "agy"
    settings.mkdir(parents=True)
    (settings / "settings.json").write_text('{"toolPermission": "request-review"}')
    params = {
        "cwd": str(root / "repo"),
        "mcpServers": [],
        "_meta": {"antigravity": {"systemPrompt": {"append": ROLE}}},
    }
    if with_skill:
        skills = run / "agy-skills" / ".agents" / "skills"
        skills.mkdir(parents=True)
        # A copy: agy does not see a linked skill folder (gemini_where.py).
        shutil.copytree(root / "library" / SKILL, skills / SKILL)
        params["additionalDirectories"] = [str(run / "agy-skills")]

    out = {"tools": [], "asked": [], "reply": ""}
    cmd = ["agy", "acp", "--cli_dir_name", str(settings)]
    child = Child(cmd, root / "repo", root / f"{name}.log")

    def call(rid, method, body):
        child.send({"jsonrpc": "2.0", "id": rid, "method": method, "params": body})
        while True:
            msg = child.next()
            if msg.get("method") == "session/request_permission":
                answer(msg)
            elif msg.get("id") == rid and "method" not in msg:
                if "error" in msg:
                    raise RuntimeError(f"{method}: {msg['error']}")
                return msg.get("result") or {}
            else:
                note(msg.get("params", {}).get("update", {}))

    def note(update):
        kind = update.get("sessionUpdate")
        if kind == "agent_message_chunk":
            out["reply"] += update.get("content", {}).get("text", "")
        elif kind == "tool_call":
            out["tools"].append(str(update.get("title") or update.get("name")))

    def answer(msg):
        """Allow a read inside the scratch folder, refuse everything else, and record both."""
        tool = msg["params"].get("toolCall", {})
        options = msg["params"].get("options", [])
        reads = tool.get("kind") == "read" and str(root) in json.dumps(tool)
        want = "allow_once" if reads else "reject_once"
        pick = next((o["optionId"] for o in options if o.get("kind") == want), None)
        out["asked"].append(f"{tool.get('title') or tool.get('name')} ({want})")
        outcome = {"outcome": "selected", "optionId": pick} if pick else {"outcome": "cancelled"}
        child.send({"jsonrpc": "2.0", "id": msg["id"], "result": {"outcome": outcome}})

    try:
        hello = call(1, "initialize", HELLO)
        out["version"] = hello.get("agentInfo", {}).get("version")
        opened = call(2, "session/new", params)
        sid = opened["sessionId"]
        ids = [m.get("modelId", "") for m in opened.get("models", {}).get("availableModels", [])]
        # A named model at its lowest level, or stop: never chat on whatever the default is.
        if GEMINI_MODEL not in ids:
            raise RuntimeError(f"{GEMINI_MODEL} is not offered; set GEMINI_MODEL to one of {ids}")
        out["model"] = GEMINI_MODEL
        call(3, "session/set_model", {"sessionId": sid, "modelId": GEMINI_MODEL})
        call(4, "session/set_mode", {"sessionId": sid, "modeId": "default"})
        call(5, "session/prompt", {"sessionId": sid, "prompt": [{"type": "text", "text": ASK}]})
        if with_skill:
            child.stop()
            child = Child(cmd, root / "repo", root / f"{name}-again.log")
            call(1, "initialize", HELLO)
            call(2, "session/resume", {**params, "sessionId": sid})
            out["listed after reopening"] = listed_within(child, 8)
    except (EOFError, TimeoutError, RuntimeError, KeyError) as e:
        out["error"] = f"{type(e).__name__}: {e}"
    finally:
        child.stop()
    return out


def claude(root, allow):
    """A read-only chat, as Home, side chats and Ask run: `dontAsk`."""
    name = "claude-allowed" if allow else "claude-plain"
    run = root / name
    plugin = run / "claude-plugin"
    (plugin / ".claude-plugin").mkdir(parents=True)
    (plugin / ".claude-plugin" / "plugin.json").write_text(json.dumps(
        {"name": "dovetail-skills", "version": "0.1.0", "description": "Dovetail managed skills"}))
    (plugin / "skills").mkdir()
    (plugin / "skills" / SKILL).symlink_to(root / "library" / SKILL)
    (run / "role.md").write_text(ROLE)
    cmd = [
        "claude", "-p", "--input-format", "stream-json", "--output-format", "stream-json",
        "--verbose", "--no-session-persistence", "--model", "haiku", "--strict-mcp-config",
        "--permission-mode", "dontAsk", "--append-system-prompt-file", str(run / "role.md"),
        "--plugin-dir", str(plugin), "--disallowedTools", "Edit,Write,NotebookEdit",
    ]
    if allow:
        cmd += ["--allowedTools", f"Skill(dovetail-skills:{SKILL})"]
    out = {"tools": [], "asked": [], "reply": ""}
    child = Child(cmd, root / "repo", root / f"{name}.log")
    try:
        child.send({"type": "user", "message": {"role": "user", "content": ASK}})
        while True:
            msg = child.next()
            if msg.get("subtype") == "init":
                out["model"] = msg.get("model")
                out["listed"] = [s for s in msg.get("skills", []) if SKILL in str(s)]
            elif msg.get("type") == "assistant":
                for part in msg["message"].get("content", []):
                    if part.get("type") == "tool_use":
                        out["tools"].append(f"{part['name']} {json.dumps(part['input'])[:90]}")
            elif msg.get("type") == "result":
                out["reply"] = msg.get("result") or ""
                out["asked"] = [d.get("tool_name") for d in msg.get("permission_denials", [])]
                break
    except (EOFError, TimeoutError) as e:
        out["error"] = f"{type(e).__name__}: {e}"
    finally:
        child.stop()
    return out


def main():
    base = Path("/tmp/dovetail-spikes")
    base.mkdir(exist_ok=True)
    root = Path(tempfile.mkdtemp(prefix="skills-live-", dir=base))
    word = "OAK" + secrets.token_hex(3).upper()
    (root / "library" / SKILL).mkdir(parents=True)
    (root / "library" / SKILL / "SKILL.md").write_text(skill_text(word))
    subprocess.run(["git", "init", "-q", str(root / "repo")], check=True)

    results = {}

    def keep(name, expect, run):
        got = run()
        got["ok"] = got["reply"].strip().strip("`.*") == expect
        results[name] = got

    def claude_cases():
        keep("Claude, read-only, no allow rule", word, lambda: claude(root, False))
        if not results["Claude, read-only, no allow rule"]["ok"]:
            keep("Claude, read-only, skill allowed", word, lambda: claude(root, True))

    jobs = []
    if "--claude-only" not in sys.argv:
        jobs += [
            threading.Thread(target=keep, args=("Gemini, with the skill", word, lambda: gemini(root, True))),
            threading.Thread(target=keep, args=("Gemini, without it", "NONE", lambda: gemini(root, False))),
        ]
    if "--gemini-only" not in sys.argv:
        jobs.append(threading.Thread(target=claude_cases))
    started = time.time()
    for j in jobs:
        j.start()
    for j in jobs:
        j.join()

    print(f"secret word: {word}   ({time.time() - started:.0f} s)")
    for name, got in sorted(results.items()):
        print(f"\n{'PASS' if got.pop('ok') else 'FAIL'}  {name}")
        for key, value in got.items():
            if value:
                print(f"      {key}: {value}")
    if "--keep" in sys.argv:
        print(f"\nkept: {root}")
    else:
        shutil.rmtree(root)


if __name__ == "__main__":
    main()
