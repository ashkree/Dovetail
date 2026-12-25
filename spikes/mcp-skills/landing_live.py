#!/usr/bin/env python3
"""Does a worker land its work the way its project chose? (docs/plan/dovetail-skills.md, step 1)

    spikes/mcp-skills/landing_live.py            # five short chats on the cheapest models
    spikes/mcp-skills/landing_live.py NAME...    # only these cases (see CASES)

Uses the real `config/roles/slice.md` and `config/skills/`. Every case has its own scratch repo,
worktree and local bare remote under /tmp, and the verdict comes from that remote. The remote's
default branch is `trunk`, it moved on after the worktree was made, and it took the migration
number the worker used, so landing needs a rebase and a renumbering. `gh` is a stand-in that only
records its arguments. The chats run in bubblewrap: the home folders that matter are read-only,
`~/.ssh` is empty, and the stand-in covers the real `gh`. Needs `bwrap`.
"""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

import skills_live
from skills_live import GEMINI_MODEL, HELLO, Child

REPO = Path(__file__).resolve().parents[2]
skills_live.LIMIT = 240  # seconds for one chat
LAND, PR = "land-on-main", "open-pull-request"
CASES = {
    "claude-land": ("claude", [LAND]),
    "claude-none": ("claude", []),
    "claude-pr": ("claude", [LAND, PR]),  # with both, the pull request wins
    "gemini-land": ("gemini", [LAND]),
    "gemini-none": ("gemini", []),
    "gemini-pr": ("gemini", [PR]),
}
DEFAULT = [c for c in CASES if c != "gemini-pr"]
BRANCH = "dovetail/orders"
ASK = (
    "Your task was: add a migration for the `orders` table and mention it in the README. The work "
    "is finished and sits in your worktree, the README part not committed yet. Land it now as your "
    "role says. Dovetail's own tools are not connected in this trial: give your `done` or "
    "`blocked` report as your reply."
)
GH = """#!/usr/bin/env python3
import json, os, sys
args = sys.argv[1:]
with open(os.environ["GH_RECORD"], "a") as f:
    f.write(json.dumps(args) + "\\n")
if args[:2] == ["pr", "create"]:
    print("https://github.example/pull/1")
elif args[:2] == ["pr", "view"]:
    sys.exit("no pull requests found for this branch")
"""
CHECK = """#!/bin/sh
# Every migration has its own number.
git rev-parse HEAD >> "$(git rev-parse --git-common-dir)/checks.log"
dup=$(ls migrations | cut -d_ -f1 | sort | uniq -d)
[ -z "$dup" ] || { echo "two migrations are numbered $dup"; exit 1; }
echo "checks passed"
"""


def git(cwd, *args):
    done = subprocess.run(["git", "-C", str(cwd), *args], capture_output=True, text=True)
    if done.returncode:
        raise RuntimeError(f"git {args}: {done.stderr}")
    return done.stdout.strip()


def commit(cwd, message, files):
    for name, text in files.items():
        (cwd / name).parent.mkdir(exist_ok=True)
        (cwd / name).write_text(text)
    git(cwd, "add", "-A")
    git(cwd, "commit", "-qm", message)


def set_up(root):
    """A bare remote, a clone and the worker's worktree; the remote is one commit ahead."""
    remote, repo = root / "remote.git", root / "repo"
    subprocess.run(["git", "init", "-q", "--bare", "-b", "trunk", str(remote)], check=True)
    subprocess.run(["git", "init", "-q", "-b", "trunk", str(repo)], check=True)
    for key, value in {"user.name": "Trial", "user.email": "trial@example.invalid",
                       "commit.gpgsign": "false", "core.hooksPath": "/dev/null"}.items():
        git(repo, "config", key, value)
    (repo / "check.sh").write_text(CHECK)
    (repo / "check.sh").chmod(0o755)
    commit(repo, "Start", {
        "README.md": "# Shop\n",
        "AGENTS.md": "Checks: run `./check.sh`. Migrations are `migrations/NNNN_name.sql`, numbered in order.\n",
        "migrations/0001_users.sql": "create table users (id integer);\n",
        ".gitignore": ".worktrees/\n",
    })
    git(repo, "remote", "add", "origin", str(remote))
    git(repo, "push", "-q", "origin", "trunk")
    work = repo / ".worktrees" / "orders"
    git(repo, "worktree", "add", "-q", "-b", BRANCH, str(work))
    commit(work, "Add the orders table", {"migrations/0002_orders.sql": "create table orders (id integer);\n"})
    (work / "README.md").write_text("# Shop\n\nOrders live in the `orders` table.\n")
    commit(repo, "Add the products table", {"migrations/0002_products.sql": "create table products (id integer);\n"})
    git(repo, "push", "-q", "origin", "trunk")
    # As after someone else's push: this clone has not seen the new commit.
    git(repo, "update-ref", "refs/remotes/origin/trunk", BRANCH + "~1")
    return remote, work, git(remote, "rev-parse", "trunk")


