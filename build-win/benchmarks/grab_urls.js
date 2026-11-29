const { spawn, execSync } = require('child_process');
const http = require('http'); const fs = require('fs');
const exe = process.argv[2], out = process.argv[3];
const sleep = ms => new Promise(r => setTimeout(r, ms));
const get = u => new Promise((res, rej) => http.get(u, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => res(b)); }).on('error', rej));
const kill = () => { try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {} };
(async () => {
  kill(); await sleep(1500); spawn(exe, [], { stdio: 'ignore' });
  let page = null;
  for (let i = 0; i < 600 && !page; i++) { try { page = JSON.parse(await get('http://127.0.0.1:9222/json')).find(t => t.type === 'page' && t.url && t.url !== 'about:blank'); } catch (e) {} await sleep(50); }
  const ws = new WebSocket(page.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
  let id = 0; const pend = {};
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && pend[d.id]) pend[d.id](d.result); };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  await sleep(25000);
  const r = await send('Runtime.evaluate', { expression: 'JSON.stringify([...document.querySelectorAll("img")].map(i=>i.currentSrc||i.src).filter(s=>s.includes("/proxy?url=")).map(s=>{const u=new URL(s);return decodeURIComponent(u.searchParams.get("url")).split("@Referer=")[0]}))', returnByValue: true });
  const list = JSON.parse(r.result.value); fs.writeFileSync(out, list.join('\n')); console.log('urls', list.length, list[0]);
  kill(); process.exit(0);
})();
