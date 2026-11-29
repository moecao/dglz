// Tests whether the per-host connection limit explains slow covers: same proxy, 60 distinct covers, one host name vs two.
const { spawn, execSync } = require('child_process');
const http = require('http'); const fs = require('fs');
const exe = process.argv[2], urlsFile = process.argv[3];
const sleep = ms => new Promise(r => setTimeout(r, ms));
const get = u => new Promise((res, rej) => http.get(u, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => res(b)); }).on('error', rej));
const kill = () => { try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {} };
const urls = fs.readFileSync(urlsFile, 'utf8').split('\n').filter(u => u.includes('ukuapi88'));
const A = urls.slice(0, 60), B = urls.slice(60, 120);
(async () => {
  kill(); await sleep(1500); spawn(exe, [], { stdio: 'ignore' });
  let page = null;
  for (let i = 0; i < 600 && !page; i++) { try { page = JSON.parse(await get('http://127.0.0.1:9222/json')).find(t => t.type === 'page' && t.url && t.url !== 'about:blank'); } catch (e) {} await sleep(50); }
  const ws = new WebSocket(page.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
  let id = 0; const pend = {};
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && pend[d.id]) pend[d.id](d.result); };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  await sleep(3000);
  const expr = `(async()=>{const base=await window.api.proxyBase();const A=${JSON.stringify(A)},B=${JSON.stringify(B)};
  const run=async(list,hosts)=>{const t0=performance.now();const ts=await Promise.all(list.map(async(u,i)=>{const b=hosts[i%hosts.length](base);const s=performance.now();try{const r=await fetch(b+'/proxy?url='+encodeURIComponent(u));await r.arrayBuffer();return r.status===200?performance.now()-s:-1}catch(e){return -1}}));const ok=ts.filter(x=>x>0).sort((a,b)=>a-b);return {wall:Math.round(performance.now()-t0),ok:ok.length,median:Math.round(ok[Math.floor(ok.length/2)]||0),p95:Math.round(ok[Math.floor(ok.length*0.95)]||0)}};
  const same=b=>b;const alt=b=>b.replace('127.0.0.1','localhost');
  return JSON.stringify({oneHost:await run(A,[same]),twoHosts:await run(B,[same,alt])})})()`;
  const r = await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true });
  console.log(r.result ? r.result.value : JSON.stringify(r));
  kill(); process.exit(0);
})();
