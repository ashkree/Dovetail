#!/usr/bin/env bash
# Spike for Task #73: Portable MCPs and skills discovery in Claude Code and agy.
#
# Usage:
#   spikes/mcp-skills/run.sh                # local-only checks (zero LLM calls, zero history)
#   spikes/mcp-skills/run.sh --live         # also open agy sessions in /tmp/dovetail-spikes/ (no chats)
#   spikes/mcp-skills/skills_live.py        # three or four very short chats on your accounts
#
# Never touches any user repository or ~/.config/dovetail.
set -euo pipefail

mode="${1:-local}"
root="/tmp/dovetail-spikes/mcp-skills"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
rm -rf "$root"
mkdir -p "$root/repo" "$root/claude-plugin/.claude-plugin" "$root/claude-plugin/skills/hello-spike" \
         "$root/claude-adddir/.claude/skills/hello-spike" \
         "$root/agy-clidir/skills/hello-spike" \
         "$root/agy-adddir/.agents/skills/hello-spike"

git -C "$root/repo" init -q

cat <<'EOF' > "$root/claude-plugin/.claude-plugin/plugin.json"
{
  "name": "dovetail-skills",
  "version": "0.1.0",
  "description": "Dovetail managed skills for this session"
}
EOF

skill_md='---
name: hello-spike
description: Verification skill for Dovetail task #73 spike.
---

# Hello Spike

When invoked, reply with the single token SPIKE_OK.
'

printf '%s' "$skill_md" > "$root/claude-plugin/skills/hello-spike/SKILL.md"
printf '%s' "$skill_md" > "$root/claude-adddir/.claude/skills/hello-spike/SKILL.md"
printf '%s' "$skill_md" > "$root/agy-clidir/skills/hello-spike/SKILL.md"
printf '%s' "$skill_md" > "$root/agy-adddir/.agents/skills/hello-spike/SKILL.md"
printf '{"toolPermission":"request-review"}\n' > "$root/agy-clidir/settings.json"

echo "=== 1. Local CLI versions and flags ==="
claude --version || true
agy changelog 2>&1 | head -n 1 || true

echo
echo "=== 2. Claude plugin validate (non-strict) ==="
claude plugin validate --json "$root/claude-plugin" | python3 -c '
import json, sys
d = json.load(sys.stdin)
print("success:", d.get("success"), "manifest.errors:", d.get("manifest", {}).get("errors"))
'

echo
echo "=== 3. agy acp initialize capabilities (no session created) ==="
python3 - <<'PY'
import json, subprocess
p = subprocess.Popen(["agy", "acp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
req = {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1, "clientCapabilities": {}, "clientInfo": {"name": "dovetail-spike", "version": "0"}}}
p.stdin.write(json.dumps(req) + "\n")
p.stdin.flush()
resp = json.loads(p.stdout.readline())
caps = resp.get("result", {}).get("agentCapabilities", {})
print("agentInfo:", resp.get("result", {}).get("agentInfo"))
print("mcpCapabilities:", caps.get("mcpCapabilities"))
print("sessionCapabilities:", caps.get("sessionCapabilities"))
p.stdin.close()
p.terminate()
p.wait(timeout=5)
PY

if [[ "$mode" != "--live" ]]; then
  echo
  echo "Local checks complete. Re-run with --live to open agy sessions (no chats) in /tmp/dovetail-spikes/."
  exit 0
fi

echo
echo "=== 4. [LIVE, no chat] Which ways of handing agy a skill it notices ==="
python3 -B "$here/gemini_where.py"

echo
echo "=== 5. [LIVE, no chat] agy acp and an HTTP MCP server ==="
timeout 60 python3 - "$root" <<'PY'
import http.server, json, subprocess, sys, threading, time

root = sys.argv[1]
hits = []

class Handler(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        hits.append((self.path, dict(self.headers)))
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(b'{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","capabilities":{},"serverInfo":{"name":"spike-http","version":"0"}}}')
    def log_message(self, *args):
        pass

srv = http.server.HTTPServer(("127.0.0.1", 0), Handler)
port = srv.server_address[1]
threading.Thread(target=srv.serve_forever, daemon=True).start()

def probe_agy(label, acp_args, extra_params, ask_prompt):
    p = subprocess.Popen(["agy", "acp", *acp_args], cwd=f"{root}/repo", stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    def rpc(rid, method, params):
        p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": rid, "method": method, "params": params}) + "\n")
        p.stdin.flush()
        while True:
            line = p.stdout.readline()
            if not line:
                return None
            msg = json.loads(line)
            if msg.get("id") == rid:
                return msg
    rpc(1, "initialize", {"protocolVersion": 1, "clientCapabilities": {}, "clientInfo": {"name": "spike", "version": "0"}})
    params = {"cwd": f"{root}/repo", "mcpServers": [], **extra_params}
    new_resp = rpc(2, "session/new", params)
    print(f"[{label}] session/new:", json.dumps(new_resp.get("error") or {"sessionId": new_resp.get("result", {}).get("sessionId")}))
    sid = (new_resp or {}).get("result", {}).get("sessionId")
    if sid and ask_prompt:
        rpc(3, "session/set_model", {"sessionId": sid, "modelId": "gemini-3.8-flash-low"})
        p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": 4, "method": "session/prompt", "params": {"sessionId": sid, "prompt": [{"type": "text", "text": ask_prompt}]}}) + "\n")
        p.stdin.flush()
        text = []
        while True:
            line = p.stdout.readline()
            if not line:
                break
            msg = json.loads(line)
            if msg.get("id") == 4:
                break
            upd = msg.get("params", {}).get("update", {})
            if upd.get("sessionUpdate") == "agent_message_chunk":
                text.append(upd.get("content", {}).get("text", ""))
        print(f"[{label}] reply:", "".join(text).strip())
    p.stdin.close()
    p.terminate()
    p.wait(timeout=5)

probe_agy(
    "agy-http-mcp",
    ["--cli_dir_name", f"{root}/agy-clidir"],
    {"mcpServers": [{"name": "spike-http", "type": "http", "url": f"http://127.0.0.1:{port}/mcp", "headers": [{"name": "X-Spike", "value": "1"}]}]},
    None,
)
time.sleep(0.5)
print("[agy-http-mcp] local HTTP hits:", len(hits))
srv.shutdown()
PY

echo
echo "Skills in real chats (three or four very short ones, on your accounts): $here/skills_live.py"
