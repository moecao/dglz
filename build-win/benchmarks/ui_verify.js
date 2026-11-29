// Real-window UI verification (CSP, switchPage timing, nav auto-hide, TV sub-categories).
// Usage: node ui_verify.js <bench exe> <out.json>
const { spawn, execSync } = require('child_process');
const http = require('http');
const fs = require('fs');
const [exe, out] = process.argv.slice(2);
const sleep = ms => new Promise(r => setTimeout(r, ms));
const get = u => new Promise((res, rej) => http.get(u, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => res(b)); }).on('error', rej));
const kill = () => { try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {} };

(async () => {
  kill(); await sleep(1500);
  spawn(exe, [], { stdio: 'ignore' });
  let page = null;
  for (let i = 0; i < 800 && !page; i++) {
    try { page = JSON.parse(await get('http://127.0.0.1:9222/json')).find(t => t.type === 'page' && t.url && t.url !== 'about:blank'); } catch (e) {}
    if (!page) await sleep(50);
  }
  if (!page) { console.log('NO PAGE'); kill(); process.exit(1); }
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise(r => ws.onopen = r);
  let id = 0; const pend = {};
  const problems = [];
  ws.onmessage = m => {
    const d = JSON.parse(m.data);
    if (d.id && pend[d.id]) return pend[d.id](d.result);
    if (d.method === 'Log.entryAdded') {
      const e = d.params.entry;
      if (e.level === 'error' || e.level === 'warning') problems.push({ src: e.source, lvl: e.level, text: String(e.text).slice(0, 220), url: e.url });
    } else if (d.method === 'Runtime.exceptionThrown') {
      problems.push({ src: 'exception', text: String(d.params.exceptionDetails.text + ' ' + ((d.params.exceptionDetails.exception || {}).description || '')).slice(0, 220) });
    } else if (d.method === 'Runtime.consoleAPICalled' && d.params.type === 'error') {
      problems.push({ src: 'console', text: d.params.args.map(a => a.value || a.description || '').join(' ').slice(0, 220) });
    }
  };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  const ev = async expr => { const r = await send('Runtime.evaluate', { expression: expr, returnByValue: true, awaitPromise: true }); return r && r.result ? r.result.value : undefined; };
  await send('Runtime.enable'); await send('Log.enable');
  // reload so that CSP/console messages from page start are captured
  await send('Page.enable'); await send('Page.reload');
  await sleep(+process.env.WARM_MS || 25000);

  const res = { exe };
  res.home = JSON.parse(await ev(`JSON.stringify({cards:document.querySelectorAll('.card').length,loaded:[...document.querySelectorAll('img')].filter(i=>i.naturalWidth>0).length})`));

  // --- switchPage timing (sync cost + time to next painted frame)
  res.switchPage = JSON.parse(await ev(`(async()=>{
    const main=document.querySelector('main'); const sync=[], frame=[];
    main.scrollTop=700; await new Promise(r=>setTimeout(r,200));
    const before=main.scrollTop;
    const per=[];
    for(const p of ['live','library','settings','home','library','home','settings','home','live','home','library','home']){
      const t0=performance.now(); switchPage(p); const t1=performance.now();
      // 下一帧绘制提交后（rAF 之后的宏任务）才算切页完成
      await new Promise(r=>requestAnimationFrame(()=>setTimeout(r,0)));
      const t2=performance.now(); sync.push(t1-t0); frame.push(t2-t0); per.push([p,+(t1-t0).toFixed(1),+(t2-t0).toFixed(1)]);
      await new Promise(r=>setTimeout(r,60));
    }
    window.__per=per;
    const after=document.querySelector('main').scrollTop;
    const s=a=>{const x=[...a].sort((p,q)=>p-q);return {median:+x[Math.floor(x.length/2)].toFixed(2),max:+x[x.length-1].toFixed(2)}};
    return JSON.stringify({per:window.__per,sync:s(sync),toFrame:s(frame),scrollBefore:before,scrollAfterRoundTrip:after});
  })()`));

  // --- nav auto-hide
  res.nav = JSON.parse(await ev(`(async()=>{
    const w=ms=>new Promise(r=>setTimeout(r,ms)); const app=document.querySelector('#app'); const main=document.querySelector('main');
    const o={};
    if(navPinned()) document.querySelector('#nav-pin').click();
    switchPage('home'); main.scrollTop=0; await w(300);
    main.scrollTop=900; await w(150); main.scrollTop=1400; await w(300);
    o.hiddenAfterScrollDown=app.classList.contains('nav-hidden');
    const t0=performance.now();
    document.querySelector('#nav-edge').dispatchEvent(new PointerEvent('pointerenter'));
    o.revealedImmediately=!app.classList.contains('nav-hidden');
    o.revealMs=+(performance.now()-t0).toFixed(2);
    const bar=document.querySelector('.topbar');
    bar.dispatchEvent(new PointerEvent('pointerleave')); await w(300);
    o.stillVisibleAt300ms=!app.classList.contains('nav-hidden');
    await w(450);
    o.hiddenAfter750ms=app.classList.contains('nav-hidden');
    document.querySelector('#nav-edge').dispatchEvent(new PointerEvent('pointerenter'));
    document.querySelector('#nav-pin').click(); await w(300);
    o.pinned=navPinned(); main.scrollTop=2000; await w(300);
    o.visibleWhilePinned=!app.classList.contains('nav-hidden');
    o.pinPersisted=await (typeof API!=='undefined'&&API.getState?API.getState().then(s=>!!((s.state||{}).preferences||{}).navPinned):Promise.resolve(null));
    document.querySelector('#nav-pin').click(); await w(200); main.scrollTop=0;
    return JSON.stringify(o);
  })()`));

  // --- scroll FPS on home grid
  res.scrollFps = JSON.parse(await ev(`(async()=>{
    const main=document.querySelector('main'); switchPage('home'); main.scrollTop=0; await new Promise(r=>setTimeout(r,300));
    let frames=0, long=0, last=performance.now(), t0=last, dir=1; const dur=3000;
    await new Promise(res=>{ const tick=()=>{ const n=performance.now(); frames++; if(n-last>33) long++; last=n; main.scrollTop+=dir*40; if(main.scrollTop>3000)dir=-1; if(main.scrollTop<=0)dir=1; if(n-t0<dur) requestAnimationFrame(tick); else res(); }; requestAnimationFrame(tick); });
    main.scrollTop=0;
    return JSON.stringify({fps:+(frames/((performance.now()-t0)/1000)).toFixed(1),framesOver33ms:long,frames});
  })()`));

  // --- TV sub-categories
  res.tv = JSON.parse(await ev(`(async()=>{
    const w=ms=>new Promise(r=>setTimeout(r,ms)); const o={};
    switchPage('home'); await w(200);
    const chips=()=>[...document.querySelectorAll('#aggregate-chips .chip')];
    o.topChips=chips().map(c=>c.textContent);
    const tv=chips().find(c=>c.textContent==='电视剧');
    if(!tv) return JSON.stringify({...o,error:'no 电视剧 chip'});
    tv.click(); await w(6000);
    const subs=chips().filter(c=>c.classList.contains('sub'));
    o.subChips=subs.map(c=>c.textContent);
    o.hkFirst=subs.length>0&&subs[0].textContent==='港剧';
    o.cardsAfterTv=document.querySelectorAll('#aggregate-grid .card').length;
    if(subs[0]){ subs[0].click(); await w(8000); o.firstSubCards=document.querySelectorAll('#aggregate-grid .card').length; o.firstSubActive=chips().find(c=>c.classList.contains('active'))?.textContent; }
    return JSON.stringify(o);
  })()`));

  // --- cover.localhost / CSP evidence
  res.cover = JSON.parse(await ev(`JSON.stringify((()=>{const a=[...document.querySelectorAll('img')];return {coverHost:a.filter(i=>(i.currentSrc||i.src).includes('cover.localhost')).length,loaded:a.filter(i=>i.naturalWidth>0).length}})())`));
  res.cspProblems = problems.filter(p => /Content Security Policy|CSP|violat|Refused to/i.test(p.text + p.src));
  res.consoleProblems = problems.slice(0, 15);
  fs.writeFileSync(out, JSON.stringify(res, null, 2));
  console.log(JSON.stringify(res, null, 2));
  kill(); process.exit(0);
})();
