#!/bin/bash
# until.sh PATTERN SECS CMD...: runs CMD (e.g. QEMU, which does not exit when
# the kernel is done), stops it when a line of its output matches PATTERN
# (exit 0) or after SECS seconds (exit 124), then prints its output.
pat=$1 secs=$2; shift 2
log=$(mktemp); trap 'rm -f "$log"' EXIT
setsid "$@" > "$log" 2>&1 < /dev/null &
pid=$! end=$((SECONDS + secs)) rc=124
while kill -0 $pid 2>/dev/null && [ $SECONDS -lt $end ]; do
  if grep -q -E "$pat" "$log"; then rc=0; break; fi
  sleep 0.2
done
grep -q -E "$pat" "$log" && rc=0
kill -- -$pid 2>/dev/null; wait $pid 2>/dev/null
cat "$log"
exit $rc
