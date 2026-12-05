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

// 严格 CSP：任何 HTML / JS 模板中不得残留内联事件处理器（onerror= 等）
for (const fname of ['index.html', 'mini.html', 'app.js', 'mini.js']) {
  const txt = fs.readFileSync(path.join(uiDir, fname), 'utf8');
  assert(!/\son(?:error|click|load|change|input)\s*=/i.test(txt), `${fname} 不得包含内联事件处理器`);
}
assert(!appJs.includes('S.aggregateSections'), '应使用 S.aggregateClasses 而非 S.aggregateSections');
assert(!appJs.includes("'ep-btn'"), '磁力选集按钮应使用 .ep 类名');

// P2-2: 合并重复预加速卡片，4 个预热开关与 #player-magnet-hot 均接入真实逻辑
const indexHtml = fs.readFileSync(path.join(uiDir, 'index.html'), 'utf8');
assert(!indexHtml.includes('settings-prefetch-toggle'), '不应保留重复的第二张预加速卡片');
assert(indexHtml.includes('id="set-prefetch-accel"'), '应将播放预取下一集开关合并入唯一预加速卡片');
assert(appJs.includes('S.prefs.preloadHome === false'), 'preloadHome 开关必须接入真实预热逻辑');
assert(appJs.includes('S.prefs.preloadPan !== false'), 'preloadPan 开关必须接入真实预热逻辑');
assert(appJs.includes('S.prefs.preloadActor !== false'), 'preloadActor 开关必须接入真实预热逻辑');
assert(appJs.includes('S.prefs.prefetchAccel === true'), 'prefetchAccel 开关必须接入下一集预取逻辑');
assert(appJs.includes("renderHotMagnetKeywords('#player-magnet-hot'"), '#player-magnet-hot 必须接入真实热搜词渲染');

// FEAT-1: 前端交互硬伤修复护栏
const stylesCss = fs.readFileSync(path.join(uiDir, 'styles.css'), 'utf8');
assert(appJs.includes('isTouch && pl.classList.contains(\'idle\')'), '触屏点屏应先唤出控制栏不误暂停');
assert(appJs.includes("mainEl.addEventListener('touchmove'"), '聚合首页第5页后触屏应可继续加载');
assert(appJs.includes('screen.orientation.lock(\'landscape\')'), '全屏应尝试自动锁定横屏');
assert(appJs.includes('&strict=1'), '卡片封面应带 strict=1 以触发真实豆瓣封面自愈');
assert(stylesCss.includes('@media (hover: none), (pointer: coarse)'), '触屏设备历史/收藏删除按钮必须常显');

// FEAT-5: Android TV 遥控器全链路适配护栏
const manifestPath = path.join(uiDir, '..', 'android-overlay', 'app', 'src', 'main', 'AndroidManifest.xml');
if (fs.existsSync(manifestPath)) {
  const manifestXml = fs.readFileSync(manifestPath, 'utf8');
  assert(manifestXml.includes('android.intent.category.LEANBACK_LAUNCHER'), 'AndroidManifest 必须声明 LEANBACK_LAUNCHER');
  assert(manifestXml.includes('android.hardware.touchscreen" android:required="false"'), 'AndroidManifest 必须声明非触屏兼容');
}
assert(stylesCss.includes('.card:focus-visible'), 'styles.css 必须为遥控器/键盘提供高对比焦点框');
assert(appJs.includes('function bindSpatialNavigation()'), 'app.js 必须实现二维方向键空间焦点导航');
assert(appJs.includes("e.key === 'MediaPlayPause'"), '播放器必须支持遥控器媒体播放/暂停键');

console.log('mini-player tests passed');
