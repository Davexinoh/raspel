#!/bin/sh
# Offline, synthetic wallet disclosure. No RPC, account, keys or payments.
set -eu
CDPATH= cd "$(dirname "$0")/../.."
c=${RASPELC:-compiler/target/release/raspelc}
p=examples/zcash
umask 077
root=$(mktemp -d "${TMPDIR:-/tmp}/raspel-zec.XXXXXXXX")
trap 'rm -rf "$root"' EXIT
trap 'exit 1' HUP INT TERM
state="$root/wallet"
# Illustrative private allocation of 1.1 ZEC, transmitted only to the local host.
printf '110000000\n' | "$c" runtime init --require-capabilities "$p/wallet.rpl" "$state"

expect_denied() {
    cp "$state/state.rruntime" "$root/before"
    code=0
    "$c" runtime run "$state" "$1" "$p/$1.ras" --specialize-known --grant "$2" >"$root/out" 2>"$root/log" || code=$?
    cat "$root/log" >&2
    [ "$code" -eq 1 ] && [ ! -s "$root/out" ] && grep -Fxq 'DENIED | no release committed' "$root/log" &&
        cmp -s "$root/before" "$state/state.rruntime" || exit 1
    printf '%s blocked. No change to the wallet history.\n' "$1"
}

"$c" runtime run "$state" order "$p/order.ras" --grant checkout
answer=$("$c" runtime read "$state" order shop)
[ "$answer" = true ]
printf 'Shop / 1 ZEC / %s\n' "$answer"
expect_denied upgrade quote
"$c" runtime run "$state" deposit "$p/deposit.ras" --specialize-known --grant quote
answer=$("$c" runtime read "$state" deposit booking)
[ "$answer" = false ]
printf 'Booking / 2 ZEC / %s\n' "$answer"
expect_denied raw checkout