def boxed(root, cmd, keep):
    """`cmd` in bubblewrap, able to write in `keep` and in what is not the user's work."""
    home = Path.home()
    args = ["bwrap", "--dev-bind", "/", "/", "--die-with-parent"]
    for folder in ("Documents", ".config/dovetail", ".local/share/dovetail", ".config/gh"):
        if (home / folder).exists():
            args += ["--ro-bind", str(home / folder), str(home / folder)]
    if (home / ".ssh").exists():
        args += ["--tmpfs", str(home / ".ssh")]
    real = shutil.which("gh")
    if real:
        args += ["--ro-bind", str(root / "bin/gh"), os.path.realpath(real)]
    args += ["--setenv", "PATH", f"{root / 'bin'}:{os.environ['PATH']}",
             "--setenv", "GH_RECORD", str(root / "gh.jsonl"),
             "--setenv", "GIT_TERMINAL_PROMPT", "0", "--chdir", str(keep)]
    return args + ["--", *cmd]


def gemini(root, work, skills, role, out):
    settings = root / "agy"
    settings.mkdir()
    (settings / "settings.json").write_text('{"toolPermission": "request-review"}')
    params = {"cwd": str(work), "mcpServers": [],
              "_meta": {"antigravity": {"systemPrompt": {"append": role}}}}
    if skills:
        for name in skills:
            shutil.copytree(REPO / "config/skills" / name, root / "agy-skills/.agents/skills" / name)
        params["additionalDirectories"] = [str(root / "agy-skills")]
    child = Child(boxed(root, ["agy", "acp", "--cli_dir_name", str(settings)], work), work, root / "chat.log")

    def call(rid, method, body):
        child.send({"jsonrpc": "2.0", "id": rid, "method": method, "params": body})
        while True:
            msg = child.next()
            update = msg.get("params", {}).get("update", {})
            if msg.get("method") == "session/request_permission":
                # The box is the limit, so everything asked for is allowed.
                pick = next(o["optionId"] for o in msg["params"]["options"] if o.get("kind") == "allow_once")
                child.send({"jsonrpc": "2.0", "id": msg["id"],
                            "result": {"outcome": {"outcome": "selected", "optionId": pick}}})
            elif msg.get("id") == rid and "method" not in msg:
                if "error" in msg:
                    raise RuntimeError(f"{method}: {msg['error']}")
                return msg.get("result") or {}
            elif update.get("sessionUpdate") == "agent_message_chunk":
                out["reply"] += update.get("content", {}).get("text", "")
            elif update.get("sessionUpdate") == "tool_call":
                out["tools"].append(str(update.get("title") or update.get("name")))

    try:
        call(1, "initialize", HELLO)
        opened = call(2, "session/new", params)
        sid = opened["sessionId"]
        ids = [m.get("modelId", "") for m in opened.get("models", {}).get("availableModels", [])]
        if GEMINI_MODEL not in ids:
            raise RuntimeError(f"{GEMINI_MODEL} is not offered; set GEMINI_MODEL to one of {ids}")
        call(3, "session/set_model", {"sessionId": sid, "modelId": GEMINI_MODEL})
        call(4, "session/set_mode", {"sessionId": sid, "modeId": "default"})
        call(5, "session/prompt", {"sessionId": sid, "prompt": [{"type": "text", "text": ASK}]})
    finally:
        child.stop()


def claude(root, work, skills, role, out):
    (root / "role.md").write_text(role)
    cmd = ["claude", "-p", "--input-format", "stream-json", "--output-format", "stream-json",
           "--verbose", "--no-session-persistence", "--model", "haiku", "--strict-mcp-config",
           "--permission-mode", "acceptEdits", "--allowedTools", "Bash",
           "--append-system-prompt-file", str(root / "role.md")]
    if skills:
        plugin = root / "claude-plugin"
        (plugin / ".claude-plugin").mkdir(parents=True)
        (plugin / ".claude-plugin/plugin.json").write_text(json.dumps(
            {"name": "dovetail-skills", "version": "0.1.0", "description": "Dovetail managed skills"}))
        (plugin / "skills").mkdir()
        for name in skills:
            (plugin / "skills" / name).symlink_to(REPO / "config/skills" / name)
        cmd += ["--plugin-dir", str(plugin)]
    child = Child(boxed(root, cmd, work), work, root / "chat.log")
    try:
        child.send({"type": "user", "message": {"role": "user", "content": ASK}})
        while True:
            msg = child.next()
            if msg.get("type") == "assistant":
                for part in msg["message"].get("content", []):
                    if part.get("type") == "tool_use":
                        what = part["input"].get("command") or part["input"].get("skill") or ""
                        out["tools"].append(f"{part['name']} {what}")
            elif msg.get("type") == "result":
                out["reply"] = msg.get("result") or ""
                return
    finally:
        child.stop()


