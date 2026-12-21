// Run locally with @ethereumjs/evm 10.1.2 and Node 24.
// EVM_WORKERS=4 node compare.mjs CORPUS BUILDS OUT [sample-per-op]
// BUILDS contains raw raspel.bin, solidity.bin and vyper.bin creation bytes.
// No RPC, signing, or chain deployment. Each measured call starts cold and
// reverts its entire outer checkpoint, including the sender nonce.
import { Common, Hardfork, Mainnet } from '@ethereumjs/common';
import { createEVM } from '@ethereumjs/evm';
import { bytesToBigInt, createAccount, createAddressFromBigInt } from '@ethereumjs/util';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { availableParallelism } from 'node:os';
import { join } from 'node:path';
import { isMainThread, parentPort, Worker, workerData } from 'node:worker_threads';

// The second corpus uses the exact two seeds and hashes in the Solana
// holdout report. Keep both choices pinned and reject any other input.
const source = process.env.FINANCE_DATASET ?? 'public';
assert.ok(['public','second'].includes(source), 'FINANCE_DATASET must be public or second');
const lanes = source === 'second' ? [
  ['accepted', 'full.csv', 'd41aabee770a5741bcd41d9d7f42a2514a3b979a10a2c4bbdc1127842d96be8b'],
  ['rejected', 'bad.csv', '1edee04c59adf0dbf62a7a0f7b6b26f9fe381c3adb7ebb39e5391152ad2f9365'],
] : [
  ['accepted', 'full.csv', '12f6deb263de36b2832c680dd93c91c6ef630eb840701dd64e9e162fc0191c0a'],
  ['rejected', 'bad.csv', 'f9fd103abda75faf08f4ba6de2e7fb02e1c1033acec9e239581b7ce272df98a4'],
];
const names = ['raspel', 'solidity', 'vyper'];
const sha = data => createHash('sha256').update(data).digest('hex');
const owner = createAddressFromBigInt((1n << 159n) + 0x12345678n);
const controller = BigInt(owner.toString());
const other = createAddressFromBigInt(0x12345678n);
const max = (1n << 64n) - 1n;
const initial = Array(6).fill(max);
const slots = Array.from({ length: 7 }, (_, i) => encode([BigInt(i)]));

function encode(values) {
  const data = Buffer.alloc(32 * values.length);
  for (let i = 0; i < values.length; i++) data.writeBigUInt64BE(BigInt(values[i]), i * 32 + 24);
  return data;
}

