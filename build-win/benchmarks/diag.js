// Diagnose: (1) do search results carry pic at all, (2) why a multi-episode title fails to start. Usage: node diag.js <exe> <keyword>
const { spawn, execSync } = require('child_process');
const http = require('http');
const exe = process.argv[2];
const kw = process.argv[3] || '庆余年';
const sleep = ms => new Promise(r => setTimeout(r, ms));
const get = u => new Promise((res, rej) => http.get(u, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => res(b)); }).on('error', rej));
const kill = () => { try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {} };
(async () => {
  kill(); await sleep(1500);
  spawn(exe, [], { stdio: 'ignore', env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: '--remote-debugging-port=9222' } });
  let page = null;
  for (let i = 0; i < 600 && !page; i++) { try { page = JSON.parse(await get('http://127.0.0.1:9222/json')).find(t => t.type === 'page' && t.url && t.url !== 'about:blank'); } catch (e) {} await sleep(50); }
  if (!page) { console.log('NO PAGE'); kill(); process.exit(1); }
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise(r => ws.onopen = r);
  let id = 0; const pend = {}; const net = [];
  ws.onmessage = m => {
    const d = JSON.parse(m.data);
    if (d.id && pend[d.id]) return pend[d.id](d.result);
    const p = d.params || {};
    if (d.method === 'Network.responseReceived' && /m3u8|\.ts|proxy/.test(p.response.url)) net.push({ s: p.response.status, u: p.response.url.slice(0, 110) });
    if (d.method === 'Network.loadingFailed') net.push({ failed: p.errorText, id: p.requestId });
  };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  await send('Network.enable'); await send('Runtime.enable');
  const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }); return r.result && r.result.value !== undefined ? r.result.value : JSON.stringify(r).slice(0, 400); };
  await sleep(20000);
  // raw IPC result for the search, to see whether pic exists in the data
  console.log('IPC_KEYS', await ev(`(async()=>{try{const t=window.__TAURI__;const keys=Object.keys(t||{});return JSON.stringify({keys,hasApi:typeof window.api,apiKeys:Object.keys(window.api||{}).slice(0,40)})}catch(e){return String(e)}})()`));
  await ev(`doSearch(${JSON.stringify(kw)})`);
  await sleep(15000);
  console.log('CARDS', await ev(`JSON.stringify([...document.querySelectorAll('#search-grid .card')].map(c=>({t:(c.querySelector('.title,.card-title,h3')||c).textContent.slice(0,30),img:c.querySelector('img')?{src:c.querySelector('img').src.slice(0,100),ds:(c.querySelector('img').dataset.src||'').slice(0,100)}:null})))`));
  await ev(`document.querySelector('#search-grid .card').click()`);
  await sleep(10000);
  console.log('DETAIL_STATE', await ev(`JSON.stringify({state:typeof detailState!=='undefined'?{pic:detailState.video&&detailState.video.pic,name:detailState.video&&detailState.video.name}:'no detailState var',picEl:document.querySelector('#detail-pic').outerHTML.slice(0,200)})`));
  await ev(`document.querySelector('#detail-play').click()`);
  for (const wait of [3, 10, 20, 40, 60]) {
    await sleep((wait === 3 ? 3 : wait - (wait === 10 ? 3 : wait === 20 ? 10 : wait === 40 ? 20 : 40)) * 1000);
    console.log('T+' + wait + 's', await ev(`JSON.stringify((()=>{const v=document.querySelector('#video');return {t:v.currentTime,rs:v.readyState,ns:v.networkState,paused:v.paused,w:v.videoWidth,err:v.error&&{c:v.error.code,m:v.error.message},src:(v.currentSrc||'').slice(0,120),status:((document.querySelector('#player-status-text')||{}).textContent||'').slice(0,100),line:((document.querySelector('#player-line-name')||{}).textContent||'')}})())`));
  }
  console.log('NET', JSON.stringify(net.slice(-12)));
  console.log('DONE');
  kill(); process.exit(0);
})();