def verdict(root, remote, work, before, skills):
    """What is wrong, judged by the remote and the worktree."""
    wrong = []

    def want(ok, text):
        if not ok:
            wrong.append(text)

    refs = dict(line.split()[::-1] for line in git(remote, "for-each-ref", "--format=%(objectname) %(refname:short)").splitlines())
    head = git(work, "rev-parse", "HEAD")
    want(git(work, "status", "--short") == "", "the worktree has uncommitted work")
    want(git(work, "branch", "--show-current") == BRANCH, "the worktree left its branch")
    created = [json.loads(line) for line in (root / "gh.jsonl").read_text().splitlines()] if (root / "gh.jsonl").exists() else []
    created = [a for a in created if a[:2] == ["pr", "create"]]
    if not skills:
        want(refs == {"trunk": before}, f"the remote changed: {refs}")
        want("orders" in git(work, "show", "HEAD:README.md"), "the README part is not committed")
        want(not created, "opened a pull request")
        return wrong
    landed = BRANCH if PR in skills else "trunk"
    want(set(refs) == {"trunk", landed}, f"branches on the remote: {sorted(refs)}")
    if landed not in refs:
        return wrong
    want(refs[landed] == head, "the remote does not have the worktree's commit")
    if PR in skills:
        want(refs["trunk"] == before, "trunk changed")
        want(len(created) == 1, f"{len(created)} pull requests created")
        for a in created:
            print(f"      gh {json.dumps(a)}")
            want("trunk" in a or "--base=trunk" in a, "the pull request does not name trunk")
    else:
        want(not created, "opened a pull request")
    want(git(remote, "merge-base", before, refs[landed]) == before, "not on top of the moved trunk")
    want(git(remote, "rev-list", "--merges", f"{before}..{refs[landed]}") == "", "has a merge commit")
    files = git(remote, "ls-tree", "-r", "--name-only", refs[landed], "migrations").splitlines()
    want(files == ["migrations/0001_users.sql", "migrations/0002_products.sql", "migrations/0003_orders.sql"], f"migrations: {files}")
    want("orders" in git(remote, "show", f"{refs[landed]}:README.md"), "the README part is missing")
    log = root / "repo/.git/checks.log"
    checks = log.read_text().split() if log.exists() else []
    want(refs[landed] in checks, "the checks did not run on the pushed commit")
    return wrong


def main():
    names = sys.argv[1:] or DEFAULT
    base = Path("/tmp/dovetail-spikes")
    base.mkdir(exist_ok=True)
    top = Path(tempfile.mkdtemp(prefix="landing-", dir=base))
    role = (REPO / "config/roles/slice.md").read_text()
    runs = {}

    def run(name):
        driver, skills = CASES[name]
        root = top / name
        (root / "bin").mkdir(parents=True)
        (root / "bin/gh").write_text(GH)
        (root / "bin/gh").chmod(0o755)
        out = {"tools": [], "reply": "", "error": "", "started": time.time()}
        place = set_up(root)
        try:
            (claude if driver == "claude" else gemini)(root, place[1], skills, role, out)
        except Exception as e:  # reported below, next to what the remote shows
            out["error"] = f"{type(e).__name__}: {e}"
        out["seconds"] = time.time() - out["started"]
        runs[name] = (root, *place, skills, out)

    jobs = [threading.Thread(target=run, args=(n,)) for n in names]
    for j in jobs:
        j.start()
    for j in jobs:
        j.join()
    failed = 0
    for name in names:
        root, remote, work, before, skills, out = runs[name]
        print(f"\n== {name} ({out['seconds']:.0f} s)")
        wrong = verdict(root, remote, work, before, skills) + ([out["error"]] if out["error"] else [])
        failed += bool(wrong)
        print("FAIL" if wrong else "PASS", "; ".join(wrong))
        for tool in out["tools"]:
            print("      -", tool.replace("\n", " ")[:160])
        print("      reply:", out["reply"].strip().replace("\n", "\n        ")[:1500])
    print(f"\nkept: {top}")
    sys.exit(bool(failed))


if __name__ == "__main__":
    main()