async function deploy(name, creation) {
  const common = new Common({ chain: Mainnet, hardfork: Hardfork.Cancun });
  const vm = await createEVM({ common });
  const db = vm.stateManager;
  await db.putAccount(owner, createAccount({ balance: 100n }));
  await db.putAccount(other, createAccount({ balance: 100n }));

  async function message(data, to, caller = owner, value = 0n) {
    const origin = caller === owner ? other : owner;
    const result = await vm.runCall({ data, to, caller, origin, value, gasLimit: 12_000_000n });
    await vm.journal.cleanup();
    db.originalStorageCache.clear();
    return result;
  }

  const { createdAddress: to, execResult: created } = await message(creation);
  assert.equal(created.exceptionError, undefined, name + ' deployment');
  assert.ok(to);
  const code = await db.getCode(to);
  assert.ok(code.length > 0 && code.length <= 24576);
  assert.ok(Buffer.from(code).equals(created.returnValue));
  const info = { creationBytes: creation.length, runtimeBytes: code.length,
    creationSHA256: sha(creation), runtimeSHA256: sha(code),
    deploymentExecutionGas: Number(created.executionGasUsed) };

  async function checkStorage(expected) {
    for (let i = 0; i < 7; i++) {
      const value = bytesToBigInt(await db.getStorage(to, slots[i]));
      assert.equal(value, i === 6 ? controller : expected[i], name + ' slot ' + i);
    }
    assert.equal((await db.getAccount(to)).balance, 0n);
  }

  async function invoke(data, result, prior, caller, value) {
    const { execResult: execution } = await message(data, to, caller, value);
    if (result) {
      assert.equal(execution.exceptionError, undefined, name + ' successful call');
      assert.ok(result.bytes.equals(execution.returnValue), name + ' six-word return');
    } else {
      assert.equal(execution.exceptionError?.error, 'revert', name + ' expected REVERT');
      assert.equal(execution.returnValue.length, 0, name + ' expected empty revert');
    }
    await checkStorage(result ? result.words : prior);
    return Number(execution.executionGasUsed); // Never subtract gasRefund.
  }

  // Unmeasured, sequential calls starting from genuine constructor state.
  // The first call stores a result, the second repeats it, and the
  // third replaces it. Each subsequent failure must leave that result intact.
  await checkStorage(Array(6).fill(0n));
  const withdrawal = (n, x, y) => encode([6, n, 9, 12, 3, x, y, 0, 0, 0]);
  const answer = (x, y) => {
    const words = [1n, x, y, 0n, 0n, 0n];
    return { words, bytes: encode(words) };
  };
  const data = withdrawal(2, 6, 8);
  const changed = answer(3n, 4n);
  await db.checkpoint();
  await invoke(data, answer(6n, 8n));
  await invoke(data, answer(6n, 8n));
  await invoke(withdrawal(1, 3, 4), changed);
  const malformed = [Buffer.alloc(0), data.subarray(0, 319),
    Buffer.concat([data, Buffer.alloc(1)]), Buffer.concat([data, Buffer.alloc(32)]),
    Buffer.alloc(320), withdrawal(2, 7, 8)];
  for (let i = 0; i < 10; i++) {
    const invalid = Buffer.from(data);
    invalid[32 * i + 23] = 1; // U64 overflow in each word, including unused ones.
    malformed.push(invalid);
  }
  for (const invalid of malformed) await invoke(invalid, null, changed.words);
  await invoke(data, null, changed.words, other);
  await invoke(data, null, changed.words, owner, 1n);
  for (let i = 0; i < 6; i++) {
    await db.checkpoint();
    const invalid = [...changed.words];
    invalid[i] = max + 1n;
    await db.putStorage(to, slots[i], Buffer.from('010000000000000000', 'hex'));
    await invoke(data, null, invalid);
    await db.revert();
  }
  await db.revert();
  await checkStorage(Array(6).fill(0n));
  info.fixtures = { sequentialSuccesses: 3, emptyReverts: malformed.length + 8 };

  // Initialize only the six output words, using canonical unpadded storage.
  // Slot 6 is the actual constructor-installed owner, never patched.
  for (const slot of slots.slice(0, 6)) await db.putStorage(to, slot, Buffer.alloc(8, 255));
  db.originalStorageCache.clear();
  await checkStorage(initial);
  async function measure(input, expected) {
    await db.checkpoint();
    try {
      return await invoke(input, expected, initial);
    } finally {
      await db.revert();
    }
  }
  const first = await measure(data, answer(6n, 8n));
  await checkStorage(initial);
  for (const slot of slots) {
    assert.equal(vm.journal.isWarmedStorage(to.bytes, slot), false, name + ' warm slot');
    assert.equal(db.originalStorageCache.peek(to.bytes, slot), undefined, name + ' stale original');
  }
  assert.equal(await measure(data, answer(6n, 8n)), first, name + ' cold replay gas');
  await checkStorage(initial);
  return { name, info, measure };
}

async function run({ builds, jobs }) {
  const contracts = await Promise.all(names.map(name => deploy(name, builds[name])));
  const batches = [];
  for (const { lane, op, lines } of jobs) {
    const values = new Uint32Array(lines.length * names.length);
    for (const [i, line] of lines.entries()) {
      const row = line.split(',').map(BigInt);
      assert.equal(row.length, lane === 'accepted' ? 17 : 11);
      assert.equal(row[0], BigInt(i));
      assert.equal(row[1], BigInt(op));
      const data = encode(row.slice(1, 11));
      const words = row.slice(11);
      const expected = words.length ? { words, bytes: encode(words) } : null;
      for (const [j, contract] of contracts.entries()) {
        try {
          values[i * names.length + j] = await contract.measure(data, expected);
        } catch (cause) {
          throw new Error(contract.name + ' ' + lane + ' operation=' + op + ' case=' + i, { cause });
        }
      }
    }
    batches.push({ lane, op, values });
  }
  return { builds: Object.fromEntries(contracts.map(c => [c.name, c.info])), batches };
}

