// Run from the repository root with a fresh output directory.
import solc from 'solc';
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { join } from 'node:path';

const out = process.argv[2];
const runs = Number(process.env.SOLC_RUNS ?? 200);
assert.ok(Number.isSafeInteger(runs) && runs >= 1 && runs <= 0xffffffff, 'invalid SOLC_RUNS');
const src = 'benchmarks/evm/finance/';
const vyper = process.env.VYPER || 'vyper';
assert.match(solc.version(), /^0\.9\.0\+/);
assert.match(execFileSync(vyper, ['--version'], { encoding: 'utf8' }), /^0\.4\.3\+/);
mkdirSync(out);
const input = {
  language: 'Solidity',
  sources: { 'Finance.sol': { content: readFileSync(src + 'Finance.sol', 'utf8') } },
  settings: {
    viaIR: true, optimizer: { enabled: true, runs }, evmVersion: 'cancun',
    metadata: { bytecodeHash: 'none', appendCBOR: false },
    outputSelection: { '*': { '*': ['evm.bytecode.object'] } },
  },
};
const compiled = JSON.parse(solc.compile(JSON.stringify(input)));
for (const item of compiled.errors || []) {
  if (item.severity === 'error') throw new Error(item.formattedMessage);
}
const solidity = compiled.contracts['Finance.sol'].Finance.evm.bytecode.object;
const vy = execFileSync(vyper, ['-O', 'gas', '--evm-version', 'cancun', '--no-bytecode-metadata',
  '-f', 'bytecode', src + 'Finance.vy'], { encoding: 'utf8' }).trim();
assert.match(vy, /^0x(?:[\da-f]{2})+$/i);
writeFileSync(join(out, 'vyper.bin'), Buffer.from(vy.slice(2), 'hex'));
writeFileSync(join(out, 'solidity.bin'), Buffer.from(solidity, 'hex'));
const program = readFileSync('examples/finance/full.ras', 'utf8').replace('mut owned {', 'mut owned signer {');
const file = join(out, 'finance.ras');
writeFileSync(file, program);
execFileSync(process.env.RASPELC || 'compiler/target/release/raspelc',
  ['state', 'evm', file, '-o', join(out, 'raspel.bin')], { stdio: 'inherit' });
