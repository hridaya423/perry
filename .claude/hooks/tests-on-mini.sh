#!/bin/bash
command="$(jq -r '.tool_input.command // empty')"
[ "$(scutil --get LocalHostName 2>/dev/null)" = "Hridyas-mini" ] && exit 0
if printf '%s' "$command" | grep -qE '(^|[;&|[:space:]])(swift test|xcodebuild([^;&|]*)[[:space:]]test([[:space:]]|$)|scripts/test-all\.sh|scripts/ci\.sh|verification/[^[:space:]]*/check\.sh|scripts/performance/self-test\.sh)' \
   && ! printf '%s' "$command" | grep -qE '(^|[;&|[:space:]])(ssh[[:space:]]|scripts/test-on-mini\.sh)'; then
    echo "Tests run on the Mac mini, not this MacBook. Use scripts/test-on-mini.sh (syncs to mac-mini:Honey/perry-test and runs scripts/test-all.sh there)." >&2
    exit 2
fi
exit 0