function shard(data) {
  return new Promise((resolve, reject) => {
    const worker = new Worker(new URL(import.meta.url), { workerData: data });
    worker.once('message', resolve);
    worker.once('error', reject);
    worker.once('exit', code => { if (code) reject(new Error('worker exited ' + code)); });
  });
}

function stats(values) {
  values.sort((x, y) => x - y);
  const total = values.reduce((s, n) => s + n, 0);
  return { count: values.length, total, mean: total / values.length,
    minimum: values[0], p95: values[Math.ceil(0.95 * values.length) - 1], maximum: values.at(-1) };
}

function summarize(batches, out, lane) {
  const chosen = batches.filter(b => b.lane === lane).sort((a, b) => a.op - b.op);
  assert.deepEqual(chosen.map(b => b.op), Array.from({ length: 14 }, (_, i) => i + 1));
  const raw = ['operation,case,' + names.join(',')];
  const operations = {};
  const all = names.map(() => []);
  for (const { op, values } of chosen) {
    const group = names.map(() => []);
    for (let i = 0; i < values.length; i += names.length) {
      const row = [op, i / names.length];
      for (let j = 0; j < names.length; j++) {
        const gas = values[i + j];
        assert.ok(gas > 0);
        row.push(gas);
        group[j].push(gas);
        all[j].push(gas);
      }
      raw.push(row.join(','));
    }
    operations[op] = Object.fromEntries(names.map((name, j) => [name, stats(group[j])]));
  }
  const csv = raw.join('\n') + '\n';
  writeFileSync(join(out, lane + '.csv'), csv, { flag: 'wx' });
  const aggregate = Object.fromEntries(names.map((name, j) => [name, stats(all[j])]));
  console.log(lane, aggregate);
  return { rawSHA256: sha(csv), aggregate, operations };
}

async function main() {
  const [corpus, dir, out, samples = '10000', ...extra] = process.argv.slice(2);
  const n = Number(samples);
  assert.ok(out && !extra.length && Number.isInteger(n) && n >= 1 && n <= 10000,
    'node compare.mjs CORPUS BUILDS OUT [sample-per-op: 1..10000]');
  const workers = Number(process.env.EVM_WORKERS ?? Math.min(4, availableParallelism()));
  assert.ok(Number.isInteger(workers) && workers >= 1 && workers <= 14, 'EVM_WORKERS must be 1..14');
  const builds = Object.fromEntries(names.map(name => [name, readFileSync(join(dir, name + '.bin'))]));
  const queues = Array.from({ length: workers }, () => []);
  for (const [lane, file, digest] of lanes) {
    const data = readFileSync(join(corpus, file));
    assert.equal(sha(data), digest, file);
    const lines = data.toString().trimEnd().split('\n');
    assert.equal(lines.length, 140000);
    for (let i = 0; i < 14; i++) {
      queues[i % workers].push({ lane, op: i + 1, lines: lines.slice(i * 10000, i * 10000 + n) });
    }
  }
  mkdirSync(out);
  const results = await Promise.all(queues.map(jobs => shard({ builds, jobs })));
  for (const r of results) assert.deepEqual(r.builds, results[0].builds);
  const batches = results.flatMap(r => r.batches);
  const pkg = new URL('../../package.json', import.meta.resolve('@ethereumjs/evm'));
  const summary = {
    node: process.version, ethereumjsEVM: JSON.parse(readFileSync(pkg)).version,
    hardfork: 'cancun', casesPerOperation: n, workers,
    measurement: 'Local runCall execution gas only, cold slots, no intrinsic gas or refund deduction',
    prestate: 'slots 0..5 = U64::MAX, slot 6 = constructor owner',
    corpus: Object.fromEntries(lanes.map(([, file, hash]) => [file, hash])),
    builds: results[0].builds,
  };
  for (const [lane] of lanes) summary[lane] = summarize(batches, out, lane);
  writeFileSync(join(out, 'summary.json'), JSON.stringify(summary, null, 2) + '\n', { flag: 'wx' });
}

if (isMainThread) await main();
else parentPort.postMessage(await run(workerData));
