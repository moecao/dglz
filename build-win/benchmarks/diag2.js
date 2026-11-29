const { spawn, execSync } = require('child_process');
const http = require('http');
const exe = process.argv[2]; const kw = process.argv[3] || '庆余年';
const sleep = ms => new Promise(r => setTimeout(r, ms));
const get = u => new Promise((res, rej) => http.get(u, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => res(b)); }).on('error', rej));
const kill = () => { try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {} };
(async () => {
  kill(); await sleep(1500);
  spawn(exe, [], { stdio: 'ignore', env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=9222' } });
  let page = null;
  for (let i = 0; i < 600 && !page; i++) { try { page = JSON.parse(await get('http://127.0.0.1:9222/json')).find(t => t.type === 'page' && t.url && t.url !== 'about:blank'); } catch (e) {} await sleep(50); }
  if (!page) { console.log('NO PAGE'); process.exit(1); }
  const ws = new WebSocket(page.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
  let id = 0; const pend = {};
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && pend[d.id]) pend[d.id](d.result); };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  const ev = async (e) => { const r = await send('Runtime.evaluate', { expression: e, returnByValue: true, awaitPromise: true }); return r.result && r.result.value !== undefined ? r.result.value : JSON.stringify(r).slice(0, 500); };
  await sleep(20000);
  console.log('SEARCH_RAW', await ev(`(async()=>{const r=await API.searchAll(${JSON.stringify(kw)});return JSON.stringify((r.items||[]).map(i=>({name:i.name,pic:i.pic,srcPics:(i.sources||[]).map(s=>[s.siteKey,!!s.pic])})))})()`));
  await ev(`doSearch(${JSON.stringify(kw)})`); await sleep(15000);
  await ev(`document.querySelector('#search-grid .card').click()`); await sleep(10000);
  console.log('LINES', await ev(`JSON.stringify((S.detail.lines||[]).map(l=>({flag:l.flag,src:l.sourceName,n:l.episodes.length,ep0:l.episodes[0]&&l.episodes[0].url.slice(0,120),playable:l.episodes[0]&&isPlayableUrl(l.episodes[0].url)})))`));
  console.log('RESOLVE', await ev(`(async()=>{const u=S.detail.lines[0].episodes[0].url;const t=Date.now();const r=await Promise.race([API.resolveParse(u),new Promise(res=>setTimeout(()=>res({timeout:true}),45000))]);return JSON.stringify({ms:Date.now()-t,r:JSON.stringify(r).slice(0,300)})})()`));
  kill(); process.exit(0);
})();
