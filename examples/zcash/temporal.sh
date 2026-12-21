#!/bin/sh
# Check all modeled histories. No balances, mail, Z3 or network required.
set -eu
CDPATH= cd "$(dirname "$0")/../.."
c=${RASPELC:-compiler/target/release/raspelc}
p=examples/zcash
umask 077
tmp=$(mktemp -d "${TMPDIR:-/tmp}/raspel-top-up.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
export RASPEL_Z3="$tmp/no-solver"
start() {
    "$c" session init --bounded --transition "$p/top-up.rpt" "$p/wallet.rpl" "$1"
}
h="$tmp/joint"
printf 'Control | booking asks about 1.2 ZEC after a top-up, without a prior quote\n'
start "$tmp/control" >/dev/null
"$c" session advance "$tmp/control" >/dev/null
"$c" session step "$tmp/control" "$p/upgrade.ras"

printf '\nDay 1 | shop asks about 1 ZEC\n'
start "$h"
"$c" session step "$h" "$p/order.ras"
printf '\nDay 2 | allocation stays level or rises\n'
"$c" session advance "$h"
printf 'Booking asks about 1.2 ZEC again, this time with the shop in the history\n'
cp "$h/history.rsession" "$tmp/before"
code=0
"$c" session step "$h" "$p/upgrade.ras" || code=$?
[ "$code" -eq 1 ] && cmp -s "$tmp/before" "$h/history.rsession" || exit 1
printf 'YES then NO would leave 20,000,000 possible values for each day. Policy minimum is 50,000,000.\n'
printf '\nBooking asks about 2 ZEC instead\n'
"$c" session step "$h" "$p/deposit.ras"
