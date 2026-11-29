// Plays a title in the real window, then samples per-engine GPU utilisation of the app process tree.
// Usage: node diag_gpu2.js <bench exe> [keyword]   (no backslashes in this file on purpose)
const { spawn, execSync, execFileSync } = require('child_process');
const http = require('http');
const fs = require('fs');
const exe = process.argv[2];
const kw = process.argv[3] || '流浪地球';
const BS = String.fromCharCode(92);
const sleep = ms => new Promise(r => setTimeout(r, ms));
const get = u => new Promise((res, rej) => http.get(u, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => res(b)); }).on('error', rej));
const kill = () => { try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {} };
(async () => {
  kill(); await sleep(1500);
  spawn(exe, [], { stdio: 'ignore' });
  let page = null;
  for (let i = 0; i < 800 && !page; i++) {
    try { page = JSON.parse(await get('http://127.0.0.1:9222/json')).find(t => t.type === 'page' && t.url && t.url !== 'about:blank'); } catch (e) {}
    if (!page) await sleep(50);
  }
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise(r => ws.onopen = r);
  let id = 0; const pend = {};
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && pend[d.id]) pend[d.id](d.result); };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  const ev = async e => (await send('Runtime.evaluate', { expression: e, returnByValue: true, awaitPromise: true })).result.value;
  await sleep(20000);
  await ev('doSearch(' + JSON.stringify(kw) + ')');
  await sleep(15000);
  await ev('(()=>{const c=[...document.querySelectorAll("#search-grid .card")];(c.find(x=>x.textContent.includes(' + JSON.stringify(kw) + '))||c[0]).click()})()');
  await sleep(6000);
  await ev('document.querySelector("#detail-play").click()');
  let st = null;
  for (let i = 0; i < 60; i++) {
    await sleep(500);
    st = JSON.parse(await ev('JSON.stringify((()=>{const v=document.querySelector("#video");return {t:v.currentTime,w:v.videoWidth,h:v.videoHeight}})())'));
    if (st.t > 1 && st.w > 0) break;
  }
  console.log('VIDEO', JSON.stringify(st));
  await sleep(2000);
  const procs = JSON.parse(execSync('powershell -NoProfile -Command "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name | ConvertTo-Json -Compress"', { encoding: 'utf8', timeout: 30000 }));
  const root = procs.find(p => p.Name === 'siyecao-tv.exe').ProcessId;
  const fam = new Set([root]);
  for (let ch = true; ch;) { ch = false; for (const p of procs) if (fam.has(p.ParentProcessId) && !fam.has(p.ProcessId)) { fam.add(p.ProcessId); ch = true; } }
  console.log('FAMILY', procs.filter(p => fam.has(p.ProcessId)).map(p => p.Name + ':' + p.ProcessId).join(','));
  const csv = 'gpu_typeperf.csv';
  try { fs.unlinkSync(csv); } catch (e) {}
  const counter = BS + 'GPU Engine(*)' + BS + 'Utilization Percentage';
  execFileSync('typeperf', [counter, '-sc', '4', '-si', '1', '-f', 'CSV', '-o', csv, '-y'], { stdio: 'ignore', timeout: 90000 });
  const lines = fs.readFileSync(csv, 'utf8').split('\n').map(s => s.trim()).filter(Boolean);
  const strip = s => s.replace(/^"|"$/g, '');
  const cols = lines[0].split('","').map(strip);
  const re = /pid_([0-9]+)_.*engtype_([^)]+)[)]/;
  const peak = {};
  for (const ln of lines.slice(1)) {
    const v = ln.split('","').map(strip);
    const tot = {};
    cols.forEach((c, i) => {
      const m = c.match(re);
      if (m && fam.has(+m[1])) tot[m[2]] = (tot[m[2]] || 0) + (parseFloat(v[i]) || 0);
    });
    for (const k in tot) peak[k] = Math.max(peak[k] || 0, tot[k]);
  }
  console.log('PEAK_BY_ENGINE', JSON.stringify(Object.fromEntries(Object.entries(peak).map(([k, v]) => [k, +v.toFixed(1)]))));
  console.log('DECODER', await ev('(()=>{const q=document.querySelector("#video").getVideoPlaybackQuality();return JSON.stringify({dropped:q.droppedVideoFrames,total:q.totalVideoFrames})})()'));
  kill();
  process.exit(0);
})();
