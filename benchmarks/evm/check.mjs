// Integration test for raw runtime code, with no deployment or network calls.
import { createEVM } from '@ethereumjs/evm';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const compiler = process.env.RASPELC || 'compiler/target/release/raspelc';
const vm = await createEVM();
const dir = mkdtempSync(join(tmpdir(), 'raspel-evm-'));
const fields = 'input a: Int; input b: Int; input useA: Bool; input unused: Bool;';
const policy = fields + `
assume a != 7;
assume b != 9;
observer chain budget 0;
knows chain a;
knows chain b;
knows chain useA;
knows chain unused;`;
const program = fields + `
let chosen = if useA { a } else { b };
let other = if !useA { a } else { b };
let inside = chosen >= 0 && chosen < 9223372036854775807;
reveal if inside { chosen > other || chosen == 0 } else { chosen <= other } to chain;`;

function word(value) {
  return Buffer.from(BigInt.asUintN(256, value).toString(16).padStart(64, '0'), 'hex');
}
const encode = (...fields) => Buffer.concat(fields.map(word));

try {
  const rules = join(dir, 'public.rpl');
  const source = join(dir, 'decision.ras');
  const out = join(dir, 'decision.evm');
  writeFileSync(rules, policy);
  writeFileSync(source, program);
  execFileSync(compiler, ['evm', rules, source, '-o', out], { stdio: 'inherit' });
  const code = readFileSync(out);
  const execute = (data, value = 0n) => vm.runCode({ code, data, value, gasLimit: 1_000_000n });
  const min = -(1n << 63n);
  const max = (1n << 63n) - 1n;
  const cases = [min, -1n, 0n, 1n, 7n, 9n, max - 1n, max];
  let count = 0;
  for (const a of cases) for (const b of cases) for (const useA of [0n, 1n]) {
    const [x, y] = useA ? [a, b] : [b, a];
    const predicate = x >= 0n && x < max ? x > y || x === 0n : x <= y;
    const expected = a !== 7n && b !== 9n && predicate;
    const result = await execute(encode(a, b, useA, 1n));
    assert.equal(result.exceptionError, undefined);
    assert.deepEqual(Buffer.from(result.returnValue), word(BigInt(expected)), [a, b, useA].join(','));
    count++;
  }

  const valid = encode(-1n, 1n, 1n, 0n);
  const invalid = [
    [Buffer.alloc(0)], [valid.subarray(1)], [Buffer.concat([valid, word(0n)])],
    [encode(max + 1n, 0n, 0n, 0n)], [encode(0n, min - 1n, 0n, 0n)],
    [encode(0n, 0n, 2n, 0n)], [encode(0n, 0n, 1n, 1n << 255n)], [valid, 1n],
  ];
  for (const [data, value] of invalid) {
    const result = await execute(data, value);
    assert.equal(result.exceptionError?.error, 'revert');
    assert.equal(result.returnValue.length, 0);
  }
  console.log(`EthereumJS passed ${count} decisions and ${invalid.length} reverts (${code.length} runtime bytes).`);
} finally {
  rmSync(dir, { recursive: true, force: true });
}
