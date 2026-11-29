const { spawn, execSync } = require('child_process');
const http = require('http');
const exe = process.argv[2];
const sleep = ms => new Promise(r => setTimeout(r, ms));
const get = u => new Promise((res, rej) => http.get(u, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => res(b)); }).on('error', rej));
(async () => {
  try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {}
  await sleep(1500);
  spawn(exe, [], { stdio: 'ignore' });
  let page = null;
  for (let i = 0; i < 400 && !page; i++) { try { page = JSON.parse(await get('http://127.0.0.1:9222/json')).find(t => t.type === 'page'); } catch (e) {} await sleep(50); }
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise(r => ws.onopen = r);
  let id = 0; const pend = {};
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && pend[d.id]) pend[d.id](d.result); };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  const expr = '(()=>{const a=[...document.querySelectorAll("img")];const vh=innerHeight;return JSON.stringify({total:a.length,loaded:a.filter(i=>i.complete&&i.naturalWidth>0).length,broken:a.filter(i=>i.complete&&i.naturalWidth==0).length,pending:a.filter(i=>!i.complete).length,lazy:a.filter(i=>i.loading==="lazy").length,inView:a.filter(i=>{const r=i.getBoundingClientRect();return r.bottom>0&&r.top<vh}).length,inViewLoaded:a.filter(i=>{const r=i.getBoundingClientRect();return r.bottom>0&&r.top<vh&&i.complete&&i.naturalWidth>0}).length,sample:a.filter(i=>i.complete&&i.naturalWidth==0||!i.complete).slice(0,3).map(i=>i.currentSrc||i.src)})})()';
  for (const t of [3000, 10000, 20000]) {
    await sleep(t === 3000 ? 3000 : t === 10000 ? 7000 : 10000);
    console.log('t+' + t + 'ms', (await send('Runtime.evaluate', { expression: expr, returnByValue: true })).result.value);
  }
  try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {}
  process.exit(0);
})();
