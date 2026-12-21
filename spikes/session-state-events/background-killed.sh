#!/bin/bash
{
 echo '{"type":"user","message":{"role":"user","content":"Start the bash command `sleep 37` with run_in_background true, then immediately reply just OK and end your turn."}}'
 sleep 12
 pkill -9 -f "^sleep 37$"
 sleep 20
} | CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS=1 timeout 60 claude -p --input-format stream-json --output-format stream-json --verbose --model haiku --replay-user-messages --permission-mode bypassPermissions > "$(basename "${0%.sh}").ndjson" 2>"$(basename "${0%.sh}").err"
