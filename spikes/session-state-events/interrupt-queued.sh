#!/bin/bash
# feed: A (long bash), B mid-turn, interrupt, then wait
{
 echo '{"type":"user","message":{"role":"user","content":"Run the bash command `sleep 20; echo done` (foreground, not background) and then tell me its output."}}'
 sleep 6
 echo '{"type":"user","message":{"role":"user","content":"Also: say the word banana."}}'
 sleep 2
 echo '{"type":"control_request","request_id":"dt_1","request":{"subtype":"interrupt"}}'
 sleep 25
} | CLAUDE_CODE_EMIT_SESSION_STATE_EVENTS=1 timeout 60 claude -p --input-format stream-json --output-format stream-json --verbose --model haiku --replay-user-messages --permission-mode bypassPermissions > "$(basename "${0%.sh}").ndjson" 2>"$(basename "${0%.sh}").err"
