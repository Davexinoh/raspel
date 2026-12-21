import assert from 'node:assert/strict';
import { once } from 'node:events';
import { request } from 'node:http';
import { test } from 'node:test';
import { createReserveServer } from './server.mjs';

const start = { action: 'start', limit: 215, first: 180, second: 240 };

async function open(t) {
  const server = createReserveServer();
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => new Promise(resolve => server.close(resolve)));
  const origin = `http://127.0.0.1:${server.address().port}`;

  function call(body, { status = 200, headers = {}, path, method } = {}) {
    const post = body !== undefined;
    const url = origin + (path ?? (post ? '/api/action' : '/api/state'));
    const defaults = post ? { Origin: origin, 'Content-Type': 'application/json' } : {};
    return new Promise((resolve, reject) => {
      const req = request(url, {
        method: method ?? (post ? 'POST' : 'GET'), headers: { ...defaults, ...headers },
      }, res => {
        let text = '';
        res.setEncoding('utf8');
        res.on('data', chunk => { text += chunk; });
        res.on('end', () => resolve({ res, text }));
        res.on('error', reject);
      });
      req.on('error', reject);
      req.end(typeof body === 'string' ? body : JSON.stringify(body));
    }).then(({ res, text }) => {
      assert.equal(res.statusCode, status, text);
      assert.equal(res.headers['cache-control'], 'no-store');
      assert.match(res.headers['content-security-policy'], /frame-ancestors 'none'/);
      assert.equal(res.headers['access-control-allow-origin'], undefined);
      assert.doesNotMatch(text, /\b215\b|\.rruntime|raspel-reserve-/);
      const data = JSON.parse(text);
      if (status !== 200) {
        assert.deepEqual(Object.keys(data), ['error']);
        assert.equal(typeof data.error, 'string');
      } else if (data !== null) {
        assert.deepEqual(Object.keys(data).sort(), ['first', 'history', 'protect', 'second', 'sources']);
        assert.deepEqual(Object.keys(data.sources).sort(), ['match', 'partner', 'rules', 'store']);
      }
      return data;
    });
  }
  return call;
}

test('store, denied upgrade, price match and a fresh operation reusing history', async t => {
  const call = await open(t);
  assert.equal(await call(), null);
  await call({ action: 'store' }, { status: 409 });
  const session = await call(start);
  assert.deepEqual(session.history, []);
  assert.equal(session.first, 180);
  assert.equal(session.second, 240);
  const history = [];
  for (const [action, price, recipient, allowed, answer, reused] of [
    ['store', 180, 'store', true, true, false],
    ['partner', 240, 'partner', false, null, false],
    ['match', 180, 'partner', true, true, false],
    ['match', 180, 'partner', true, true, true],
  ]) {
    history.push({ action, price, recipient, allowed, answer, reused });
    assert.deepEqual((await call({ action })).history, history);
  }
  assert.deepEqual(await call(), { ...session, history });
});

test('a negative answer spends the shared budget, reset replaces that history', async t => {
  const call = await open(t);
  await call(start);
  assert.deepEqual((await call({ action: 'partner' })).history[0], {
    action: 'partner', price: 240, recipient: 'partner', allowed: true, answer: false, reused: false,
  });
  for (const action of ['store', 'match']) {
    const row = (await call({ action })).history.at(-1);
    assert.equal(row.allowed, false);
    assert.equal(row.answer, null);
  }
  assert.deepEqual((await call(start)).history, []);
  assert.equal((await call({ action: 'store' })).history[0].answer, true);
});

test('one-pass substitution handles swapped prices and equal offers', async t => {
  const call = await open(t);
  const { sources } = await call({ ...start, first: 240, second: 180 });
  assert.match(sources.rules, /original = limit >= 240/);
  assert.match(sources.rules, /upgrade = limit >= 180/);
  assert.match(sources.store, /fits\(limit, 240\)/);
  assert.match(sources.match, /fits\(limit, 240\)/);
  assert.match(sources.partner, /fits\(limit, 180\)/);
  assert.equal((await call({ action: 'store' })).history[0].answer, false);
  for (const [limit, price, answer] of [[0, 1, false], [500, 500, true]]) {
    await call({ action: 'start', limit, first: price, second: price, protect: false });
    for (const action of ['store', 'partner', 'match']) {
      const row = (await call({ action })).history.at(-1);
      assert.equal(row.allowed, true);
      assert.equal(row.answer, answer);
    }
  }
});

test('invalid origins, types, actions and prices leave the original state intact', async t => {
  const call = await open(t);
  const session = await call(start);
  await call(start, { headers: { Origin: 'https://elsewhere.example' }, status: 403 });
  await call(start, { headers: { Host: 'localhost' }, status: 403 });
  await call(undefined, { method: 'POST', path: '/api/action', status: 403 });
  await call(undefined, { headers: { Host: 'localhost' }, status: 403 });
  await call(undefined, { path: '/server.mjs', status: 404 });
  await call(start, { headers: { 'Content-Type': 'text/plain' }, status: 415 });
  await call('x'.repeat(1025), { status: 413 });
  for (const bad of ['{', null, [], {}, { action: 'rules' }, { action: 'store', limit: 10 },
    { ...start, protect: 'false' }, { ...start, limit: -1 }, { ...start, limit: 501 }, { ...start, first: 0 },
    { ...start, first: 1.5 }, { ...start, second: 501 }, { ...start, second: '180' },
  ]) await call(bad, { status: 400 });
  assert.deepEqual(await call(), session);
});

test('the protected policy covers both possible answers, including the two boundary cuts', async t => {
  const call = await open(t);
  for (const price of [1, 50, 51, 450, 451, 500]) {
    for (const limit of [0, 500]) {
      const view = await call({ ...start, first: price, limit });
      assert.equal(view.protect, true);
      assert.match(view.sources.rules, /^retain network 51 values of limit;$/m);
      const result = (await call({ action: 'store' })).history[0];
      // Independent oracle for the number of legal limits on either side.
      const sizes = [0, 0];
      for (let x = 0; x <= 500; x++) sizes[Number(x >= price)]++;
      const safe = Math.min(...sizes) >= 51;
      assert.equal(result.allowed, safe);
      assert.equal(result.answer, safe ? limit >= price : null);
      if (!safe) assert.equal((await call({ action: 'partner' })).history[1].allowed, true);
    }
  }
});

test('published retention rule keeps the floor after a denial and a price match', async t => {
  const call = await open(t);
  const prices = { ...start, limit: 500, first: 450, second: 500 };
  const base = await call({ ...prices, protect: false });
  assert.doesNotMatch(base.sources.rules, /\bretain\b/);
  assert.equal((await call({ action: 'partner' })).history[0].answer, true);

  const view = await call(prices);
  assert.ok(view.sources.rules.startsWith(base.sources.rules));
  assert.equal(view.sources.rules.slice(base.sources.rules.length).trim(), 'retain network 51 values of limit;');
  const limits = Array.from({ length: 501 }, (_, i) => i);
  for (const [action, answer, count] of [
    ['partner', null, 501],
    ['store', true, 51],
    ['partner', null, 51],
    ['match', true, 51],
  ]) {
    const { history } = await call({ action });
    assert.equal(history.at(-1).answer, answer);
    assert.equal(history.at(-1).allowed, answer !== null);
    // Independently recover the possible limits from committed answers only.
    const remaining = limits.filter(value =>
      history.every(row => !row.allowed || (value >= row.price) === row.answer));
    assert.equal(remaining.length, count);
  }
  assert.equal((await call()).sources.rules, view.sources.rules);
});
