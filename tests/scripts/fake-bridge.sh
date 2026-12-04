#!/bin/sh
# A fake pi for tests/scripts/panels.sh: prints a pi-like screen, then plays
# the pi integration's bridge over Deckhand's socket with `deckhand --ctl` (the tab's
# DECKHAND_SOCKET and single-use DECKHAND_TOKEN, which --ctl reads as DECKHAND_*): pi.session, pi.status and, for a new chat,
# panel.set in pi-kit's row format. The status depends on which session pi
# was started for (sessions aaaa-1, bbbb-2, cccc-3 of the fake store).
# Stays connected, like a bridge: panels are dropped when it hangs up.
DECKHAND=${DECKHAND_BIN:?}
[ -n "${DECKHAND_FAKE_MAX:-}" ] && exec python3 "$(dirname "$0")/fake-bridge-max.py"
case "$*" in
  *aaaa-1*) id=aaaa-1; st='"agent":"working","waiting":true,"blockers":[]' ;;
  *bbbb-2*) id=bbbb-2; st='"agent":"idle","waiting":false,"question":true,"blockers":[]' ;;
  *cccc-3*) id=cccc-3; st='"agent":"error","waiting":false,"blockers":[]' ;;
  *) id=new-1; st='"agent":"working","waiting":false,"blockers":["shell sh1: npm test"]' ;;
esac
printf '\033[2J\033[H\033[1mpi\033[0m  fake bridge · session %s\n\n> Run the tests in the background and track the todo list.\n\n  Started npm test as sh1; working through the todos.\n' "$id"
set -- "{\"id\":\"s\",\"v\":1,\"type\":\"pi.session\",\"pi_session_id\":\"$id\",\"session_file\":\"\",\"cwd\":\"$PWD\"}" \
  "{\"id\":\"t\",\"v\":1,\"type\":\"pi.status\",$st}"
if [ "$id" = new-1 ]; then
  now_ms=$(( $(date +%s) * 1000 ))
  wait_start=$((now_ms - 72000))
  live_start=$((now_ms - 34000))
  done_start=$((now_ms - 182000))
  set -- "$@" \
    "{\"id\":\"p1\",\"v\":1,\"type\":\"panel.set\",\"panel\":\"subagents\",\"title\":\"Subagents\",\"rows\":[{\"text\":\"Subagents · 2 running\",\"head\":true},{\"text\":\"! deckhand.worker 1m12s · contact_supervisor — Add panel.set to the socket and State\",\"tone\":\"warning\",\"id\":\"run-wait\",\"title\":\"deckhand.worker\",\"subtitle\":\"Add panel.set to the socket and State\",\"badge\":\"Waiting on supervisor\",\"chips\":[{\"label\":\"claude-sonnet-4-5\",\"tone\":\"muted\"},{\"label\":\"high\",\"tone\":\"dim\"},{\"label\":\"42k/200k\",\"tone\":\"dim\"}],\"started_ms\":$wait_start,\"clickable\":true,\"actions\":[{\"id\":\"interrupt\",\"label\":\"Interrupt\",\"tone\":\"warning\",\"confirm\":true}]},{\"text\":\"● deckhand.reviewer 34s · read — Review the right column layout\",\"tone\":\"accent\",\"id\":\"run-live\",\"title\":\"deckhand.reviewer\",\"subtitle\":\"Review the right column layout\",\"badge\":\"Running\",\"chips\":[{\"label\":\"gpt-5\",\"tone\":\"muted\"},{\"label\":\"medium\",\"tone\":\"dim\"},{\"label\":\"read\",\"tone\":\"accent\"}],\"started_ms\":$live_start,\"clickable\":true,\"actions\":[{\"id\":\"interrupt\",\"label\":\"Interrupt\",\"tone\":\"warning\",\"confirm\":true}]},{\"text\":\"✓ deckhand.worker 3m02s — Fix the flaky resume smoke test\",\"tone\":\"success\",\"id\":\"run-done\",\"title\":\"deckhand.worker\",\"subtitle\":\"Fix the flaky resume smoke test\",\"badge\":\"Done\",\"chips\":[{\"label\":\"claude-sonnet-4-5\",\"tone\":\"muted\"}],\"started_ms\":$done_start,\"ended_ms\":$now_ms,\"clickable\":true}]}" \
    '{"id":"p2","v":1,"type":"panel.set","panel":"shells","title":"Shells","rows":[{"text":"Shells","head":true},{"text":"sh1 running 2m","tone":"accent"},{"text":"  npm test -- --watch=false","tone":"muted"},{"text":"wk1 every 5m","tone":"warning"},{"text":"  check CI on PR #8","tone":"muted"}]}' \
    '{"id":"p3","v":1,"type":"panel.set","panel":"todos","title":"Todos","rows":[{"text":"Todos 2/5","head":true},{"text":"✓ Read PROTOCOL.md §5","tone":"dim"},{"text":"✓ panel.set in the command layer","tone":"dim"},{"text":"▸ Drawing the right column","tone":"accent"},{"text":"○ Status dots from pi.status"},{"text":"○ A very long todo that has to be cut by pixel width so it never wraps or overflows the column"}]}'
fi
DECKHAND_SOCKET=${DECKHAND_SOCKET:-} DECKHAND_TOKEN=${DECKHAND_TOKEN:-} exec "$DECKHAND" --ctl --wait 600000 "$@" > /dev/null 2>&1
