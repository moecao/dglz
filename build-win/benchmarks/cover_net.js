// Records per-image network timing (via CDP Network domain) after a cold start. Usage: node cover_net.js <exe>
const { spawn, execSync } = require('child_process');
const http = require('http');
const exe = process.argv[2];
const sleep = ms => new Promise(r => setTimeout(r, ms));
const get = u => new Promise((res, rej) => http.get(u, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => res(b)); }).on('error', rej));
const kill = () => { try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {} };
(async () => {
  kill(); await sleep(1500);
  if (process.env.COLD === '1') { try { require('fs').rmSync(require('path').join(process.env.APPDATA, 'com.siyecao.tv', 'covercache'), { recursive: true, force: true }); } catch (e) {} }
  spawn(exe, [], { stdio: 'ignore' });
  let page = null;
  for (let i = 0; i < 600 && !page; i++) { try { page = JSON.parse(await get('http://127.0.0.1:9222/json')).find(t => t.type === 'page' && t.url && t.url !== 'about:blank'); } catch (e) {} await sleep(50); }
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise(r => ws.onopen = r);
  let id = 0; const pend = {}; const reqs = {};
  ws.onmessage = m => {
    const d = JSON.parse(m.data);
    if (d.id && pend[d.id]) return pend[d.id](d.result);
    const p = d.params || {};
    if (d.method === 'Network.requestWillBeSent' && p.type === 'Image') reqs[p.requestId] = { url: p.request.url.slice(0, 110), t0: p.timestamp };
    else if (d.method === 'Network.responseReceived' && reqs[p.requestId]) Object.assign(reqs[p.requestId], { status: p.response.status, ttfb: p.timestamp - reqs[p.requestId].t0, ct: p.response.mimeType });
    else if (d.method === 'Network.loadingFinished' && reqs[p.requestId]) Object.assign(reqs[p.requestId], { total: p.timestamp - reqs[p.requestId].t0, bytes: p.encodedDataLength });
    else if (d.method === 'Network.loadingFailed' && reqs[p.requestId]) reqs[p.requestId].failed = p.errorText;
  };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  await send('Network.enable');
  await send('Network.setCacheDisabled', { cacheDisabled: true });
  await send('Page.reload', { ignoreCache: true });
  await sleep(+process.env.WAIT_MS || 45000);
  const a = Object.values(reqs);
  const done = a.filter(x => x.total != null);
  const q = (arr, p) => { const s = [...arr].sort((x, y) => x - y); return s.length ? s[Math.min(s.length - 1, Math.ceil(p * s.length) - 1)] : null; };
  const tot = done.map(x => x.total), ttfb = done.map(x => x.ttfb), kb = done.map(x => x.bytes / 1024);
  const hosts = {}; for (const x of a) { const h = (x.url.match(/\/\/([^\/]+)/) || [])[1] || '?'; hosts[h] = (hosts[h] || 0) + 1; }
  console.log(JSON.stringify({ requests: a.length, finished: done.length, failed: a.filter(x => x.failed).length, non200: a.filter(x => x.status && x.status !== 200).length,
    total_s: { median: q(tot, 0.5), p95: q(tot, 0.95), max: Math.max(...tot) }, ttfb_s: { median: q(ttfb, 0.5), p95: q(ttfb, 0.95) },
    kb: { median: q(kb, 0.5), p95: q(kb, 0.95), sum: Math.round(kb.reduce((s, x) => s + x, 0)) }, topHosts: Object.entries(hosts).sort((x, y) => y[1] - x[1]).slice(0, 5) }));
  console.log('slowest', JSON.stringify(done.sort((x, y) => y.total - x.total).slice(0, 5).map(x => ({ u: x.url, s: +x.total.toFixed(2), kb: Math.round(x.bytes / 1024), st: x.status }))));
  kill(); process.exit(0);
})();
