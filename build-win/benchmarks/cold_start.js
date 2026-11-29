// Cold-start benchmark v2. Counts only <img> with non-empty src.
// Metrics: tCdp (window debuggable), fcp, tFirstCover (first loaded cover), tViewCovers (all in-view covers loaded, >=6), tGrid (>=20 covers present).
// Usage: node cold_start.js <exe> <runs> <out.json>
const { spawn, execSync } = require('child_process');
const http = require('http');
const fs = require('fs');
const [exe, runsArg, out] = process.argv.slice(2);
const runs = Number(runsArg) || 5;
const sleep = ms => new Promise(r => setTimeout(r, ms));
const get = url => new Promise((res, rej) => { http.get(url, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => res(b)); }).on('error', rej); });
function killAll() { try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {} }
function stat(a) { if (!a.length) return null; const s = [...a].sort((x, y) => x - y); const q = p => s[Math.min(s.length - 1, Math.ceil(p * s.length) - 1)]; return { median: q(0.5), p95: q(0.95), min: s[0], max: s[s.length - 1], n: s.length }; }
const PROBE = '(()=>{const a=[...document.querySelectorAll("img")].filter(i=>(i.getAttribute("src")||"").length>0);const vh=innerHeight;const v=a.filter(i=>{const r=i.getBoundingClientRect();return r.bottom>0&&r.top<vh});const ok=i=>i.complete&&i.naturalWidth>0;return JSON.stringify({n:a.length,loaded:a.filter(ok).length,v:v.length,vLoaded:v.filter(ok).length,broken:a.filter(i=>i.complete&&i.naturalWidth==0).length,fcp:(performance.getEntriesByName("first-contentful-paint")[0]||{}).startTime||null})})()';
async function once() {
  killAll(); await sleep(1500);
  const t0 = performance.now();
  const p = spawn(exe, [], { stdio: 'ignore' });
  let page = null;
  while (!page && performance.now() - t0 < 40000) {
    try { page = JSON.parse(await get('http://127.0.0.1:9222/json')).find(t => t.type === 'page'); } catch (e) {}
    if (!page) await sleep(20);
  }
  if (!page) { killAll(); return null; }
  const tCdp = performance.now() - t0;
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise(r => ws.onopen = r);
  let id = 0; const pend = {};
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && pend[d.id]) pend[d.id](d.result); };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  let fcp = null, tFirst = null, tView = null, tGrid = null, last = null;
  while (performance.now() - t0 < 90000) {
    const r = (await send('Runtime.evaluate', { expression: PROBE, returnByValue: true })).result?.value;
    const o = r ? JSON.parse(r) : null;
    if (o) {
      last = o; if (o.fcp) fcp = o.fcp;
      const t = performance.now() - t0;
      if (tFirst == null && o.loaded >= 1) tFirst = t;
      if (tGrid == null && o.n >= 20) tGrid = t;
      if (tView == null && o.v >= 6 && o.vLoaded >= o.v) { tView = t; break; }
    }
    await sleep(50);
  }
  ws.close(); killAll();
  return { tCdp, fcp, tFirstCover: tFirst, tGrid, tViewCovers: tView, last };
}
(async () => {
  const rows = [];
  for (let i = 0; i < runs; i++) { const r = await once(); console.log('run', i, JSON.stringify(r)); if (r) rows.push(r); }
  const pick = k => rows.map(r => r[k]).filter(v => v != null);
  const res = { exe, runs: rows.length, tCdp: stat(pick('tCdp')), fcp: stat(pick('fcp')), tFirstCover: stat(pick('tFirstCover')), tGrid: stat(pick('tGrid')), tViewCovers: stat(pick('tViewCovers')), timeouts: rows.length - pick('tViewCovers').length, raw: rows };
  fs.writeFileSync(out, JSON.stringify(res, null, 2));
  console.log('SUMMARY', JSON.stringify({ tCdp: res.tCdp, fcp: res.fcp, tFirstCover: res.tFirstCover, tGrid: res.tGrid, tViewCovers: res.tViewCovers, timeouts: res.timeouts }));
})();
