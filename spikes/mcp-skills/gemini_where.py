#!/usr/bin/env python3
"""Which ways of handing agy a skill does it notice? Opens sessions, sends no chat: agy names the
skills it found in `available_commands_update`. (docs/plan/dovetail-skills.md, step 0)"""

import json
import shutil
import subprocess
import tempfile
import threading
import time
from pathlib import Path

from skills_live import SKILL, Child, skill_text

root = Path(tempfile.mkdtemp(prefix="gemini-where-", dir=Path("/tmp/dovetail-spikes")))
(root / "library" / SKILL).mkdir(parents=True)
(root / "library" / SKILL / "SKILL.md").write_text(skill_text("UNUSED"))
results = {}


def place(folder, how):
    """Puts the skill under `folder/.agents`: a link, a copy, or a skills.json naming the library."""
    dot = folder / ".agents"
    dot.mkdir(parents=True, exist_ok=True)
    if how == "json":
        (dot / "skills.json").write_text(json.dumps({"entries": [{"path": str(root / "library")}]}))
        return
    (dot / "skills").mkdir()
    if how == "link":
        (dot / "skills" / SKILL).symlink_to(root / "library" / SKILL)
    else:
        shutil.copytree(root / "library" / SKILL, dot / "skills" / SKILL)


def probe(n, name, where, how, git=False):
    run = root / f"case{n}"
    repo, extra, settings = run / "repo", run / "extra", run / "agy"
    for d in (repo, extra, settings):
        d.mkdir(parents=True)
    subprocess.run(["git", "init", "-q", str(repo)], check=True)
    (settings / "settings.json").write_text('{"toolPermission": "request-review"}')
    if git:
        subprocess.run(["git", "init", "-q", str(extra)], check=True)
    cmd = ["agy", "acp", "--cli_dir_name", str(settings)]
    params = {"cwd": str(repo), "mcpServers": []}
    if where == "nothing":
        pass
    elif where == "repo":
        place(repo, how)
    elif where == "settings":
        shutil.copytree(root / "library" / SKILL, settings / "skills" / SKILL)
    else:
        place(extra, how)
        if where == "param":
            params["additionalDirectories"] = [str(extra)]
        else:
            cmd += ["--add-dir", str(extra)]
    child = Child(cmd, repo, root / f"case{n}.log")
    names, opened, quiet = set(), False, None
    child.end = time.time() + 25
    try:
        child.send({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": 1, "clientCapabilities": {}, "clientInfo": {"name": "spike", "version": "0"}}})
        while True:
            msg = child.next()
            if msg.get("id") == 1:
                child.send({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": params})
            elif msg.get("id") == 2:
                opened = "result" in msg
                child.end = time.time() + 8  # the lists follow within a second or two
            for c in msg.get("params", {}).get("update", {}).get("availableCommands", []):
                names.add(c["name"])
    except (TimeoutError, EOFError):
        pass
    finally:
        child.stop()
    results[n] = (name, opened, len(names), any(SKILL in x for x in names))


cases = [
    ("no skill at all (check on the test)", "nothing", None),
    ("in the project, copy", "repo", "copy"),
    ("in the project, link", "repo", "link"),
    ("in the project, skills.json", "repo", "json"),
    ("extra folder in the request, link (Dovetail today)", "param", "link"),
    ("extra folder in the request, copy", "param", "copy"),
    ("extra folder in the request, skills.json", "param", "json"),
    ("extra folder in the request, copy, a git repo", "param", "copy", True),
    ("extra folder as --add-dir, link", "flag", "link"),
    ("extra folder as --add-dir, copy", "flag", "copy"),
    ("extra folder as --add-dir, copy, a git repo", "flag", "copy", True),
    ("in the session's own settings folder", "settings", None),
]
threads = [threading.Thread(target=probe, args=(n, *c)) for n, c in enumerate(cases)]
for t in threads:
    t.start()
for t in threads:
    t.join()
for n in sorted(results):
    name, opened, count, found = results[n]
    print(f"{'FOUND' if found else '  -  '}  {name}   (session {'opened' if opened else 'NOT opened'}, {count} commands listed)")
shutil.rmtree(root)
