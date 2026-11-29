// Asks the real WebView2 (via CDP) what GPU / video-decode status it reports.
// Usage: node diag_sysinfo.js <bench exe>
const { spawn, execSync } = require('child_process');
const http = require('http');
const exe = process.argv[2];
const sleep = ms => new Promise(r => setTimeout(r, ms));
const get = u => new Promise((res, rej) => http.get(u, r => { let b = ''; r.on('data', d => b += d); r.on('end', () => res(b)); }).on('error', rej));
const kill = () => { try { execSync('taskkill /F /T /IM siyecao-tv.exe', { stdio: 'ignore' }); } catch (e) {} };
(async () => {
  kill(); await sleep(1500);
  spawn(exe, [], { stdio: 'ignore' });
  let ver = null;
  for (let i = 0; i < 800 && !ver; i++) {
    try { ver = JSON.parse(await get('http://127.0.0.1:9222/json/version')); } catch (e) {}
    if (!ver) await sleep(50);
  }
  console.log('BROWSER', ver.Browser);
  // SystemInfo domain is only available on the browser-level target
  const ws = new WebSocket(ver.webSocketDebuggerUrl);
  await new Promise(r => ws.onopen = r);
  let id = 0; const pend = {};
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id && pend[d.id]) pend[d.id](d); };
  const send = (method, params = {}) => new Promise(r => { const i = ++id; pend[i] = r; ws.send(JSON.stringify({ id: i, method, params })); });
  await sleep(5000);
  const r = await send('SystemInfo.getInfo');
  if (r.error) { console.log('ERROR', JSON.stringify(r.error)); kill(); process.exit(1); }
  const info = r.result;
  console.log('GPU_DEVICES', JSON.stringify((info.gpu.devices || []).map(d => ({ vendor: d.vendorString, device: d.deviceString, driver: d.driverVersion }))));
  const fs = info.gpu.featureStatus || {};
  console.log('FEATURES', JSON.stringify({ video_decode: fs.video_decode, gpu_compositing: fs.gpu_compositing, rasterization: fs.rasterization, webgl: fs.webgl }));
  const vd = info.gpu.videoDecoding || [];
  console.log('HW_DECODE_PROFILES', vd.length, JSON.stringify(vd.slice(0, 12).map(p => p.profile + ' max ' + p.maxResolution.width + 'x' + p.maxResolution.height)));
  console.log('DRIVER_BUG_WORKAROUNDS', JSON.stringify(info.gpu.driverBugWorkarounds || []));
  kill();
  process.exit(0);
})();
