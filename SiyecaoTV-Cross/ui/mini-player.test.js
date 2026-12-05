const assert = require('assert');
const fs = require('fs');
const path = require('path');

const uiDir = __dirname;
const miniHtml = fs.readFileSync(path.join(uiDir, 'mini.html'), 'utf8');
assert(!/<style[\s>]/i.test(miniHtml), 'mini.html 不得包含内联 <style>，会被 CSP style-src \'self\' 拦截');
assert(/<link[^>]+href="mini\.css"/i.test(miniHtml), 'mini.html 必须引用外部 mini.css');
assert(!/\son\w+=/i.test(miniHtml), 'mini.html 不得包含内联事件处理器');
assert(fs.existsSync(path.join(uiDir, 'mini.css')), 'mini.css 必须存在');

const appJs = fs.readFileSync(path.join(uiDir, 'app.js'), 'utf8');
assert(appJs.includes("url.includes('/hls-cache/')"), '必须识别共享分片缓存 /hls-cache/');
assert(appJs.includes("url.includes('/authed/')"), '必须识别网盘认证流 /authed/');

const crossCap = JSON.parse(fs.readFileSync(path.resolve(uiDir, '../src-tauri/capabilities/default.json'), 'utf8'));
assert(crossCap.permissions.includes('core:window:allow-set-always-on-top'), 'Cross default.json 缺少 allow-set-always-on-top');

console.log('mini-player tests passed');
