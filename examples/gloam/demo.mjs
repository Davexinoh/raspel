// Run with Node 24. Optionally pass a trusted local SDK privacy.ts module.
// No RPC, wallet or transaction construction. All quotes are synthetic.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { resolve } from 'node:path';

const compiler = process.env.RASPELC || 'compiler/target/release/raspelc';
const dir = fileURLToPath(new URL('.', import.meta.url));
function compile(...args) {
  const result = spawnSync(compiler, args, { encoding: 'utf8' });
  if (result.error) throw result.error;
  return result;
}
const reviewed = compile('prove', dir + 'size.rpl', dir + 'floor.ras');
const blocked = compile('prove', dir + 'size.rpl', dir + 'tight.ras');
assert.equal(reviewed.status, 0, reviewed.stderr);
assert.equal(blocked.status, 1, blocked.stderr);
assert.match(blocked.stdout + blocked.stderr, /DENY chain/);

// The source proof describes a single field under fixed public metadata.
// Check the actual proposed public word too, before any wallet signing.
function preflight(mode, proposed) {
  if (mode !== 'max' || proposed !== 1n) throw new Error('minimum refused');
  return proposed;
}
const quote = process.argv[2]
  ? (await import(pathToFileURL(resolve(process.argv[2])))).publicAmountOutMin
  : (amount, mode) => mode === 'max' ? 1n : amount * 9500n / 10000n;
for (const amount of [100n, 200n, 987654321n]) {
  assert.equal(preflight('max', quote(amount, 'max')), 1n);
  assert.throws(() => preflight('slippage', quote(amount, 'slippage', 500)), /refused/);
  assert.throws(() => preflight('max', quote(amount, 'slippage', 500)), /refused/);
}
assert.throws(() => preflight('slippage', 1n), /refused/);
console.log('Checked the constant floor and blocked variable minima on three synthetic quotes.');
