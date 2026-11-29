// Real-window smoke test of the INSTALLED release build. Usage: node smoke.js <installed exe> [keyword]
// The release exe has no debug port baked in; CDP is enabled only for this process through the WebView2 env var.
const { spawn, execSync } = require('child_process');
const http = require('http');
const exe = process.argv[2];
const kw = process.argv[3] || '流浪地球';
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
  let id = 0; const pend = {}; const errs = [];
  ws.onmessage = m => {
    const d = JSON.parse(m.data);
    if (d.id && pend[d.id]) return pend[d.id](d.result);
    if (d.method === 'Runtime.exceptionThrown') errs.push(String(d.params.exceptionDetails.text + ' ' + ((d.params.exceptionDetails.exception || {}).description || '')).slice(0, 200));
  };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  await send('Runtime.enable');
  const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }); return r.result && r.result.value !== undefined ? r.result.value : JSON.stringify(r); };
  const log = (k, v) => console.log(k, typeof v === 'string' ? v : JSON.stringify(v));

  await sleep(+process.env.WARM_MS || 20000);
  log('HOME', await ev(`JSON.stringify((()=>{const a=[...document.querySelectorAll('img')];return {cards:document.querySelectorAll('.card').length,imgs:a.length,loaded:a.filter(i=>i.complete&&i.naturalWidth>0).length,broken:a.filter(i=>i.complete&&i.naturalWidth===0&&i.src).length,title:document.title}})())`));

  await ev(`doSearch(${JSON.stringify(kw)})`);
  await sleep(15000);
  log('SEARCH', await ev(`JSON.stringify({cards:document.querySelectorAll('#search-grid .card').length,progress:(document.querySelector('#search-progress')||{}).textContent,empty:!document.querySelector('#search-empty').classList.contains('hidden'),firstImg:((document.querySelector('#search-grid .card img')||{}).src||'').slice(0,120)})`));

  await ev(`(document.querySelector('#search-grid .card')||{click(){}}).click()`);
  await sleep(10000);
  log('DETAIL', await ev(`JSON.stringify({open:!document.querySelector('#detail').classList.contains('hidden'),title:document.querySelector('#detail-title').textContent,lines:document.querySelectorAll('#detail-lines > *').length,eps:document.querySelectorAll('#detail-episodes .ep').length,lineStatus:document.querySelector('#detail-line-status').textContent,epStatus:document.querySelector('#detail-ep-status').textContent,pic:document.querySelector('#detail-pic').naturalWidth,picSrc:document.querySelector('#detail-pic').src.slice(0,150),picDone:document.querySelector('#detail-pic').complete})`));

  const t0 = Date.now();
  await ev(`document.querySelector('#detail-play').click()`);
  let ttff = null, st = null;
  for (let i = 0; i < 90; i++) {
    await sleep(500);
    st = JSON.parse(await ev(`JSON.stringify((()=>{const v=document.querySelector('#video');return {t:v.currentTime,rs:v.readyState,paused:v.paused,w:v.videoWidth,h:v.videoHeight,err:v.error&&v.error.code,status:(document.querySelector('#player-status-text')||{}).textContent}})())`));
    if (st.t > 0.5 && st.w > 0) { ttff = Date.now() - t0; break; }
  }
  log('PLAY', { ttff_ms: ttff, ...st });
  await sleep(6000);
  const adv = JSON.parse(await ev(`JSON.stringify({t:document.querySelector('#video').currentTime,paused:document.querySelector('#video').paused})`));
  log('ADVANCING', { before: st.t, after: adv.t, paused: adv.paused });

  // switch episode (next)
  await ev(`document.querySelector('#player-eps-btn').click()`);
  await sleep(800);
  const epInfo = JSON.parse(await ev(`JSON.stringify({n:document.querySelectorAll('#ep-list .ep').length,active:[...document.querySelectorAll('#ep-list .ep')].findIndex(b=>b.classList.contains('active'))})`));
  if (epInfo.n > 1) {
    const target = epInfo.active + 1 < epInfo.n ? epInfo.active + 1 : 0;
    const t1 = Date.now();
    await ev(`document.querySelectorAll('#ep-list .ep')[${target}].click()`);
    let s2 = null, ok = null;
    for (let i = 0; i < 60; i++) { await sleep(500); s2 = JSON.parse(await ev(`JSON.stringify({t:document.querySelector('#video').currentTime,w:document.querySelector('#video').videoWidth,err:document.querySelector('#video').error&&document.querySelector('#video').error.code,active:[...document.querySelectorAll('#ep-list .ep')].findIndex(b=>b.classList.contains('active'))})`)); if (s2.t > 0.5 && s2.w > 0 && s2.active === target) { ok = Date.now() - t1; break; } }
    log('EP_SWITCH', { from: epInfo.active, to: target, ttff_ms: ok, ...s2 });
  } else log('EP_SWITCH', 'single episode, skipped');

  // switch line (if more than one)
  await ev(`document.querySelector('#player-lines-btn').click()`);
  await sleep(800);
  const ln = JSON.parse(await ev(`JSON.stringify({n:document.querySelectorAll('#line-list > *').length})`));
  if (ln.n > 1) {
    const t2 = Date.now();
    await ev(`document.querySelectorAll('#line-list > *')[1].click()`);
    let s3 = null, ok = null;
    for (let i = 0; i < 60; i++) { await sleep(500); s3 = JSON.parse(await ev(`JSON.stringify({t:document.querySelector('#video').currentTime,w:document.querySelector('#video').videoWidth,err:document.querySelector('#video').error&&document.querySelector('#video').error.code,line:document.querySelector('#player-line-name').textContent})`)); if (s3.t > 0.5 && s3.w > 0) { ok = Date.now() - t2; break; } }
    log('LINE_SWITCH', { lines: ln.n, ttff_ms: ok, ...s3 });
  } else log('LINE_SWITCH', 'single line, skipped');

  log('JS_ERRORS', errs.slice(0, 5));
  kill(); process.exit(0);
})();
