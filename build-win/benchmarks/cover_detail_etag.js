// Live-window: (1) ETag exposed + browser revalidation yields 304 (seen via CDP Network), (2) detail-page cover via openDetail().
// Usage: node cover_detail_etag.js <exe>   (bench build, CDP on 9222)
const { spawn, execSync } = require('child_process');
const http = require('http');
const exe = process.argv[2];
const sleep = ms => new Promise(r => setTimeout(r, ms));
const get = u => new Promise((res, rej) => http.get(u, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => res(b)); }).on('error', rej));
const kill = () => { try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {} };
(async () => {
  kill(); await sleep(1500);
  spawn(exe, [], { stdio: 'ignore' });
  let page = null;
  for (let i = 0; i < 600 && !page; i++) { try { page = JSON.parse(await get('http://127.0.0.1:9222/json')).find(t => t.type === 'page' && t.url && t.url !== 'about:blank'); } catch (e) {} await sleep(50); }
  if (!page) { console.log('NO PAGE'); kill(); process.exit(1); }
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise(r => ws.onopen = r);
  let id = 0; const pend = {}; const cover = [];
  ws.onmessage = m => {
    const d = JSON.parse(m.data);
    if (d.id && pend[d.id]) return pend[d.id](d.result);
    if (d.method === 'Network.responseReceived') { const r = d.params.response; if (r.url.includes('cover.localhost')) cover.push({ status: r.status, fromDisk: r.fromDiskCache, t: d.params.timestamp, url: r.url.slice(0, 90) }); }
  };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  await send('Network.enable');
  const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }); return r.result && r.result.value !== undefined ? r.result.value : JSON.stringify(r); };
  await sleep(+process.env.WARM_MS || 15000);
  const etag = `(async()=>{
    const real=[...document.querySelectorAll('img')].map(i=>i.currentSrc||i.src).find(s=>s.startsWith('http://cover.localhost/')&&s.includes('url='));
    if(!real) return 'no cover img';
    const u=real+'&etagprobe=1';
    const a=await fetch(u); await a.arrayBuffer();
    const b=await fetch(u,{headers:{'If-None-Match':a.headers.get('etag')}}); const buf=await b.arrayBuffer();
    return JSON.stringify({etag:a.headers.get('etag'),first:a.status,reval:b.status,revalBytes:buf.byteLength});
  })()`;
  console.log('ETAG', await ev(etag));
  await sleep(500);
  console.log('COVER_EVENTS_304', JSON.stringify(cover.filter(c => c.status === 304)));
  const detail = `(async()=>{
    const real=[...document.querySelectorAll('img')].map(i=>i.currentSrc||i.src).find(s=>s.startsWith('http://cover.localhost/')&&s.includes('url='));
    const pic=real?decodeURIComponent(new URL(real).searchParams.get('url')):'';
    const dead='https://example.com/nope-'+Date.now()+'.jpg';
    const out={};
    for (const [label,p] of [['good',pic],['dead',dead]]) {
      try { openDetail({name:'实测片名-'+label, pic:p, id:'x'+label, sources:[]}); } catch(e) { out[label]={err:String(e)}; continue; }
      await new Promise(r=>setTimeout(r,14000));
      const el=document.querySelector('#detail-pic');
      out[label]={src:el.src.slice(0,140),complete:el.complete,w:el.naturalWidth,hasT:el.src.includes('&t='),visible:el.style.display};
    }
    return JSON.stringify(out);
  })()`;
  console.log('DETAIL', await ev(detail));
  kill(); process.exit(0);
})();
