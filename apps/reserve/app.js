'use strict';

const $ = selector => document.querySelector(selector);
const all = selector => [...document.querySelectorAll(selector)];
const settings = $('#settings');
let session;
let busy = false;

function element(name, text) {
  const node = document.createElement(name);
  node.textContent = text;
  return node;
}

// Explain committed Boolean answers to the operator. This projection
// never decides whether a new offer is allowed. Only raspelc can do that.
function draw(lo, hi) {
  const count = hi - lo + 1;
  $('#range').textContent = lo === hi ? '$' + lo : '$' + lo + ' – $' + hi;
  $('#count').textContent = count === 1 ? 'One exact limit inferred' : count + ' possible spending limits';
  const chart = $('#chart');
  chart.replaceChildren();
  chart.setAttribute('aria-label', 'Possible spending limits from ' + lo + ' to ' + hi + ' dollars');
  function svg(name, attrs, text = '') {
    const node = document.createElementNS('http://www.w3.org/2000/svg', name);
    for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, v);
    node.textContent = text;
    chart.append(node);
  }
  const x = n => 3 + n * 594 / 500;
  // Each of 100 marks represents a bin of adjacent limits. The last includes 500.
  for (let i = 0; i < 100; i++) {
    const left = 5 * i;
    const possible = left <= hi && (i === 99 ? 500 : left + 4) >= lo;
    svg('rect', { x: x(left) + 0.8, y: 10, width: 4.35, height: 66,
      fill: possible ? '#8797ff' : '#545963' });
  }
  for (let n = 0; n <= 500; n += 100) {
    svg('path', { d: 'M' + x(n) + ' 80v7', stroke: '#a2a9b4' });
    svg('text', { x: x(n), y: 108, fill: '#d5d9e0', 'font-size': 17,
      'text-anchor': n === 0 ? 'start' : n === 500 ? 'end' : 'middle' }, '$' + n);
  }
}

// Each distinct threshold splits the possible joint answers into dollar ranges.
function smallestGroup(used, price) {
  const cuts = [...new Set(used.map(row => row.price).concat(price))].sort((a, b) => a - b);
  let lower = 0, smallest = 501;
  for (const cut of cuts) {
    smallest = Math.min(smallest, cut - lower);
    lower = cut;
  }
  return Math.min(smallest, 501 - lower);
}

function explain(last, used, lo, hi) {
  const notice = $('#notice');
  const summary = $('.caption');
  const smallest = last && !last.allowed && session.protect ? smallestGroup(used, last.price) : null;
  summary.classList.toggle('no', Boolean(last && !last.allowed));
  summary.textContent = !last ? 'Both shops share one bit of disclosure.' :
    (last.allowed ? (last.answer ? 'Allowed · Yes, it fits' : 'Allowed · No, over limit') : 'Blocked · No answer sent');
  notice.classList.toggle('blocked', Boolean(last && !last.allowed));
  if (!last) {
    notice.textContent = 'Start with the store, then try the partner’s alternative. Watch what the two shops could learn together.';
  } else if (smallest !== null && smallest < 51) {
    notice.textContent = 'Blocked. One possible outcome would leave the shops with ' +
      (smallest === 1 ? 'just one exact limit' : 'only ' + smallest + ' possible limits') +
      '. Raspel requires at least 51 possibilities after every answer.';
  } else if (!last.allowed) {
    const [a,b] = [session.first, session.second].sort((x,y) => x-y);
    const band = (start, end) => start === end ? '$' + start : '$' + start + '–$' + end;
    notice.textContent = 'Blocked. The shops could distinguish three groups (' +
      [band(0,a-1), band(a,b-1), band(b,500)].join(', ') +
      '). Their shared budget permits only two.';
  } else if (lo === hi) {
    notice.textContent = 'This answer identifies the exact limit. A one-bit policy bounds the number of outcomes. Even one of those outcomes can single someone out.';
  } else if (used.length === 1) {
    const answer = last.answer ? 'at least $' + last.price : 'less than $' + last.price;
    notice.textContent = 'The ' + last.recipient + ' learned that the limit is ' + answer +
      '. Try another price to see whether the shops could narrow it further.';
  } else {
    notice.textContent = 'Allowed. This answer leaves the range unchanged for the two shops together.' +
      (last.reused ? ' Every affected observer already knew enough to derive it. Raspel reused the earlier proof.' :
        ' The recipient learned something the pair already knew.');
  }
}

