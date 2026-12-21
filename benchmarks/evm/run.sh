#!/bin/sh
# Keep VM packages, npm's cache and test outputs out of the checkout.
set -eu
CDPATH= cd "$(dirname "$0")/../.."
tmp=$(mktemp -d "${TMPDIR:-/tmp}/raspel-evm.XXXXXXXX")
trap 'rm -r "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
cp benchmarks/evm/check.mjs benchmarks/evm/state.mjs "$tmp/"
npm install --prefix "$tmp" --cache "$tmp/cache" --ignore-scripts --no-save \
    --no-audit --no-fund @ethereumjs/evm@10.1.2 @ethereumjs/util@10.2.0
node "$tmp/check.mjs"
node "$tmp/state.mjs"
