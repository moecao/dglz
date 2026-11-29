const { spawn, execSync } = require('child_process'); const http = require('http');
const exe = process.argv[2]; const sleep = ms => new Promise(r => setTimeout(r, ms));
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
  console.log(await ev(`(async()=>{
    const el=document.querySelector('#page-settings'); const o={};
    const T=(k,f)=>{const t=performance.now(); f(); o[k]=+(performance.now()-t).toFixed(1);};
    // 逐段拆解：先激活但保持零高度，再强制样式/布局
    T('addActive',()=>el.classList.add('active'));
    T('styleRecalc',()=>getComputedStyle(el).height);
    T('layout',()=>el.offsetHeight);
    el.classList.remove('active');
    // 第二次作对照
    T('addActive2',()=>el.classList.add('active')); T('layout2',()=>el.offsetHeight); el.classList.remove('active');
    o.nodes=el.querySelectorAll('*').length;
    o.heavy=[...el.querySelectorAll('*')].filter(n=>{const s=getComputedStyle(n);return s.backdropFilter!=='none'||s.filter!=='none'||s.boxShadow!=='none'}).length;
    return JSON.stringify(o);
  })()`));
  kill(); process.exit(0);
})();
