// Live-window check of cover:// fallback behaviour. Usage: node cover_fallback.js <exe>
// Needs the bench build (CDP on 9222). Checks: dead link -> SVG 200, private literal IP -> SVG, redirect to private IP -> SVG,
// good cover -> image + ETag, <img> never ends broken, detail-page cover.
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
  let id = 0; const pend = {};
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && pend[d.id]) pend[d.id](d.result); };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  await send('Network.enable');
  const ev = async (expression) => { const r = await send('Runtime.evaluate', { expression, returnByValue: true, awaitPromise: true }); return r.result && r.result.value !== undefined ? r.result.value : JSON.stringify(r); };
  await sleep(+process.env.WARM_MS || 15000); // let the home page start rendering
  const probe = `(async()=>{
    const B='http://cover.localhost/';
    const one=async(label,target,title)=>{
      const u=B+'?url='+encodeURIComponent(target)+'&t='+encodeURIComponent(title);
      const t0=performance.now();
      try{const r=await fetch(u);const b=await r.arrayBuffer();
        return {label,status:r.status,ct:r.headers.get('content-type'),etag:r.headers.get('etag'),cc:r.headers.get('cache-control'),bytes:b.byteLength,ms:Math.round(performance.now()-t0),svgHasTitle:(r.headers.get('content-type')||'').includes('svg')?new TextDecoder().decode(b).includes(title):null};
      }catch(e){return {label,error:String(e)}}};
    const imgLoad=(target,title)=>new Promise(res=>{const i=new Image();i.onload=()=>res({ok:true,w:i.naturalWidth});i.onerror=()=>res({ok:false});i.src=B+'?url='+encodeURIComponent(target)+'&t='+encodeURIComponent(title);});
    const real=[...document.querySelectorAll('img')].map(i=>i.currentSrc||i.src).find(s=>s.startsWith(B)&&s.includes('url='));
    const realTarget=real?decodeURIComponent(new URL(real).searchParams.get('url')):null;
    const out={realTarget};
    out.dead=await one('dead404','https://example.com/definitely-not-here-'+Date.now()+'.jpg','流浪地球');
    out.dead2=await one('dead404-again(neg-cache)','https://example.com/definitely-not-here-'+Date.now()+'.jpg','三体');
    out.private=await one('literal-private','http://192.168.1.5/x.jpg','内网');
    out.loopback=await one('literal-loopback','http://127.0.0.1:9222/json','回环');
    out.redirectPrivate=await one('redirect->127.0.0.1','https://httpbin.org/redirect-to?url=http%3A%2F%2F127.0.0.1%3A9222%2Fjson','重定向');
    out.html=await one('non-image','https://example.com/','网页');
    if(realTarget){out.good=await one('good',realTarget,'好图');}
    out.imgDead=await imgLoad('https://example.com/nope-'+Date.now()+'.jpg','坏图');
    out.imgPrivate=await imgLoad('http://10.0.0.1/a.jpg','内网图');
    const imgs=[...document.querySelectorAll('img')].filter(i=>(i.currentSrc||i.src).startsWith(B));
    out.pageImgs={total:imgs.length,loaded:imgs.filter(i=>i.complete&&i.naturalWidth>0).length,broken:imgs.filter(i=>i.complete&&i.naturalWidth===0&&(i.currentSrc||i.src)).length,pending:imgs.filter(i=>!i.complete).length};
    return JSON.stringify(out);
  })()`;
  console.log('PROBE', await ev(probe));
  // detail page cover: click first card, wait, inspect #detail-pic
  const detail = `(async()=>{const c=document.querySelector('.card');if(!c)return 'no card';c.click();await new Promise(r=>setTimeout(r,6000));const p=document.querySelector('#detail-pic');return JSON.stringify({src:p&&p.src.slice(0,120),complete:p&&p.complete,w:p&&p.naturalWidth,hasTitleParam:p&&p.src.includes('&t=')});})()`;
  console.log('DETAIL', await ev(detail));
  kill(); process.exit(0);
})();
