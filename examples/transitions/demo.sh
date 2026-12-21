#!/bin/sh
# Two synthetic balances in a local Rust mailbox. No wallet or solver required.
set -eu
CDPATH= cd "$(dirname "$0")/../.."
c=${RASPELC:-compiler/target/release/raspelc}
p=examples/transitions
umask 077
root=$(mktemp -d "${TMPDIR:-/tmp}/raspel-days.XXXXXXXX")
trap 'rm -rf "$root"' EXIT
trap 'exit 1' HUP INT TERM
d="$root/wallet"

# Quiet routine diagnostics. Keep any unexpected error visible.
runtime() {
    "$c" runtime "$@" 2>"$root/log" || { cat "$root/log" >&2; exit 1; }
}

printf '%s\n' 'The shop knows the balance is between 0 and 5.' \
    'At least two balances must remain possible for each day.' ''
printf '1\n' | runtime init --bounded --transition "$p/top-up.rpt" "$p/wallet.rpl" "$d"
runtime run "$d" yesterday "$p/at-least-2.ras"
[ "$(runtime read "$d" yesterday shop)" = false ]
printf '%s\n' 'Yesterday   Can you cover 2?   NO' 'Overnight   Balance may stay the same or increase.'
printf '4\n' | runtime advance "$d" 0
cp "$d/state.rruntime" "$root/before"
code=0
"$c" runtime run "$d" risky "$p/at-least-3.ras" >"$root/out" 2>"$root/log" || code=$?
[ "$code" -eq 1 ] && [ ! -s "$root/out" ] &&
    grep -Fxq 'DENIED | no release committed' "$root/log" &&
    cmp -s "$d/state.rruntime" "$root/before" || { cat "$root/log" >&2; exit 1; }
printf '%s\n' 'Today       Can you cover 3?   BLOCKED' \
    '            A YES followed by NO would pinpoint both balances at 2.'
runtime run "$d" today "$p/at-least-2.ras"
[ "$(runtime read "$d" today shop)" = true ]
[ "$(runtime read "$d" yesterday shop)" = false ]
printf '%s\n' 'Today       Can you cover 2?   YES' '' \
    'The shop can infer 0–1 yesterday and 2–5 today.' \
    'Raspel checked every possible answer pair before releasing one.'
