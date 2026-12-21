// Trusted single-user demo. The public session view never stores the private limit.
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const here = import.meta.dirname;
const compiler = process.env.RASPELC || resolve(here, '../../compiler/target/release/raspelc');
const assets = new Map([
  ['/', ['index.html', 'text/html; charset=utf-8']],
  ['/app.js', ['app.js', 'text/javascript; charset=utf-8']],
  ['/style.css', ['style.css', 'text/css; charset=utf-8']],
  ['/mark.svg', ['../../brand/logo/raspel-symbol-light.svg', 'image/svg+xml']],
]);
const files = { rules: 'rules.rpl', store: 'store.ras', partner: 'partner.ras', match: 'match.ras' };

// Keep a whole action synchronous so a second tab cannot replace the directory
// between a successful commit and its mailbox read. Never expose CLI diagnostics.
function runtime(args, input) {
  const result = spawnSync(compiler, ['runtime', ...args], {
    input, encoding: 'utf8', timeout: 15_000, killSignal: 'SIGKILL', maxBuffer: 128 * 1024,
  });
  if (result.error || result.status !== 0) {
    if (!result.error && args[0] === 'run' && result.status === 1 && !result.stdout &&
        result.stderr.trim() === 'DENIED | no release committed') return null;
    throw new Error('Runtime unavailable');
  }
  return result;
}

function start({ first, second, limit, protect = true }) {
  const root = mkdtempSync(join(tmpdir(), 'raspel-reserve-'));
  const dir = join(root, 'runtime');
  const sources = {};
  try {
    for (const [name, file] of Object.entries(files)) {
      const text = readFileSync(join(here, file), 'utf8');
      sources[name] = text.replace(/\b(?:180|240)\b/g, n => String(n === '180' ? first : second));
      if (name === 'rules' && protect) sources.rules += readFileSync(join(here, 'protect.rpl'), 'utf8');
      writeFileSync(join(root, file), sources[name], { mode: 0o600 });
    }
    runtime(['init', join(root, files.rules), dir], `${limit}\n`);
    return { root, dir, next: 0, view: { first, second, protect, history: [], sources } };
  } catch (error) {
    rmSync(root, { recursive: true, force: true });
    throw error;
  }
}

function release(session, action) {
  const { root, dir, view } = session;
  const id = `offer${++session.next}`;
  const price = action === 'partner' ? view.second : view.first;
  const recipient = action === 'store' ? 'store' : 'partner';
  const result = runtime(['run', dir, id, join(root, files[action]), '--specialize-known']);
  let answer = null;
  if (result) {
    const { stdout } = runtime(['read', dir, id, recipient]);
    if (stdout !== 'true\n' && stdout !== 'false\n') throw new Error('Invalid answer');
    answer = stdout === 'true\n';
  }
  const reused = result !== null && /^PERSISTENT \| reused=1\b/m.test(result.stderr);
  view.history.push({ action, price, recipient, allowed: result !== null, answer, reused });
}

function valid(body) {
  if (!body || typeof body !== 'object' || Array.isArray(body)) return false;
  const count = Object.keys(body).length;
  if (body.action !== 'start') {
    return count === 1 && ['store', 'partner', 'match'].includes(body.action);
  }
  const dollars = (value, min) => Number.isInteger(value) && value >= min && value <= 500;
  const shape = Object.hasOwn(body, 'protect') ? count === 5 && typeof body.protect === 'boolean' : count === 4;
  return shape && dollars(body.limit, 0) && dollars(body.first, 1) && dollars(body.second, 1);
}

function json(res, code, data) {
  res.writeHead(code, { 'Content-Type': 'application/json; charset=utf-8' });
  res.end(JSON.stringify(data));
}

export function createReserveServer() {
  let session;
  function cleanup() {
    if (session) rmSync(session.root, { recursive: true, force: true });
    session = undefined;
  }
  const server = createServer(async (req, res) => {
    res.setHeader('Cache-Control', 'no-store');
    res.setHeader('Content-Security-Policy', [
      "default-src 'self'", "style-src 'self'", "frame-ancestors 'none'",
      "object-src 'none'", "base-uri 'none'", "form-action 'none'",
    ].join('; '));
    res.setHeader('Cross-Origin-Resource-Policy', 'same-origin');
    res.setHeader('X-Content-Type-Options', 'nosniff');
    const fail = (code, error) => json(res, code, { error });
    const host = `127.0.0.1:${req.socket.localPort}`;
    const origin = req.headers.origin;
    if (req.headers.host !== host || ((req.method === 'POST' || origin !== undefined) &&
        origin !== `http://${host}`)) return fail(403, 'Invalid origin');

    if (req.method === 'GET') {
      if (req.url === '/api/state') return json(res, 200, session?.view ?? null);
      const asset = assets.get(req.url);
      if (!asset) return fail(404, 'Not found');
      try {
        const data = readFileSync(join(here, asset[0]));
        res.writeHead(200, { 'Content-Type': asset[1] });
        return res.end(data);
      } catch {
        return fail(404, 'Asset unavailable');
      }
    }
    if (req.method !== 'POST' || req.url !== '/api/action') return fail(404, 'Not found');
    if (!/^application\/json(?:\s*;\s*charset=utf-8)?$/i.test(req.headers['content-type'] ?? '')) {
      return fail(415, 'Expected JSON');
    }

    let body;
    try {
      let bytes = 0;
      const chunks = [];
      for await (const chunk of req) {
        bytes += chunk.length;
        if (bytes > 1024) return fail(413, 'Request too large');
        chunks.push(chunk);
      }
      body = JSON.parse(Buffer.concat(chunks).toString('utf8'));
    } catch {
      return fail(400, 'Invalid JSON');
    }
    if (!valid(body)) return fail(400, 'Invalid action or prices');
    try {
      if (body.action === 'start') {
        const fresh = start(body);
        cleanup();
        session = fresh;
      } else {
        if (!session) return fail(409, 'Start a session first');
        release(session, body.action);
      }
      return json(res, 200, session.view);
    } catch {
      return fail(503, 'Could not complete the Raspel operation');
    }
  });
  process.once('exit', cleanup);
  server.once('close', () => {
    process.off('exit', cleanup);
    cleanup();
  });
  return server;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const server = createReserveServer();
  server.listen(Number(process.env.PORT ?? 0), '127.0.0.1', () => {
    console.log(`http://127.0.0.1:${server.address().port}`);
  });
  for (const signal of ['SIGINT', 'SIGTERM', 'SIGHUP']) {
    process.once(signal, () => process.exit(0));
  }
}
