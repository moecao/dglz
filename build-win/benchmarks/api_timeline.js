// Wraps window.api methods with timestamps (via CDP, no app changes) and prints the call timeline after a cold reload.
const { spawn, execSync } = require('child_process');
const http = require('http');
const exe = process.argv[2];
const sleep = ms => new Promise(r => setTimeout(r, ms));
const get = u => new Promise((res, rej) => http.get(u, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => res(b)); }).on('error', rej));
const WRAP = `(()=>{window.__tl=[];let _a;Object.defineProperty(window,'api',{configurable:true,get(){return _a},set(v){_a={};for(const k of Object.keys(v)){const f=v[k];_a[k]=typeof f==='function'&&!k.startsWith('on')?function(){const t0=performance.now();const i=window.__tl.push({k,t0:Math.round(t0),ms:null})-1;const r=f.apply(this,arguments);Promise.resolve(r).then(x=>{window.__tl[i].ms=Math.round(performance.now()-t0);window.__tl[i].ok=x&&x.ok;window.__tl[i].n=x&&x.list?x.list.length:undefined}).catch(()=>{window.__tl[i].ms=-1});return r}:f}}})})()`;
(async () => {
  try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {}
  await sleep(1500);
  spawn(exe, [], { stdio: 'ignore' });
  let page = null;
  for (let i = 0; i < 400 && !page; i++) { try { page = JSON.parse(await get('http://127.0.0.1:9222/json')).find(t => t.type === 'page' && t.url && t.url !== 'about:blank'); } catch (e) {} await sleep(50); }
  console.log('page found', page && page.url);
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise(r => ws.onopen = r);
  let id = 0; const pend = {};
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && pend[d.id]) pend[d.id](d.result); };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  await send('Page.enable');
  await send('Page.addScriptToEvaluateOnNewDocument', { source: WRAP });
  await send('Page.reload', { ignoreCache: true });
  await sleep(45000);
  const r = await send('Runtime.evaluate', { expression: 'JSON.stringify(window.__tl)', returnByValue: true });
  console.log('raw result', JSON.stringify(r).slice(0, 300));
  const hasApi = await send('Runtime.evaluate', { expression: 'typeof window.api + " tl=" + typeof window.__tl', returnByValue: true });
  console.log('state', JSON.stringify(hasApi.result && hasApi.result.value));
  const tl = JSON.parse(r.result.value || '[]');
  console.log('entries', tl.length);
  for (const e of tl) console.log(String(e.t0).padStart(6), String(e.ms).padStart(6) + 'ms', e.k, e.ok === undefined ? '' : 'ok=' + e.ok, e.n === undefined ? '' : 'n=' + e.n);
  try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {}
  process.exit(0);
})();
