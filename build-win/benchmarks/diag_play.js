const { spawn, execSync } = require('child_process'); const http = require('http');
const exe = process.argv[2]; const kw = process.argv[3] || '流浪地球';
const sleep = ms => new Promise(r => setTimeout(r, ms));
const get = u => new Promise((res, rej) => http.get(u, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => res(b)); }).on('error', rej));
const kill = () => { try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {} };
(async () => {
  kill(); await sleep(1500); spawn(exe, [], { stdio: 'ignore' });
  let page = null;
  for (let i = 0; i < 800 && !page; i++) { try { page = JSON.parse(await get('http://127.0.0.1:9222/json')).find(t => t.type === 'page' && t.url && t.url !== 'about:blank'); } catch (e) {} if (!page) await sleep(50); }
  const ws = new WebSocket(page.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
  let id = 0; const pend = {}; ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && pend[d.id]) pend[d.id](d.result); };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  const ev = async e => (await send('Runtime.evaluate', { expression: e, returnByValue: true, awaitPromise: true })).result.value;
  await sleep(20000);
  await ev(`doSearch(${JSON.stringify(kw)})`); await sleep(15000);
  const cards = await ev(`JSON.stringify([...document.querySelectorAll('#search-grid .card strong')].slice(0,6).map(e=>e.textContent))`);
  console.log('CARDS', cards);
  await ev(`(()=>{const c=[...document.querySelectorAll('#search-grid .card')];(c.find(x=>x.textContent.includes(${JSON.stringify(kw)}))||c[0]).click()})()`);
  await sleep(6000);
  await ev(`performance.clearResourceTimings(); window.__t0=performance.now(); window.__mark={}; const v=document.querySelector('#video'); ['loadedmetadata','loadeddata','canplay','playing'].forEach(n=>v.addEventListener(n,()=>{window.__mark[n]=Math.round(performance.now()-window.__t0)},{once:true})); document.querySelector('#detail-play').click()`);
  await sleep(15000);
  console.log('MARKS', await ev(`JSON.stringify(window.__mark)`));
  console.log('RES', await ev(`JSON.stringify(performance.getEntriesByType('resource').filter(r=>/proxy|m3u8|\.ts/.test(r.name)).slice(0,12).map(r=>({n:r.name.slice(-60),start:Math.round(r.startTime-window.__t0),ttfb:Math.round(r.responseStart-r.startTime),dur:Math.round(r.duration),sz:r.transferSize})))`));
  console.log('STATUS', await ev(`(document.querySelector('#player-status-text')||{}).textContent`));
  kill(); process.exit(0);
})();
