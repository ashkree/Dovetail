#!/bin/bash
{
 echo '{"type":"user","message":{"role":"user","content":"Run the bash command `sleep 12; echo done` (foreground) then tell me its output."}}'
 sleep 6
 echo '{"type":"user","message":{"role":"user","content":"Also: say the word banana."}}'
 sleep 30
} | CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS=1 timeout 60 claude -p --input-format stream-json --output-format stream-json --verbose --model haiku --replay-user-messages --permission-mode bypassPermissions > "$(basename "${0%.sh}").ndjson" 2>"$(basename "${0%.sh}").err"