function render() {
  const {first, second, history} = session;
  const used = history.filter(entry => entry.allowed);
  let lo = 0, hi = 500;
  for (const {price,answer} of used) {
    if (answer) lo = Math.max(lo, price);
    else hi = Math.min(hi, price - 1);
  }
  draw(lo, hi);
  $('#floor').textContent = session.protect ? '51-value minimum' : 'Bit budget only';
  $('#usage').textContent = (used.length ? 1 : 0) + ' / 1 bit used';
  for (const button of all('[data-action]')) {
    button.querySelector('strong').textContent = '$' + (button.dataset.action === 'partner' ? second : first);
  }
  const n = history.length;
  $('#attempts').textContent = n === 0 ? 'No requests' : n + (n === 1 ? ' request' : ' requests');
  explain(history.at(-1), used, lo, hi);
  const entries = $('#entries');
  entries.replaceChildren();
  for (const [i,entry] of history.entries()) {
    const row = document.createElement('li');
    const verdict = element('span', entry.allowed ? 'Allowed' : 'Blocked');
    verdict.className = entry.allowed ? 'yes' : 'no';
    const shop = entry.recipient === 'store' ? 'Store' : 'Partner';
    row.append(element('span', String(i + 1).padStart(2, '0')),
      element('span', shop + ' · $' + entry.price), verdict,
      element('span', entry.allowed ? (entry.answer ? 'Yes, it fits' : 'No, over limit') : 'No answer sent'));
    entries.prepend(row);
  }
}

async function request(payload) {
  const res = payload ? await fetch('/api/action', {
    method: 'POST', headers: {'Content-Type':'application/json'}, body: JSON.stringify(payload)
  }) : await fetch('/api/state');
  const data = await res.json();
  if (!res.ok) throw new Error(data.error);
  return data;
}

async function update(payload) {
  if (busy) return;
  busy = true;
  const controls = all('[data-action],#configure,#source,#settings button');
  const focused = document.activeElement;
  controls.forEach(button => button.disabled = true);
  $('#failure').hidden = true;
  try {
    session = await request(payload);
    const initial = !session;
    if (initial) session = await request({action:'start', limit:215, first:180, second:240});
    $('#status').textContent = 'Local runtime';
    $('#status').classList.add('live');
    render();
    if (initial) $('#notice').prepend('The example uses a $215 limit. ');
  } catch {
    $('#status').textContent = 'Unavailable';
    $('#status').classList.remove('live');
    $('#failure').textContent = 'Could not confirm the runtime state. Check the compiler and Z3, then reload before trying again.';
    $('#failure').hidden = false;
    session = null;
  } finally {
    busy = false;
    controls.forEach(button => button.disabled = !session);
    if (focused?.matches('[data-action]')) focused.focus({preventScroll:true});
  }
}

for (const button of all('[data-action]')) {
  button.onclick = () => update({action:button.dataset.action});
}
$('#configure').onclick = () => {
  settings.elements.protect.checked = session.protect;
  settings.elements.first.value = session.first;
  settings.elements.second.value = session.second;
  $('#setup').showModal();
  settings.elements.limit.focus();
};
settings.onsubmit = event => {
  event.preventDefault();
  const values = Object.fromEntries([...new FormData(settings)].map(([k,v]) => [k, Number(v)]));
  values.protect = settings.elements.protect.checked;
  $('#setup').close();
  update({action:'start', ...values});
};
$('#setup').onclose = () => settings.reset();
for (const button of all('.close')) button.onclick = () => button.closest('dialog').close();

function showFile(key) {
  for (const b of all('[data-file]')) b.setAttribute('aria-pressed', String(b.dataset.file === key));
  const code = $('#listing');
  code.replaceChildren();
  session.sources[key].split(/\b(input|fn|assume|let|allow|retain|values|of|observer|coalition|budget|reveal|to|Int|Bool)\b/)
    .forEach((text, i) => code.append(i % 2 ? element('b', text) : document.createTextNode(text)));
}
$('#source').onclick = () => {
  showFile(session.history.at(-1)?.action || 'rules');
  $('#code').showModal();
};
for (const tab of all('[data-file]')) tab.onclick = () => showFile(tab.dataset.file);
update();
