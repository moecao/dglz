'use strict';

const { app, BrowserWindow, ipcMain, dialog, shell } = require('electron');
const path = require('node:path');
const fs = require('node:fs');
const http = require('node:http');
const https = require('node:https');
const { Readable } = require('node:stream');
const { pipeline } = require('node:stream/promises');
const { URL } = require('node:url');
const os = require('node:os');
const { randomUUID } = require('node:crypto');

// 兜底：主进程里的未捕获异常/未处理 Promise 不能弹系统错误框打断用户，只记录日志
process.on('uncaughtException', err => { console.error('[uncaught]', err); });
process.on('unhandledRejection', err => { console.error('[unhandled]', err); });

// ---------------------------------------------------------------- 常量

const SYNC_BASE = ''; // 服务器账号同步已移除
const DEVICE_TYPE = 'win';
const DEVICE_HEARTBEAT_MS = 2000;

const USER_AGENT =
  'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36';
const DOUBAN_MOBILE_USER_AGENT =
  'Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1';
const DOUBAN_LIST_URL = 'https://movie.douban.com/j/new_search_subjects';
const DOUBAN_DETAIL_URL = 'https://m.douban.com/rexxar/api/v2/subject/';
const DOUBAN_API_REFERER = 'https://m.douban.com/';
const DOUBAN_POSTER_REFERER = 'https://movie.douban.com/';
const DOUBAN_NOT_FOUND = '未找到与片名、年份和类型匹配的播放源';
// 所有分类统一按近期热门排序（sort=U），新片优先且都带正规海报；baseType 用于条目形态与内置目录兜底
const DOUBAN_TYPES = [
  { typeId: 'movie', typeName: '电影', tags: '电影', sort: 'U', baseType: '电影' },
  { typeId: 'tv', typeName: '电视剧', tags: '电视剧', sort: 'U', baseType: '电视剧' },
  { typeId: 'show', typeName: '综艺', tags: '综艺', sort: 'U', baseType: '综艺' },
  { typeId: 'anime', typeName: '动漫', tags: '动漫', sort: 'U', baseType: '动漫' },
  { typeId: 'documentary', typeName: '纪录片', tags: '纪录片', sort: 'U', baseType: '纪录片' },
  { typeId: 'us_tv', typeName: '美剧', tags: '美剧', sort: 'U', baseType: '电视剧' },
  { typeId: 'kr_tv', typeName: '韩剧', tags: '韩剧', sort: 'U', baseType: '电视剧' },
  { typeId: 'jp_tv', typeName: '日剧', tags: '日剧', sort: 'U', baseType: '电视剧' },
  { typeId: 'cn_tv', typeName: '国产剧', tags: '国产剧', sort: 'U', baseType: '电视剧' },
  { typeId: 'hk_tv', typeName: '港剧', tags: '港剧', sort: 'U', baseType: '电视剧' },
  { typeId: 'uk_tv', typeName: '英剧', tags: '英剧', sort: 'U', baseType: '电视剧' },
  { typeId: 'jp_anime', typeName: '日本动画', tags: '日本动画', sort: 'U', baseType: '动漫' },
  { typeId: 'cn_anime', typeName: '国产动画', tags: '国产动画', sort: 'U', baseType: '动漫' },
  { typeId: 'us_anime', typeName: '欧美动画', tags: '欧美动画', sort: 'U', baseType: '动漫' },
  { typeId: 'anime_movie', typeName: '动画电影', tags: '动画电影', sort: 'U', baseType: '动漫' },
  { typeId: 'suspense', typeName: '悬疑', tags: '悬疑', sort: 'U', baseType: '' },
  { typeId: 'scifi', typeName: '科幻', tags: '科幻', sort: 'U', baseType: '' },
  { typeId: 'comedy', typeName: '喜剧', tags: '喜剧', sort: 'U', baseType: '' },
  { typeId: 'action', typeName: '动作', tags: '动作', sort: 'U', baseType: '' },
  { typeId: 'romance', typeName: '爱情', tags: '爱情', sort: 'U', baseType: '' },
  { typeId: 'crime', typeName: '犯罪', tags: '犯罪', sort: 'U', baseType: '' },
  { typeId: 'horror', typeName: '恐怖', tags: '恐怖', sort: 'U', baseType: '' },
  { typeId: 'fantasy', typeName: '奇幻', tags: '奇幻', sort: 'U', baseType: '' }
];

const MIRRORS = [
  'https://cdn.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/anaer_meow.json',
  'https://fastly.jsdelivr.net/gh/hkuc/tvbox-config@main/tv/0/anaer_meow.json',
  'https://raw.gitmirror.com/hkuc/tvbox-config/main/tv/0/anaer_meow.json',
  'https://raw.githubusercontent.com/hkuc/tvbox-config/main/tv/0/anaer_meow.json',
  'https://cdn.jsdelivr.net/gh/gaotianliuyun/gao@master/0827.json',
  'https://fastly.jsdelivr.net/gh/gaotianliuyun/gao@master/0827.json',
  'https://raw.gitmirror.com/gaotianliuyun/gao/master/0827.json',
  'https://raw.githubusercontent.com/gaotianliuyun/gao/master/0827.json',
  'https://cdn.jsdelivr.net/gh/liu673cn/box@main/m.json',
  'https://fastly.jsdelivr.net/gh/liu673cn/box@main/m.json',
  'https://raw.gitmirror.com/liu673cn/box/main/m.json',
  'https://raw.githubusercontent.com/liu673cn/box/main/m.json',
  // —— xyq254245/xyqonlinerule ——
  'https://cdn.jsdelivr.net/gh/xyq254245/xyqonlinerule@main/XYQTVBox.json',
  'https://fastly.jsdelivr.net/gh/xyq254245/xyqonlinerule@main/XYQTVBox.json',
  'https://raw.githubusercontent.com/xyq254245/xyqonlinerule/main/XYQTVBox.json'
];

/** 设置页展示用：内置智能源列表 */
function allMirrors() {
  return MIRRORS.slice();
}

/** 配置源请求头：当前内置源均无需特殊 UA */
function configHeaders(url) {
  return {};
}

const LIVE_MIRRORS = [
  'https://cdn.jsdelivr.net/gh/vbskycn/iptv@master/tv/iptv4.txt',
  'https://raw.gitmirror.com/vbskycn/iptv/master/tv/iptv4.txt',
  'https://raw.githubusercontent.com/vbskycn/iptv/master/tv/iptv4.txt',
  'https://cdn.jsdelivr.net/gh/ssili126/tv@main/itvlist.txt',
  'https://raw.githubusercontent.com/ssili126/tv/main/itvlist.txt'
];

const ADULT_SITE_WORDS = [
  '成人影院', '成人专区', '成人片', '成人视频', '成人网站',
  '黄站', '黃站', '黄色网站', '色情网', '情色网',
  '三级片', '三级影院', '三級片', '三級影院',
  '福利站', '福利影', '福利播', '福利吧', '福利av',
  '激情影院', '激情视频', '18禁', '18+', 'av影院', 'av基地', 'av天堂', 'av影片',
  'porn', 'sex.com', 'sexvideo'
];

const ADULT_WORDS = [
  '成人片', '成人视频', '色情', '情色', '三级片', '三级', '性爱', '做爱',
  '乱伦', '女优', '18禁', '人妻', '里番', '强奸', '淫兽', '中出',
  '无码', '有码', '巨乳', '激情戏', '调教', '肉棒', '屄', '精液',
  '三级', '三級', '性愛', '做愛', '亂倫', '無碼', '有碼', '口交',
  '肛交', '性奴', '母狗', '婊子', '荡妇', '淫妇', '艳妻', '乳交'
];

// 分类排序用的疑似成人分类词：只影响排列顺序，不隐藏、不过滤内容。
const SENSITIVE_CATEGORY_WORDS = [
  '福利', '福利视频', '网红', '网红主播', '主播', '写真', '套图', '丝袜', '尤物', '女神',
  '模特', '私密', '秀人网', '秀人', '尤果网', '尤果', '推女神', 'DGC套图', '尤蜜荟', '尤蜜',
  '模特学院', '尤物馆', '优星馆', '蜜桃社', '蜜桃', '嗲味生活', '嗲味', '星乐园', '花の颜',
  '花漾', '花颜', '星颜社', '星颜', '画语界', '海外抖音', '波罗社', '魅影社', '哔哔图',
  '情趣', '自拍', '偷拍', '午夜', '夜色', '微女郎', '糖果画报', '女郎'
];

function isSensitiveCategory(name) {
  const t = String(name || '').toLowerCase();
  if (!t) return false;
  if (ADULT_WORDS.some(w => t.includes(w.toLowerCase()))) return true;
  return SENSITIVE_CATEGORY_WORDS.some(w => t.includes(w.toLowerCase()));
}

// ---------------------------------------------------------------- 状态

let mainWindow = null;
let proxyServer = null;
let proxyBase = '';
let config = null;
let mirrorIndex = 0;
let currentConfigLabel = '';

/** 内置配置源列表：仓库名 + 加速方式，供设置页手动切换 */
function mirrorMeta(index) {
  const list = allMirrors();
  const url = list[index] || '';
  const repo = url.includes('hkuc/tvbox-config') ? '主源 anaer_meow'
    : url.includes('gaotianliuyun/gao') ? '备用源 0827'
    : url.includes('liu673cn/box') ? '备用源 m.json'
    : url.includes('xyqonlinerule') ? '备用源 XYQTVBox'
    : '内置源';
  const proxy = url.includes('fastly') ? 'Fastly CDN'
    : url.includes('cdn.jsdelivr.net') ? 'jsDelivr CDN'
    : url.includes('gitmirror') ? 'gitmirror'
    : url.includes('raw.githubusercontent') ? 'GitHub Raw'
    : '直连';
  return { index, url, label: repo + ' · ' + proxy, fallback: false };
}

function stateFile() {
  return path.join(app.getPath('userData'), 'state.json');
}
function configCacheFile() {
  return path.join(app.getPath('userData'), 'config.json');
}
function liveCacheFile() {
  return path.join(app.getPath('userData'), 'live.txt');
}

const defaultState = {
  preferences: {
    useCustomConfig: false,
    customConfigURL: '',
    preferredSiteKey: '',
    homeMode: 'aggregate',
    doubanHome: true,
    adultFilter: false,
    danmakuEnabled: true,
    alwaysOnTop: false,
    danmakuSize: 20,
    danmakuOpacity: 0.9,
    mirrorIndex: 0,
    deviceId: '',
    deviceName: '',
    syncUsername: '',
    syncToken: ''
  },
  history: [],
  favorites: []
};

let appState = null;

function loadState() {
  try {
    const raw = fs.readFileSync(stateFile(), 'utf8');
    const parsed = JSON.parse(raw);
    appState = {
      preferences: { ...defaultState.preferences, ...(parsed.preferences || {}) },
      history: Array.isArray(parsed.history) ? parsed.history : [],
      favorites: Array.isArray(parsed.favorites) ? parsed.favorites : []
    };
  } catch (_) {
    appState = JSON.parse(JSON.stringify(defaultState));
  }
  // 成人内容限制已取消：忽略历史偏好，始终不过滤
  appState.preferences.adultFilter = false;
  mirrorIndex = Number(appState.preferences.mirrorIndex) || 0;
  if (!appState.preferences.deviceId) appState.preferences.deviceId = randomUUID();
  if (!appState.preferences.deviceName) appState.preferences.deviceName = os.hostname() || 'Windows 设备';
}

function saveState(patch) {
  if (!patch || typeof patch !== 'object') return appState;
  if (patch.preferences) {
    appState.preferences = { ...appState.preferences, ...patch.preferences };
    mirrorIndex = Number(appState.preferences.mirrorIndex) || 0;
    if ('alwaysOnTop' in patch.preferences && mainWindow) {
      mainWindow.setAlwaysOnTop(appState.preferences.alwaysOnTop === true);
    }
  }
  if (Array.isArray(patch.history)) appState.history = patch.history;
  if (Array.isArray(patch.favorites)) appState.favorites = patch.favorites;
  try {
    fs.mkdirSync(path.dirname(stateFile()), { recursive: true });
    const tmp = stateFile() + '.tmp';
    fs.writeFileSync(tmp, JSON.stringify(appState));
    fs.renameSync(tmp, stateFile());
  } catch (e) {
    console.error('[state] 保存失败', e.message);
  }
  return appState;
}

// ---------------------------------------------------------------- 账号同步与跨端投屏

let deviceTimer = null;
let devicePlaying = null;
/** 已下发给渲染进程的投屏指令，避免服务端未及时收到 ack 时每 2 秒重复下发导致反复重播 */
const dispatchedCommands = new Map();

/** 调用 NAS 同步服务：登录态自动带 Bearer token，非 2xx 或 ok:false 都抛错 */
async function syncRequest(pathname, options = {}) {
  if (!SYNC_BASE) throw new Error('服务器同步已停用');
  const { method = 'GET', body = null, auth = true } = options;
  const headers = { 'Content-Type': 'application/json' };
  if (auth) {
    const token = appState && appState.preferences.syncToken;
    if (!token) throw new Error('请先登录账号');
    headers.Authorization = 'Bearer ' + token;
  }
  const r = await httpRequest(SYNC_BASE + pathname, {
    method,
    headers,
    timeout: 12,
    body: body == null ? null : JSON.stringify(body)
  });
  let data = null;
  try { data = JSON.parse(r.buffer.toString('utf8')); } catch (_) {}
  if (!r.ok || !(data && data.ok)) {
    throw new Error((data && data.error) || ('网络错误 ' + r.status));
  }
  return data;
}

async function syncAuth(pathname, username, password) {
  const user = String(username || '').trim();
  const pass = String(password || '');
  if (!user || !pass) throw new Error('请输入用户名和密码');
  const data = await syncRequest(pathname, { method: 'POST', auth: false, body: { username: user, password: pass } });
  saveState({ preferences: { syncUsername: user, syncToken: data.token || '' } });
  // 登录/注册后先把本地全量历史与收藏推上去，再接上下载循环
  syncUploadHistory().catch(() => {});
  startDeviceLoop();
  startSyncLoop();
  return {
    ok: true,
    username: user,
    token: data.token || '',
    deviceId: appState.preferences.deviceId,
    deviceName: appState.preferences.deviceName
  };
}

async function deviceHeartbeat() {
  const prefs = appState && appState.preferences;
  if (!prefs || !prefs.syncToken) return;
  try {
    const data = await syncRequest('/device/heartbeat', {
      method: 'POST',
      body: { id: prefs.deviceId, name: prefs.deviceName, type: DEVICE_TYPE, playing: devicePlaying }
    });
    const commands = Array.isArray(data.commands) ? data.commands : [];
    const now = Date.now();
    for (const [id, at] of dispatchedCommands) {
      if (now - at > 10 * 60 * 1000) dispatchedCommands.delete(id);
    }
    for (const cmd of commands) {
      if (!cmd || !cmd.id) continue;
      if (dispatchedCommands.has(cmd.id)) continue;
      dispatchedCommands.set(cmd.id, now);
      if (mainWindow && !mainWindow.isDestroyed()) {
        try { if (mainWindow.isMinimized()) mainWindow.restore(); } catch (_) {}
        mainWindow.show();
        mainWindow.focus();
        mainWindow.webContents.send('remote:command', { id: cmd.id, payload: cmd.payload || {} });
      } else {
        await syncRequest('/play/ack', { method: 'POST', body: { id: cmd.id } }).catch(() => {});
      }
    }
  } catch (_) {
    // 网络抖动很常见，心跳失败静默等待下一轮，不能影响主进程
  }
}

function startDeviceLoop() {
  return; // 服务器同步已移除
  if (!appState || !appState.preferences.syncToken) return;
  if (deviceTimer) return;
  deviceTimer = setInterval(() => { deviceHeartbeat(); }, DEVICE_HEARTBEAT_MS);
  deviceHeartbeat();
}

function stopDeviceLoop() {
  if (deviceTimer) {
    clearInterval(deviceTimer);
    deviceTimer = null;
  }
}

// ---------------------------------------------------------------- 播放记录云同步（与 mac/安卓共用 /sync 协议）

let syncUploadTimer = null;
let syncUploadPending = false;
let syncLoopTimer = null;

function recordId(siteKey, vodId) {
  return String(siteKey || '') + '|' + String(vodId || '');
}

// 收藏与播放记录共用 /sync 通道：id 前缀 fav| + kind=favorite，读取端据此分流
let pendingFavoriteTombstones = [];

function favoriteRecordId(f) {
  return 'fav|' + String((f && f.id) || '');
}

function isFavoriteRecord(r) {
  if (!r) return false;
  if (r.kind === 'favorite') return true;
  return String(r.id || '').startsWith('fav|');
}

function favoriteToRecord(f) {
  const src = (Array.isArray(f.sources) && f.sources[0]) || {};
  return {
    id: favoriteRecordId(f),
    kind: 'favorite',
    name: f.name || '',
    pic: f.pic || '',
    siteKey: src.siteKey || '',
    siteName: src.siteName || '',
    vodId: src.vodId ? String(src.vodId) : '',
    flag: '',
    episodeIndex: 0,
    episodeRemarks: '',
    position: 0,
    updatedAt: Number(f.updatedAt) || Date.now()
  };
}

function favoritesToRecords() {
  return (appState.favorites || []).filter(f => f && f.id).map(favoriteToRecord);
}

/** 同一部片（归一化片名）只保留最新收藏，避免不同站点/线路产生重复封面 */
function dedupeFavorites(list) {
  const map = new Map();
  for (const f of Array.isArray(list) ? list : []) {
    if (!f) continue;
    const key = String(normalizeName(f.name) || f.id || f.name || '');
    if (!key) continue;
    const prev = map.get(key);
    if (!prev || (Number(f.updatedAt) || 0) > (Number(prev.updatedAt) || 0)) map.set(key, f);
  }
  return Array.from(map.values()).sort((a, b) => (Number(b.updatedAt) || 0) - (Number(a.updatedAt) || 0));
}

function favoriteTombstone(f) {
  return { id: favoriteRecordId(f), kind: 'favorite', deleted: true, updatedAt: Date.now() };
}

/** 渲染进程保存收藏后，把被移除的收藏转成删除墓碑，否则会被其它设备同步回来 */
function queueRemovedFavorites(before, after) {
  const beforeList = Array.isArray(before) ? before : [];
  const nextIds = new Set((Array.isArray(after) ? after : []).map(favoriteRecordId));
  const removed = beforeList.filter(f => f && f.id && !nextIds.has(favoriteRecordId(f)));
  if (!removed.length) return;
  pendingFavoriteTombstones = pendingFavoriteTombstones.concat(removed.map(favoriteTombstone));
}

/** 本地记录 → 服务端记录（position / updatedAt 都用毫秒整数，服务端按 int64 解码） */
function historyToRecords() {
  const out = [];
  for (const h of (appState.history || [])) {
    const v = h.video || {};
    const siteKey = v.siteKey || '';
    const vodId = v.vodId ? String(v.vodId) : '';
    if (!siteKey || !vodId) continue;
    out.push({
      id: recordId(siteKey, vodId),
      name: h.name || v.name || '',
      pic: v.pic || h.pic || '',
      siteKey,
      siteName: v.siteName || '',
      vodId,
      flag: h.lineFlag || '',
      episodeIndex: Number(h.epIndex) || 0,
      episodeRemarks: h.epName || '',
      position: Math.round((Number(h.position) || 0) * 1000),
      updatedAt: Number(h.updatedAt) || Date.now()
    });
  }
  return out;
}

function notifyHistoryUpdated(status) {
  if (mainWindow && !mainWindow.isDestroyed()) {
    mainWindow.webContents.send('sync:updated', {
      history: appState.history,
      favorites: appState.favorites,
      status: status || ''
    });
  }
}

async function syncUploadHistory() {
  return { ok: false, error: '服务器同步已停用' };
  if (!appState || !appState.preferences.syncToken) return { ok: false, error: '请先登录账号' };
  try {
    const records = historyToRecords().concat(favoritesToRecords()).concat(pendingFavoriteTombstones);
    const data = await syncRequest('/sync', { method: 'POST', body: { records } });
    pendingFavoriteTombstones = [];
    return { ok: true, count: records.length, username: data.username };
  } catch (e) {
    return { ok: false, error: e.message };
  }
}

/** 拉取云端记录并按「站点+影片ID」合并，播放中不合并，避免打断正在看的进度 */
async function syncDownloadHistory(silent) {
  return { ok: false, error: '服务器同步已停用' };
  if (!appState || !appState.preferences.syncToken) return { ok: false, error: '请先登录账号' };
  if (devicePlaying) return { ok: true, merged: 0, history: appState.history, favorites: appState.favorites };
  try {
    const data = await syncRequest('/sync', { method: 'GET' });
    const records = Array.isArray(data.records) ? data.records : [];
    const historyRecords = [];
    const favoriteRecords = [];
    for (const r of records) {
      if (!r) continue;
      if (isFavoriteRecord(r)) favoriteRecords.push(r);
      else historyRecords.push(r);
    }
    const deletedIds = new Set();
    for (const r of historyRecords) if (r.deleted && r.id) deletedIds.add(String(r.id));
    let list = Array.isArray(appState.history) ? appState.history.slice() : [];
    let merged = 0;
    if (deletedIds.size) {
      const before = list.length;
      list = list.filter(h => {
        const v = h.video || {};
        return !deletedIds.has(recordId(v.siteKey, v.vodId));
      });
      merged += before - list.length;
    }
    for (const r of historyRecords) {
      if (!r || r.deleted) continue;
      const siteKey = r.siteKey ? String(r.siteKey) : '';
      const vodId = r.vodId ? String(r.vodId) : '';
      if (!siteKey || !vodId) continue;
      const pos = Math.round((Number(r.position) || 0) / 1000);
      const updatedAt = Number(r.updatedAt) || 0;
      const idx = list.findIndex(h => {
        const v = h.video || {};
        return String(v.siteKey || '') === siteKey && String(v.vodId || '') === vodId;
      });
      if (idx >= 0) {
        const cur = list[idx];
        if (updatedAt <= (Number(cur.updatedAt) || 0)) continue;
        if (r.flag) { cur.lineFlag = r.flag; cur.lineName = r.siteName || cur.lineName; }
        if ((Number(r.episodeIndex) || 0) > 0) cur.epIndex = Number(r.episodeIndex);
        if (r.episodeRemarks) cur.epName = r.episodeRemarks;
        cur.position = pos;
        cur.updatedAt = updatedAt;
        if (r.pic && !cur.pic) cur.pic = r.pic;
        merged++;
      } else {
        list.push({
          id: recordId(siteKey, vodId),
          name: r.name || '',
          pic: r.pic || '',
          video: { name: r.name || '', pic: r.pic || '', siteKey, siteName: r.siteName || '', vodId },
          lineId: '',
          lineName: r.siteName || '',
          lineFlag: r.flag || '',
          epIndex: Number(r.episodeIndex) || 0,
          epName: r.episodeRemarks || '',
          epUrl: '',
          position: pos,
          duration: 0,
          updatedAt: updatedAt || Date.now()
        });
        merged++;
      }
    }
    // 收藏合并：墓碑按 id 删除（本地更新过的不删），云端新增/更新按时间合并
    let favList = Array.isArray(appState.favorites) ? appState.favorites.slice() : [];
    let favMerged = 0;
    if (favoriteRecords.length) {
      const tombTimes = new Map();
      const latest = new Map();
      for (const r of favoriteRecords) {
        const id = String(r.id || '');
        if (!id) continue;
        const ts = Number(r.updatedAt) || 0;
        if (r.deleted) {
          tombTimes.set(id, Math.max(tombTimes.get(id) || 0, ts));
        } else {
          const prev = latest.get(id);
          if (!prev || ts > (Number(prev.updatedAt) || 0)) latest.set(id, r);
        }
      }
      for (const [id, ts] of tombTimes) {
        const idx = favList.findIndex(f => favoriteRecordId(f) === id);
        if (idx < 0) continue;
        if ((Number(favList[idx].updatedAt) || 0) > ts) continue;
        favList.splice(idx, 1);
        favMerged++;
      }
      for (const [id, r] of latest) {
        const ts = Number(r.updatedAt) || 0;
        const idx = favList.findIndex(f => favoriteRecordId(f) === id);
        if (idx >= 0) {
          if (ts <= (Number(favList[idx].updatedAt) || 0)) continue;
          if (r.name) favList[idx].name = r.name;
          if (r.pic) favList[idx].pic = r.pic;
          if (!Array.isArray(favList[idx].sources) && r.siteKey && r.vodId) {
            favList[idx].sources = [{
              name: r.name || '', pic: r.pic || '', siteKey: r.siteKey,
              siteName: r.siteName || '', vodId: String(r.vodId)
            }];
          }
          favList[idx].updatedAt = ts;
          favMerged++;
        } else {
          favList.push({
            id: id.slice(4),
            name: r.name || '',
            pic: r.pic || '',
            year: '',
            area: '',
            typeName: '',
            remarks: '',
            content: '',
            sources: (r.siteKey && r.vodId) ? [{
              name: r.name || '', pic: r.pic || '', siteKey: r.siteKey,
              siteName: r.siteName || '', vodId: String(r.vodId)
            }] : null,
            updatedAt: ts || Date.now()
          });
          favMerged++;
        }
      }
      if (favMerged > 0) favList.sort((a, b) => (Number(b.updatedAt) || 0) - (Number(a.updatedAt) || 0));
    }
    // 同名收藏只保留最新一条，历史遗留的重复项也在这里收敛
    const beforeFavCount = Array.isArray(appState.favorites) ? appState.favorites.length : 0;
    favList = dedupeFavorites(favList);
    if (favList.length < beforeFavCount) favMerged += beforeFavCount - favList.length;
    if (merged > 0 || favMerged > 0) {
      list.sort((a, b) => (Number(b.updatedAt) || 0) - (Number(a.updatedAt) || 0));
      if (list.length > 500) list.length = 500;
      appState.history = list;
      appState.favorites = favList;
      saveState({ history: list, favorites: favList });
      const msg = favMerged > 0
        ? '已同步 ' + merged + ' 条播放记录 · ' + favMerged + ' 部收藏'
        : '已同步 ' + merged + ' 条播放记录';
      if (!silent) notifyHistoryUpdated(msg);
      else notifyHistoryUpdated('');
    }
    return { ok: true, merged, favMerged, history: appState.history, favorites: appState.favorites };
  } catch (e) {
    if (!silent) notifyHistoryUpdated('同步失败：' + e.message);
    return { ok: false, error: e.message, history: appState.history, favorites: appState.favorites };
  }
}

/** 记录变化后延迟上传，播放中先挂起，避免频繁请求 */
function scheduleSyncUpload() {
  return; // 服务器同步已移除
  if (!appState || !appState.preferences.syncToken) return;
  if (devicePlaying) { syncUploadPending = true; return; }
  clearTimeout(syncUploadTimer);
  syncUploadTimer = setTimeout(() => {
    syncUploadTimer = null;
    syncUploadHistory().catch(() => {});
  }, 4000);
}

function startSyncLoop() {
  return; // 服务器同步已移除
  if (!appState || !appState.preferences.syncToken) return;
  if (syncLoopTimer) return;
  if (!devicePlaying) syncDownloadHistory(true).catch(() => {});
  syncLoopTimer = setInterval(() => {
    if (!devicePlaying) syncDownloadHistory(true).catch(() => {});
  }, 60000);
}

function stopSyncLoop() {
  if (syncLoopTimer) {
    clearInterval(syncLoopTimer);
    syncLoopTimer = null;
  }
  clearTimeout(syncUploadTimer);
  syncUploadTimer = null;
  syncUploadPending = false;
}

// ---------------------------------------------------------------- HTTP

function decodeBody(buf, contentType) {
  const text = buf.toString('utf8');
  // 极少数源返回非 UTF-8，这里只做 UTF-8；失败时退回 latin1
  return text.includes('\uFFFD') ? buf.toString('latin1') : text;
}

async function httpRequest(url, options = {}) {
  const { headers = {}, timeout = 12, method = 'GET', body = null } = options;
  const h = { 'User-Agent': USER_AGENT, ...headers };
  const init = {
    method,
    headers: h,
    redirect: 'follow',
    signal: AbortSignal.timeout(Math.max(1, timeout) * 1000)
  };
  if (body != null) init.body = body;
  const res = await fetch(url, init);
  const buf = Buffer.from(await res.arrayBuffer());
  return {
    status: res.status,
    ok: res.status >= 200 && res.status < 400,
    url: res.url || url,
    headers: res.headers,
    buffer: buf
  };
}

async function fetchText(url, options = {}) {
  const r = await httpRequest(url, options);
  if (!r.ok) throw new Error('网络错误 ' + r.status);
  if (!r.buffer.length) throw new Error('没有数据');
  return decodeBody(r.buffer, r.headers.get('content-type'));
}

async function fetchJson(url, options = {}) {
  const text = await fetchText(url, options);
  const cleaned = text.replace(/\uFEFF/g, '');
  const start = cleaned.search(/[{\[]/);
  const jsonText = start >= 0 ? cleaned.slice(start) : cleaned;
  try {
    return JSON.parse(jsonText);
  } catch (_) {
    throw new Error('数据解析失败');
  }
}

function flexString(v) {
  if (typeof v === 'string') return v;
  if (typeof v === 'number' && Number.isFinite(v)) return String(v);
  return '';
}

function buildURL(base, params) {
  try {
    const u = new URL(base);
    for (const [k, v] of params) {
      u.searchParams.delete(k);
      u.searchParams.append(k, v);
    }
    return u.toString();
  } catch (_) {
    return null;
  }
}

// ---------------------------------------------------------------- 配置

function isAdultSite(site) {
  const t = ((site.name || '') + ' ' + ((site.categories || []).join(' '))).toLowerCase().replace(/-/g, '');
  return ADULT_SITE_WORDS.some(w => t.includes(w.toLowerCase()));
}

function cleanSiteTitle(s) {
  return String(s.name || '未命名站点').replace(/^\d+[-—－.、]\s*/, '');
}

// 内置 4K 直连 CMS 源：均为苹果 CMS 直连接口，带「4K电影」分类，
// 解析配置后按 key 幂等补齐，保证老缓存升级后也能拿到新增源
const BUILTIN_EXTRA_SITES = [
  { key: 'syc_uhd_zuida', name: '4K·最大资源', type: 1, api: 'https://zuidazy.co/api.php/provide/vod/', searchable: 1, quickSearch: 1 },
  { key: 'syc_uhd_zuida2', name: '4K·最大备用', type: 1, api: 'https://api.zuidapi.com/api.php/provide/vod/', searchable: 1, quickSearch: 1 },
  { key: 'syc_uhd_zuida3', name: '4K·最大镜像', type: 1, api: 'https://zuida.xyz/api.php/provide/vod/', searchable: 1, quickSearch: 1 },
  { key: 'syc_uhd_niuniu', name: '4K·牛牛资源', type: 1, api: 'https://niuniuzy3.com/api.php/provide/vod/', searchable: 1, quickSearch: 1 },
  { key: 'syc_uhd_niuniu2', name: '4K·牛牛镜像', type: 1, api: 'https://niuniuzy6.com/api.php/provide/vod/', searchable: 1, quickSearch: 1 },
  { key: 'syc_uhd_yaya', name: '4K·丫丫资源', type: 1, api: 'https://yayazy2.com/api.php/provide/vod/', searchable: 1, quickSearch: 1 },
  { key: 'syc_uhd_shandian', name: '4K·闪电资源', type: 1, api: 'https://sdzyapi.com/api.php/provide/vod/', searchable: 1, quickSearch: 1 },
  { key: 'syc_uhd_shandian2', name: '4K·闪电镜像', type: 1, api: 'https://shandianzy.com/api.php/provide/vod/', searchable: 1, quickSearch: 1 },
  { key: 'syc_uhd_ok', name: '4K·OK资源', type: 1, api: 'https://api.okzyw.net/api.php/provide/vod/', searchable: 1, quickSearch: 1 }
];

function withBuiltinExtraSites(sites) {
  const list = Array.isArray(sites) ? sites.slice() : [];
  const keys = new Set(list.map(s => String((s && s.key) || '')));
  for (const site of BUILTIN_EXTRA_SITES) {
    if (keys.has(site.key)) continue;
    keys.add(site.key);
    list.push({ ...site });
  }
  return list;
}

function normalizeConfig(raw) {
  const obj = raw && typeof raw === 'object' ? raw : null;
  if (!obj) return null;
  const cfg = obj.data && typeof obj.data === 'object' && !Array.isArray(obj.data) && obj.data.sites ? obj.data : obj;
  if (!Array.isArray(cfg.sites)) return null;
  return {
    sites: withBuiltinExtraSites(cfg.sites),
    parses: Array.isArray(cfg.parses) ? cfg.parses : [],
    lives: Array.isArray(cfg.lives) ? cfg.lives : [],
    flags: Array.isArray(cfg.flags) ? cfg.flags : []
  };
}

function rebuildSites() {
  if (!config) return [];
  const adult = appState.preferences.adultFilter !== false;
  let sites = config.sites.filter(s => {
    const api = String(s.api || '');
    const type = s.type == null ? 1 : Number(s.type);
    return api.startsWith('http') && (type === 1 || type === 0);
  });
  if (adult) sites = sites.filter(s => !isAdultSite(s));
  return sites.map(s => ({
    key: String(s.key || s.api || s.name || 'unknown'),
    name: String(s.name || '未命名站点'),
    title: cleanSiteTitle(s),
    api: String(s.api || '').replace(/\?$/, ''),
    type: s.type == null ? 1 : Number(s.type),
    searchable: s.searchable == null ? 1 : Number(s.searchable),
    quickSearch: s.quickSearch == null ? 1 : Number(s.quickSearch),
    categories: Array.isArray(s.categories) ? s.categories : []
  }));
}

function currentSites() {
  return rebuildSites();
}

function siteForKey(key) {
  return currentSites().find(s => s.key === key) || null;
}

/**
 * 兼容把 JSON 配置以 base64 形式追加在图片末尾返回的特殊格式。
 * 这里提取「8 位字母数字 + **」之后的内容做 base64 解码，得到纯 JSON。
 */
function decodeImageConfig(text) {
  const s = String(text || '');
  const head = s.replace(/^\uFEFF/, '').trimStart();
  if (!head || head.startsWith('{') || head.startsWith('[')) return s;
  // 分隔符固定为「8 位字母数字 + **」，从尾部找避免图片二进制误判
  const sep = s.lastIndexOf('**');
  if (sep < 8) return s;
  if (!/^[A-Za-z0-9]{8}$/.test(s.slice(sep - 8, sep))) return s;
  const encoded = s.slice(sep + 2).replace(/[^A-Za-z0-9+/=]/g, '');
  if (encoded.length < 32) return s;
  try {
    const decoded = Buffer.from(encoded, 'base64').toString('utf8');
    if (decoded.trimStart().startsWith('{')) return decoded;
  } catch (_) {}
  return s;
}

function parseConfigText(text) {
  let body = decodeImageConfig(text).replace(/\uFEFF/g, '').replace(/^\s*/, '');
  try {
    return normalizeConfig(JSON.parse(body));
  } catch (_) {}
  // 容错：去掉注释与尾逗号再试一次
  try {
    body = body
      .replace(/\/\*[\s\S]*?\*\//g, '')
      .replace(/^\s*\/\/.*$/gm, '')
      .replace(/,\s*([}\]])/g, '$1');
    return normalizeConfig(JSON.parse(body));
  } catch (_) {
    return null;
  }
}

async function loadConfig(force, opts) {
  if (config && !force) return { ok: true, siteCount: currentSites().length, source: currentConfigLabel };
  const prefs = appState.preferences;
  let lastError = '';

  // 用户在设置面板手动指定某个镜像 / 自定义源时：只加载这一个，
  // 不做镜像回退遍历，也不因 0 个可用站点而拒绝——尊重用户选择，
  // 仅在站点全为本端不支持的 spider / drpy 类型时给出警告。
  // 一旦用户手动选过（prefs.exactConfigURL 被记录），后续启动 / 刷新也走精确加载，
  // 避免因该源 0 可用站点被自动遍历覆盖、跳回第一个源。
  // 但若精确加载本身失败（网络 / 解析错误），说明源已不可用，自动清除锁定并切回自动模式。
  const exactUrl = (opts && opts.exactUrl ? String(opts.exactUrl).trim() : '') || (prefs.exactConfigURL || '');
  if (exactUrl) {
    let failReason = '';
    try {
      let text;
      if (exactUrl.startsWith('http://') || exactUrl.startsWith('https://')) {
        text = await fetchText(exactUrl, { headers: configHeaders(exactUrl), timeout: 20 });
      } else {
        const p = exactUrl.replace(/^file:\/\//, '');
        text = fs.readFileSync(p, 'utf8');
      }
      const cfg = parseConfigText(text);
      if (cfg) {
        config = cfg;
        const idx = MIRRORS.indexOf(exactUrl);
        if (idx >= 0) {
          mirrorIndex = idx;
          appState.preferences.mirrorIndex = idx;
          appState.preferences.useCustomConfig = false;
          currentConfigLabel = 'mirror#' + idx;
        } else {
          currentConfigLabel = '自定义 · ' + exactUrl;
        }
        appState.preferences.exactConfigURL = exactUrl;
        saveState();
        try {
          fs.mkdirSync(path.dirname(configCacheFile()), { recursive: true });
          fs.writeFileSync(configCacheFile(), decodeImageConfig(text));
        } catch (_) {}
        // 内置镜像可用站点过少：配置残缺或接口已失效，放弃锁定，改走自动择优
        const count = currentSites().length;
        if (idx >= 0 && count < 2) {
          appState.preferences.exactConfigURL = '';
          appState.preferences.useCustomConfig = false;
          appState.preferences.mirrorIndex = 0;
          mirrorIndex = 0;
          saveState();
          return loadConfig(true);
        }
        // 0 站点：源可达但本端不支持其站点类型，保留用户选择并提示，不切回
        const warn = count === 0
          ? '已选择该源，但它的站点依赖 spider / drpy，本端暂无法播放，已保留你的选择'
          : null;
        return { ok: true, siteCount: count, source: currentConfigLabel, warning: warn };
      }
      failReason = '配置解析失败';
    } catch (e) {
      failReason = '源拉取失败：' + e.message;
    }
    // 精确加载失败 → 源不可用，清除锁定，自动切回自动模式
    appState.preferences.exactConfigURL = '';
    appState.preferences.useCustomConfig = false;
    appState.preferences.mirrorIndex = 0;
    mirrorIndex = 0;
    saveState();
    const r = await loadConfig(true);
    if (r.ok) r.warning = '所选源不可用（' + failReason + '），已自动切回自动模式';
    return r;
  }

  if (prefs.useCustomConfig) {
    const url = String(prefs.customConfigURL || '').trim();
    if (!url) return { ok: false, error: '请先在设置中填写自定义配置地址' };
    try {
      let text;
      if (url.startsWith('http://') || url.startsWith('https://')) {
        text = await fetchText(url, { headers: configHeaders(url), timeout: 20 });
      } else {
        const p = url.replace(/^file:\/\//, '');
        text = fs.readFileSync(p, 'utf8');
      }
      const cfg = parseConfigText(text);
      if (!cfg) return { ok: false, error: '自定义配置解析失败，请确认 JSON 格式' };
      config = cfg;
      currentConfigLabel = '自定义 · ' + url;
      // 手动选择自定义源时尊重用户意图：0 个可用站点只给警告，不拒绝
      try {
        fs.mkdirSync(path.dirname(configCacheFile()), { recursive: true });
        fs.writeFileSync(configCacheFile(), decodeImageConfig(text));
      } catch (_) {}
      const warn = currentSites().length === 0
        ? '已加载该配置，但它的站点依赖 spider / drpy，本端暂无法播放'
        : null;
      return { ok: true, siteCount: currentSites().length, source: currentConfigLabel, warning: warn };
    } catch (e) {
      return { ok: false, error: '自定义源拉取失败：' + e.message };
    }
  }

  // 聚合首页需要多个点播源，至少要找到 3 个可用站点；否则继续尝试其它镜像
  const MIN_USABLE_SITES = 3;
  const start = Math.max(0, Math.min(mirrorIndex, MIRRORS.length - 1));
  const startedAt = Date.now();
  let best = null;
  for (let i = 0; i < MIRRORS.length; i++) {
    if (Date.now() - startedAt > 45000) { lastError = '镜像拉取超时'; break; }
    const idx = (start + i) % MIRRORS.length;
    const url = MIRRORS[idx];
    try {
      const text = await fetchText(url, { headers: configHeaders(url), timeout: 8 });
      const cfg = parseConfigText(text);
      if (!cfg) { lastError = '配置格式不正确'; continue; }
      const prev = config;
      config = cfg;
      const count = currentSites().length;
      // 该源站点全是 spider jar / drpy 等本端不支持的类型时，继续尝试下一个
      if (!count) {
        config = prev;
        lastError = '该源没有本端可用的站点';
        continue;
      }
      // 记录可用站点最多的源作兜底；站点过少（例如只剩一个失效 CMS 源）时继续找更完整的配置，
      // 避免聚合首页因源不足直接报错。
      if (!best || count > best.count) best = { cfg, idx, count, text };
      if (count < MIN_USABLE_SITES) {
        config = prev;
        lastError = '该源可用站点过少（' + count + ' 个）';
        continue;
      }
      currentConfigLabel = 'mirror#' + idx;
      mirrorIndex = idx;
      appState.preferences.mirrorIndex = idx;
      saveState();
      try {
        fs.mkdirSync(path.dirname(configCacheFile()), { recursive: true });
        fs.writeFileSync(configCacheFile(), decodeImageConfig(text));
      } catch (_) {}
      return { ok: true, siteCount: count, source: currentConfigLabel };
    } catch (e) {
      lastError = e.message;
    }
  }

  // 没有达到站点数量的源时，退回可用站点最多的那个，至少保证有内容可播
  if (best) {
    config = best.cfg;
    currentConfigLabel = 'mirror#' + best.idx;
    mirrorIndex = best.idx;
    appState.preferences.mirrorIndex = best.idx;
    saveState();
    try {
      fs.mkdirSync(path.dirname(configCacheFile()), { recursive: true });
      fs.writeFileSync(configCacheFile(), decodeImageConfig(best.text));
    } catch (_) {}
    return {
      ok: true,
      siteCount: best.count,
      source: currentConfigLabel,
      warning: '当前网络只找到 ' + best.count + ' 个可用站点，聚合首页内容会比较少，建议到设置更换配置源'
    };
  }

  // 在线全部失败，用本地缓存
  try {
    const text = fs.readFileSync(configCacheFile(), 'utf8');
    const cfg = parseConfigText(text);
    if (cfg) {
      config = cfg;
      currentConfigLabel = '本地缓存';
      return { ok: true, siteCount: currentSites().length, source: '本地缓存', warning: '在线更新失败，已使用本地缓存（' + lastError + '）' };
    }
  } catch (_) {}

  return { ok: false, error: lastError || '配置加载失败' };
}

function ensureConfigLoaded() {
  if (config) return true;
  try {
    const text = fs.readFileSync(configCacheFile(), 'utf8');
    const cfg = parseConfigText(text);
    if (cfg) { config = cfg; currentConfigLabel = '本地缓存'; return true; }
  } catch (_) {}
  return false;
}

// ---------------------------------------------------------------- CMS

function parseRoot(obj, site) {
  if (!obj || typeof obj !== 'object') return { list: [], classes: [] };
  const root = obj.data && typeof obj.data === 'object' && !Array.isArray(obj.data) ? obj.data : obj;
  const rawList = Array.isArray(root.list) ? root.list : [];
  const list = rawList.map(v => videoFrom(v, site)).filter(v => v.vodId && v.name);
  let classes = [];
  if (Array.isArray(root.class)) {
    classes = root.class.map(c => {
      const id = flexString(c.type_id);
      const name = flexString(c.type_name);
      return id && name ? { typeId: id, typeName: name } : null;
    }).filter(Boolean);
  }
  if (!classes.length) {
    const seen = new Set();
    for (const v of list) {
      if (v.typeName && !seen.has(v.typeName)) {
        seen.add(v.typeName);
        classes.push({ typeId: v.typeName, typeName: v.typeName });
      }
    }
  }
  return { list, classes };
}

function videoFrom(d, site) {
  return {
    vodId: flexString(d.vod_id),
    name: flexString(d.vod_name),
    pic: flexString(d.vod_pic),
    remarks: flexString(d.vod_remarks),
    year: flexString(d.vod_year),
    area: flexString(d.vod_area),
    typeName: flexString(d.type_name),
    content: flexString(d.vod_content),
    playFrom: flexString(d.vod_play_from),
    playUrl: flexString(d.vod_play_url),
    vodScore: flexString(d.vod_score),
    siteKey: site.key,
    siteName: site.name,
    speedMs: 0
  };
}

function siteHeaders(site) {
  const ref = site.api.startsWith('http') ? new URL(site.api).origin : '';
  return ref ? { Referer: ref } : {};
}

async function cmsHome(site, timeout = 12) {
  // 与 mac 一致：首页走默认接口（不带 ac），其 classes 才是标准分类（数字 typeId，如「电影#1」）。
  // videolist 分支返回的常是中文分类（剧情片等），后续 cmsList 拉不到内容，导致首屏时好时坏。
  // 封面由 cmsList(videolist) 提供，home 只需 classes，无需为了 vod_pic 而走 videolist。
  const u = buildURL(site.api, []);
  if (!u) throw new Error('地址无效');
  return parseRoot(await fetchJson(u, { headers: siteHeaders(site), timeout }), site);
}

async function cmsList(site, tid, page, timeout = 12) {
  try {
    const uv = buildURL(site.api, [['ac', 'videolist'], ['t', String(tid)], ['pg', String(page)]]);
    if (uv) {
      const rv = parseRoot(await fetchJson(uv, { headers: siteHeaders(site), timeout }), site);
      if (rv.list.length) return rv;
    }
  } catch (_) {}
  const u = buildURL(site.api, [['ac', 'list'], ['t', String(tid)], ['pg', String(page)]]);
  if (!u) throw new Error('地址无效');
  return parseRoot(await fetchJson(u, { headers: siteHeaders(site), timeout }), site);
}

async function cmsDetail(site, vodId, timeout = 12) {
  const u = buildURL(site.api, [['ac', 'detail'], ['ids', vodId]]);
  if (!u) throw new Error('地址无效');
  const root = parseRoot(await fetchJson(u, { headers: siteHeaders(site), timeout }), site);
  if (root.list.length) return root.list[0];
  const u2 = buildURL(site.api, [['ac', 'videolist'], ['ids', vodId]]);
  if (u2) {
    const root2 = parseRoot(await fetchJson(u2, { headers: siteHeaders(site), timeout }), site);
    if (root2.list.length) return root2.list[0];
  }
  throw new Error('没有数据');
}

async function cmsSearch(site, keyword, page = 1, timeout = 4) {
  const u = buildURL(site.api, [['wd', keyword], ['pg', String(page)]]);
  if (!u) throw new Error('地址无效');
  return parseRoot(await fetchJson(u, { headers: siteHeaders(site), timeout }), site).list;
}

// ---------------------------------------------------------------- 聚合首页目录

let aggregateSectionsPromise = null;
let aggregateSectionsCache = null;
// 首屏快速扫描到的分类（站点不全），用于“加载更多”先跑起来
let aggregateQuickSections = null;
let aggregateSectionsSignature = '';
const aggregatePageCache = new Map();

function aggregateSignature(sites) {
  return sites.map(s => s.key + '|' + s.api).join('\n');
}

function aggregateClassKey(name) {
  return String(name || '').trim().replace(/\s+/g, ' ').toLocaleLowerCase();
}

// 各家源命名不一致：电影片/电影、综艺片/综艺、动漫片/动画片 统一成一个分类，来源才会聚合起来
function canonicalSectionName(name) {
  const text = String(name || '').trim();
  if (/^(电影|電影|电影片|電影區|电影区)$/.test(text)) return '电影';
  if (/^(电视剧|電視劇|连续剧|連續劇|电视连续剧|電視連續劇|剧集|劇集)$/.test(text)) return '电视剧';
  if (/^(综艺|綜藝|综艺片|綜藝片|综艺节目|綜藝節目|综艺频道|綜藝頻道)$/.test(text)) return '综艺';
  if (/^(动漫|動漫|动漫片|動漫片|动画|動畫|动画片|動畫片)$/.test(text)) return '动漫';
  if (/^(纪录片|記錄片|记录片|紀錄片|记录|紀錄)$/.test(text)) return '纪录片';
  return text;
}

function validAggregateVideo(v) {
  const pic = String(v && v.pic || '').split('@Referer=')[0].trim();
  return !!(v && v.vodId && v.name && /^https?:\/\//i.test(pic) &&
    !pic.includes('movie_default') && !pic.includes('/f/frodo/') &&
    !isAdultVideo(v) && !isCommentary(v.name));
}

/// 聚合列表去重键：片名去掉画质/语言标签（国语、粤语、4K…）后带年份
function aggregateVideoKey(video) {
  const raw = String(video && video.name || '').toLowerCase();
  const name = raw
    .replace(/[（(\[【][^）)\]】]*[）)\]】]/g, '')
    .replace(/[\s\p{P}\p{S}。，、！？：；“”‘’（）《》【】·…—-]+/gu, '')
    .replace(/(hd|bd|tc|ts|4k|2160p|1080p|720p|高清|超清|蓝光|国语|粤语|英语|中字|字幕|完整版|抢先版|未删减|加长版)+/g, '');
  if (!name) return String(video.siteKey || '') + '|' + String(video.vodId || '');
  return name + '|' + String(video.year || '');
}

async function mapBatch(items, size, worker) {
  const out = [];
  for (let i = 0; i < items.length; i += size) {
    out.push(...await Promise.all(items.slice(i, i + size).map(worker)));
  }
  return out;
}

function preferredAggregateSection(sections) {
  return sections.find(s => s.typeName === '电影') ||
    sections.find(s => s.typeName === '电视剧') ||
    sections.find(s => s.typeName.includes('电影')) ||
    sections.find(s => /电视剧|剧集/.test(s.typeName)) || sections[0];
}

/** 首屏基础版块：只认电影/电视剧的标准分类名，细分分类留到后台补全。 */
const BASE_SECTION_NAMES = ['电影', '電影', '电影片', '电视剧', '電視劇', '连续剧', '連續劇', '剧集', '劇集'];

function isBaseSection(name) {
  return BASE_SECTION_NAMES.includes(String(name || '').trim());
}

/** 分类排序：电影、电视剧、4K电影、4K电视剧固定最前，其后按预设顺序，疑似成人分类排到最后，其余保持原有相对顺序。 */
const PRESET_SECTION_ORDER = [
  '电影', '电视剧', '4K电影', '4K电视剧', '综艺', '动漫', '纪录片',
  '动作片', '喜剧片', '爱情片', '科幻片', '恐怖片',
  '剧情片', '战争片', '国产剧', '欧美剧', '日韩剧', '港台剧', '海外剧'
];

function prioritizeAggregateSections(sections) {
  const list = Array.isArray(sections) ? sections : [];
  const rank = name => {
    const index = PRESET_SECTION_ORDER.indexOf(String(name || '').trim());
    if (index >= 0) return index;
    if (isSensitiveCategory(name)) return 900;
    return 100;
  };
  // 稳定排序：同一优先级内保持源站给出的原始顺序
  return list
    .map((section, index) => ({ section, index }))
    .sort((a, b) => (rank(a.section.typeName) - rank(b.section.typeName)) || (a.index - b.index))
    .map(item => item.section);
}

const UHD_TV_NAME = '4K电视剧';

function isUhdSiteKey(key) {
  return String(key || '').startsWith('syc_uhd_');
}

/** 是否为「电视剧」下的剧集叶子分类（国产剧/欧美剧…），排除父分类与 4K 合成分类。 */
function isTvLeafSectionName(name) {
  const text = String(name || '').trim();
  if (!text) return false;
  if (text.includes('动漫') || text.includes('动画') || text.includes('動畫')) return false;
  if (text.startsWith('4K') || text.startsWith('4k')) return false;
  return (text.endsWith('剧') || text.endsWith('劇')) &&
    !/^(电视剧|電視劇|连续剧|連續劇|剧集|劇集)$/.test(text);
}

/** 「4K电视剧」：由内置 4K 源（key 以 syc_uhd_ 开头）的剧集叶子分类合成一个独立分类。 */
function augmentUhdTvSection(sections) {
  const list = Array.isArray(sections) ? sections : [];
  if (list.some(s => s.typeName === UHD_TV_NAME)) return list;
  const sources = [];
  for (const section of list) {
    if (!isTvLeafSectionName(section.typeName)) continue;
    for (const source of section.sources || []) {
      if (!isUhdSiteKey(source.siteKey)) continue;
      if (!sources.some(s => s.siteKey === source.siteKey && s.typeId === source.typeId)) {
        sources.push({ siteKey: source.siteKey, typeId: source.typeId });
      }
    }
  }
  if (!sources.length) return list;
  return list.concat([{ typeId: UHD_TV_NAME, typeName: UHD_TV_NAME, sources }]);
}

async function discoverAggregateSections(sites) {
  const sections = new Map();
  await mapBatch(sites, 24, async site => {
    try {
      const home = await cmsHome(site, 4);
      for (const c of home.classes) {
        const name = canonicalSectionName(c.typeName);
        const tid = String(c.typeId || '').trim();
        const key = aggregateClassKey(name);
        if (!key || !tid) continue;
        if (!sections.has(key)) sections.set(key, { typeId: name, typeName: name, sources: [] });
        const section = sections.get(key);
        if (!section.sources.some(s => s.siteKey === site.key && s.typeId === tid)) {
          section.sources.push({ siteKey: site.key, typeId: tid });
        }
      }
    } catch (_) {}
  });
  return augmentUhdTvSection(Array.from(sections.values()));
}

async function aggregateSections() {
  const sites = currentSites();
  if (!sites.length) throw new Error('没有可用站点');
  const signature = aggregateSignature(sites);
  if (aggregateSectionsCache && signature === aggregateSectionsSignature) return aggregateSectionsCache;
  if (aggregateSectionsPromise && signature === aggregateSectionsSignature) return aggregateSectionsPromise;
  aggregateSectionsSignature = signature;
  aggregateSectionsCache = null;
  aggregateQuickSections = null;
  aggregatePageCache.clear();
  const promise = (async () => {
    const result = await discoverAggregateSections(sites);
    if (!result.length) throw new Error('聚合配置源没有返回可用分类');
    aggregateSectionsCache = result;
    return result;
  })();
  aggregateSectionsPromise = promise;
  try {
    return await promise;
  } catch (e) {
    if (aggregateSectionsPromise === promise) aggregateSectionsPromise = null;
    throw e;
  }
}

async function aggregateCategorySection(section, page, timeoutMs = 7000) {
  const pageNum = Math.max(1, Number.parseInt(page, 10) || 1);
  const sourceKey = section.sources.map(s => s.siteKey + ':' + s.typeId).join(',');
  const cacheKey = aggregateSignature(currentSites()) + '|' + section.typeId + '|' + pageNum + '|' + sourceKey;
  const cached = aggregatePageCache.get(cacheKey);
  if (cached) return cached.slice();
  const siteMap = new Map(currentSites().map(s => [s.key, s]));
  const seen = new Set();
  const looseSeen = new Set();
  const loose = [];
  const list = [];
  const deadline = Date.now() + timeoutMs;
  for (let i = 0; i < section.sources.length && i < 24; i += 8) {
    if (Date.now() >= deadline) break;
    const found = await Promise.all(section.sources.slice(i, i + 8).map(async source => {
      const site = siteMap.get(source.siteKey);
      if (!site) return { strict: [], loose: [] };
      try {
        const result = await cmsList(site, source.typeId, pageNum, 7);
        const valid = result.list.filter(v => validAggregateVideo(v));
        return {
          strict: valid.filter(v => matchesAggregateCategory(v, section.typeName)),
          loose: valid
        };
      } catch (_) {
        return { strict: [], loose: [] };
      }
    }));
    for (const group of found) {
      for (const video of group.strict) {
        // 同一部影片在不同线路/不同条目 id 下会重复，按片名+年份去重
        const key = aggregateVideoKey(video);
        if (seen.has(key)) continue;
        seen.add(key);
        list.push(video);
      }
      for (const video of group.loose) {
        const key = aggregateVideoKey(video);
        if (looseSeen.has(key)) continue;
        looseSeen.add(key);
        loose.push(video);
      }
    }
    // 已够一屏展示就先返回，其余源不再阻塞首屏。
    if (list.length >= 20) break;
  }
  // 电影分类绝不能用混入的剧集兜底，否则会和电视剧内容一模一样；电视剧才允许同类目兜底
  const movieSection = /^(电影|電影|电影片|電影區|电影区)$/.test(section.typeName);
  if (!movieSection && isBaseSection(section.typeName) && list.length < 6) {
    const merged = new Set(list.map(v => aggregateVideoKey(v)));
    for (const video of loose) {
      const key = aggregateVideoKey(video);
      if (!key || merged.has(key)) continue;
      merged.add(key);
      list.push(video);
      if (list.length >= 30) break;
    }
  }
  // 空结果可能是源暂时超时，不缓存，允许用户切换分类后重试
  if (list.length) aggregatePageCache.set(cacheKey, list);
  console.log('[aggCatSection]', section.typeName, 'sources=', section.sources.length, 'strictList=', list.length, 'loose=', loose.length);
  return list.slice();
}

async function aggregateCategory(tid, page) {
  // 首屏扫描到的分类先用于“加载更多”，避免等完整目录扫描几十秒
  let sections = aggregateSectionsCache || aggregateQuickSections;
  if (!sections) sections = await aggregateSections();
  let section = sections.find(s => s.typeId === tid);
  let list = section ? await aggregateCategorySection(section, page) : [];
  // 首屏分类源不足时，用完整目录的更多源重试一次，避免电影/电视剧被误判为空
  if (list.length < 6) {
    const full = aggregateSectionsCache || await aggregateSections();
    const fullSection = full.find(s => s.typeId === tid);
    if (fullSection && (!section || fullSection.sources.length > section.sources.length)) {
      const retried = await aggregateCategorySection(fullSection, page);
      if (retried.length > list.length) list = retried;
    }
  }
  // 仍不足时，并入首屏已验证出片的电影/电视剧源再试，避免硬分类点进去为空
  if (list.length < 6 && Array.isArray(aggregateQuickSections)) {
    const quick = aggregateQuickSections.find(s => s.typeId === tid);
    if (quick && quick.sources.length) {
      const mergedSources = section ? section.sources.slice() : [];
      for (const src of quick.sources) {
        if (!mergedSources.some(s => s.siteKey === src.siteKey && s.typeId === src.typeId)) mergedSources.push(src);
      }
      const retried = await aggregateCategorySection({ typeId: tid, typeName: tid, sources: mergedSources }, page);
      if (retried.length > list.length) list = retried;
    }
  }
  return list;
}

async function aggregateFirstAvailable(sections, selected) {
  if (!selected) return { selected, list: [], emptyIds: [] };
  const list = await aggregateCategorySection(selected, 1);
  if (list.length) return { selected, list, emptyIds: [] };
  const candidates = sections.filter(s => s.typeId !== selected.typeId).slice(0, 3);
  const results = await Promise.all(candidates.map(async section => ({
    selected: section,
    list: await aggregateCategorySection(section, 1)
  })));
  const emptyIds = [selected.typeId].concat(results.filter(result => !result.list.length).map(result => result.selected.typeId));
  const found = results.find(result => result.list.length) || { selected, list };
  return { ...found, emptyIds };
}

async function aggregateQuickHome() {
  const sites = currentSites();
  if (!sites.length) throw new Error('没有可用站点');
  // 完全对齐 mac bootstrap：只扫前 6 个站点，首个非空电影立即出片（cancelAll 语义），电视剧仅作兜底。
  const scanSites = sites.slice(0, 6);
  const pools = {
    '电影': { typeId: '电影', typeName: '电影', sources: [] },
    '电视剧': { typeId: '电视剧', typeName: '电视剧', sources: [] }
  };
  const addSource = (kind, site, typeId) => {
    const pool = pools[kind];
    if (!pool.sources.some(s => s.siteKey === site.key && s.typeId === typeId)) {
      pool.sources.push({ siteKey: site.key, typeId });
    }
  };

  // 拉单个站点某分类第一页（带封面、按片名去重）
  const fetchList = async (site, cls, kind) => {
    const tid = String(cls.typeId || '').trim();
    const result = await cmsList(site, tid, 1, 5);
    const seen = new Set();
    const list = [];
    for (const v of result.list || []) {
      if (!validAggregateVideo(v) || !matchesAggregateCategory(v, kind)) continue;
      // 同一部影片在不同条目 id 下会重复，按片名+年份去重
      const key = aggregateVideoKey(v);
      if (seen.has(key)) continue;
      seen.add(key);
      list.push(v);
    }
    return { tid, list };
  };

  let movieWin = null;
  let seriesFallback = null;

  // 与 mac 一致用 baseKind 识别分类（国产剧/日本剧→电视剧，犯罪片/动作片→电影），数字 typeId 优先（电影#1）
  const probe = async site => {
    let home;
    try { home = await cmsHome(site, 5); } catch (_) { return null; }
    for (const kind of ['电影', '电视剧']) {
      const kindNum = kind === '电影' ? 1 : 2;
      const candidates = (home.classes || []).filter(c => aggregateBaseKind(c.typeName, c.typeId) === kindNum && String(c.typeId || '').trim());
      if (!candidates.length) continue;
      const numTid = kind === '电影' ? '1' : '2';
      const cls = candidates.find(c => canonicalSectionName(c.typeName) === kind)
        || candidates.find(c => String(c.typeId).trim() === numTid)
        || candidates[0];
      let r;
      try { r = await fetchList(site, cls, kind); } catch (_) { continue; }
      console.log('[probe]', site.key, kind, cls.typeName + '#' + r.tid, 'matched=' + r.list.length);
      if (!r.list.length) continue;
      addSource(kind, site, r.tid);
      // 首个非空电影立即出（对齐 mac cancelAll）；电视剧暂存为兜底
      if (kind === '电影') return { kind, list: r.list };
      if (!seriesFallback) seriesFallback = { kind, list: r.list };
    }
    return null;
  };

  await new Promise(resolve => {
    let finished = false;
    const done = () => { if (!finished) { finished = true; resolve(); } };
    const tasks = scanSites.map(site => (async () => {
      const r = await probe(site);
      if (r && r.kind === '电影') { if (!movieWin) movieWin = r; done(); }
    })());
    Promise.all(tasks).then(done);  // 全部扫完：无电影则用电视剧兜底
    setTimeout(done, 10000);  // 最终兜底
  });

  const best = movieWin || seriesFallback;
  if (!best) { console.log('[quickHome] NO cover after probe'); throw new Error('首批配置源没有可用的电影/电视剧封面'); }
  console.log('[quickHome] best=', best.kind, best.list.length, '电影源=', pools['电影'].sources.length, '电视剧源=', pools['电视剧'].sources.length);

  // 首屏固定显示「电影」「电视剧」两个硬分类（对齐 mac）
  aggregateQuickSections = ['电影', '电视剧'].map(k => pools[k]);
  return {
    classes: [{ typeId: '电影', typeName: '电影' }, { typeId: '电视剧', typeName: '电视剧' }],
    tid: best.kind,
    list: best.list,
    emptyIds: []
  };
}

async function aggregateHome() {
  const sections = await aggregateSections();
  const preferred = preferredAggregateSection(sections);
  // 不在完整目录阶段串行拉分类封面（会拖几十秒），首屏封面由渲染层按需加载
  return {
    classes: prioritizeAggregateSections(sections).map(s => ({ typeId: s.typeId, typeName: s.typeName })),
    tid: preferred ? preferred.typeId : '',
    list: [],
    emptyIds: []
  };
}

function isAdultVideo(v) {
  if (appState.preferences.adultFilter === false) return false;
  const t = ((v.name || '') + ' ' + (v.remarks || '') + ' ' + (v.typeName || '')).toLowerCase();
  return ADULT_WORDS.some(w => t.includes(w.toLowerCase()));
}

function parsePlayGroups(vod) {
  if (!vod.playUrl) return [];
  const froms = vod.playFrom ? vod.playFrom.split('$$$') : [];
  const blocks = vod.playUrl.split('$$$');
  const groups = [];
  blocks.forEach((block, i) => {
    const flag = i < froms.length ? froms[i] : '线路' + (i + 1);
    const episodes = block.split('#').map(item => {
      const line = item.trim();
      if (!line) return null;
      const idx = line.indexOf('$');
      if (idx >= 0) {
        const n = line.slice(0, idx).trim();
        const u = line.slice(idx + 1).trim();
        if (!u) return null;
        return { name: n || '正片', url: u };
      }
      return { name: '正片', url: line };
    }).filter(Boolean);
    if (episodes.length) groups.push({ flag, episodes });
  });
  return groups;
}

// ---------------------------------------------------------------- 片名归一化

const SUFFIX_PATTERN =
  '(第[0-9一二三四五六七八九十百千]+[集话期季]|全[0-9]+集|更新至.*|(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|国语|粤语|英语|中字|字幕|完整版|抢先版|未删减|加长版)+)';
const SUFFIX_KEEP_SEASON =
  '(第[0-9一二三四五六七八九十百千]+[集话]|全[0-9]+集|更新至.*|(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|国语|粤语|英语|中字|字幕|完整版|抢先版|未删减|加长版)+)';

function normalizeName(name, keepSeason = false) {
  let t = String(name || '').toLowerCase();
  t = t.replace(/[（(\[【][^）)\]】]*[）)\]】]/g, '');
  try {
    t = t.replace(/[\s\p{P}\p{S}。，、！？：；“”‘’（）《》【】·…—-]+/gu, '');
  } catch (_) {
    t = t.replace(/[\s。，、！？：；“”‘’（）《》【】·…—-]+/g, '');
  }
  t = t.replace(new RegExp(keepSeason ? SUFFIX_KEEP_SEASON : SUFFIX_PATTERN, 'gi'), '');
  return t.trim();
}

function sourceBase(name) {
  return String(name || '').replace(/^\d+[-—－.、]\s*/, '').toLowerCase();
}

function stripSeason(name) {
  return name.replace(/(第[0-9一二三四五六七八九十百千]+[季部篇期集]|season[0-9]{1,2}|s[0-9]{1,2})$/i, '');
}

function seasonKey(name) {
  const m = name.match(/(第[0-9一二三四五六七八九十百千]+[季部篇期集]|season[0-9]{1,2}|s[0-9]{1,2})$/i);
  if (!m) return '';
  const marker = m[0];
  if (marker.startsWith('第')) return marker;
  const n = marker.replace(/[^0-9]/g, '');
  return '第' + n + '季';
}

// 解说 / 剪辑 / 速看等二创内容不能当作正片播放
const COMMENTARY_PATTERN = /(解说|影视解说|电影解说|剧集解说|速看|解说版|剪辑版|混剪|片段|合集|盘点|影评|吐槽|名场面|高能片段|预告片?|花絮|彩蛋|幕后|拍摄花絮|完整解说|分钟看完|看完本片|讲电影|说电影|电影讲解|剧情讲解)/;

function isCommentary(name) {
  return !!name && COMMENTARY_PATTERN.test(name);
}

function nameMatches(a, b) {
  if (isCommentary(a) !== isCommentary(b)) return false;
  const na = normalizeName(a);
  const nb = normalizeName(b);
  if (!na || !nb) return false;
  if (na === nb) return true;
  const sa = stripSeason(na);
  const sb = stripSeason(nb);
  if (!sa || !sb) return false;
  const ka = seasonKey(normalizeName(a, true));
  const kb = seasonKey(normalizeName(b, true));
  if (ka && kb && ka !== kb) return false;
  if (sa === sb) return true;
  const minLen = Math.min(sa.length, sb.length);
  const maxLen = Math.max(sa.length, sb.length);
  if (minLen < 4 || maxLen - minLen > 2) return false;
  return sa.includes(sb) || sb.includes(sa);
}

function sameTitle(a, b) {
  if (isCommentary(a) !== isCommentary(b)) return false;
  // 括号会在归一化时被移除，显式季数必须先单独比较。
  const seasonA = explicitSeason(a);
  const seasonB = explicitSeason(b);
  let lhs = a;
  let rhs = b;
  if (seasonA && seasonB) {
    if (seasonA !== seasonB) return false;
    // 同季允许「（第一季）」与「第一季」等格式差异，比较去掉季数后的片名。
    const pattern = /(第[0-9一二三四五六七八九十百千]+季|season\s*[0-9]{1,2}|s[0-9]{1,2})/i;
    lhs = String(lhs || '').replace(pattern, '');
    rhs = String(rhs || '').replace(pattern, '');
  }
  const na = normalizeName(lhs, true);
  const nb = normalizeName(rhs, true);
  return !!na && na === nb;
}

function explicitSeason(name) {
  const m = String(name || '').match(/(第[0-9一二三四五六七八九十百千]+季|season\s*[0-9]{1,2}|s[0-9]{1,2})/i);
  return m ? m[1].toLowerCase().replace(/\s+/g, '') : '';
}

// ---------------------------------------------------------------- 影片形态校验

const SERIES_MARK = /(全[0-9]+集|共[0-9]+集|更新至|已完结|[0-9]+集全|第[0-9一二三四五六七八九十百千]+[集话期])/;
const MOVIE_MARK = /(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|正片|完整版|抢先版|未删减|加长版)/i;

/** 0=未知 1=电影 2=剧集（含动漫/综艺/纪录片） */
function mediaKind(typeName, remarks) {
  const type = String(typeName || '').toLowerCase();
  if (type.includes('电影')) return 1;
  if (['剧', '动漫', '动画', '番', '综艺', '记录'].some(k => type.includes(k))) return 2;
  // 动作片 / 喜剧片 / 科幻片 / 战争片… 都是电影分类，不能当成形态未知而放行剧集
  if (type.endsWith('片')) return 1;
  const mark = String(remarks || '').toLowerCase();
  if (SERIES_MARK.test(mark)) return 2;
  if (MOVIE_MARK.test(mark)) return 1;
  return 0;
}

// 聚合分类内判断剧集形态：备注或集名出现「第N集/全N集/共N集/更新至/已完结/EPn」即视为剧集
const AGGREGATE_SERIES_MARK = /(全\s*[0-9]+\s*集|共\s*[0-9]+\s*集|更新至|已完结|[0-9]+\s*集全|第\s*[0-9零一二三四五六七八九十百千两]+\s*[集话期]|ep\s*[0-9]+)/i;

function hasAggregateSeriesMark(text) {
  return AGGREGATE_SERIES_MARK.test(String(text || ''));
}

function aggregateBaseKind(typeName, typeId) {
  const name = String(typeName || '').trim().toLowerCase();
  if (name.includes('剧场版') || name.includes('电影') || name.endsWith('片')) return 1;
  if (name === '剧集' || name.includes('电视剧') || name.includes('连续剧') || name.endsWith('剧')) return 2;
  // 常见苹果 CMS 的 1 / 2 分别是电影和电视剧，仅在名称无法判断时使用
  if (String(typeId) === '1') return 1;
  if (String(typeId) === '2') return 2;
  return 0;
}

/** 电影分类不得混入剧集；电视剧分类排除备注明确是电影（HD/BD/正片等）且无剧集标记的条目 */
function matchesAggregateCategory(video, categoryName) {
  const kind = aggregateBaseKind(categoryName, '');
  if (!kind) return true;
  const episodeNames = parsePlayGroups(video).flatMap(group => group.episodes.map(ep => ep.name)).join(' ');
  const remarks = String(video.remarks || '');
  const seriesMarked = hasAggregateSeriesMark(remarks) || hasAggregateSeriesMark(episodeNames);
  const itemKind = aggregateBaseKind(video.typeName, '');
  if (kind === 1) return !seriesMarked && itemKind !== 2;
  if (seriesMarked) return true;
  if (itemKind === 1) return false;
  // 分类字段无法判断时，备注里明确是 HD / BD / 4K / 正片等电影标记也排除
  if (itemKind === 0 && MOVIE_MARK.test(remarks)) return false;
  return true;
}

function yearOf(text) {
  const m = String(text || '').match(/(?:19|20)[0-9]{2}/);
  return m ? Number(m[0]) : 0;
}

function yearCompatible(a, b) {
  const ya = yearOf(a);
  const yb = yearOf(b);
  if (!ya || !yb) return true;
  // 条目年份与实际上映年份常有 1-2 年差
  return Math.abs(ya - yb) <= 2;
}

/** 候选源是否与当前影片是同一部作品：片名已由调用方校验，这里只看形态与年份 */
function compatible(candidate, reference) {
  if (!candidate || !reference) return false;
  const refKind = mediaKind(reference.typeName, reference.remarks);
  const itemKind = mediaKind(candidate.typeName, candidate.remarks);
  if (refKind && itemKind && refKind !== itemKind) return false;
  return yearCompatible(reference.year, candidate.year);
}

// ---------------------------------------------------------------- 聚合

function emitProgress(sender, payload) {
  if (sender && !sender.isDestroyed()) sender.send('search:progress', payload);
}

async function searchAllSources(name, sender, generation, deadline) {
  // 与 mac 端一致：遍历全部站点，不支持搜索的站点会在 cmsSearch 里直接失败被跳过
  const sites = currentSites();
  const found = [];
  const seen = new Set();
  const batchSize = 16;
  for (let i = 0; i < sites.length; i += batchSize) {
    if (generation && generation !== searchGeneration) return found;
    if (deadline && Date.now() >= deadline) break;
    const batch = sites.slice(i, i + batchSize);
    const results = await Promise.all(batch.map(async site => {
      const t0 = Date.now();
      try {
        const list = await cmsSearch(site, name, 1, 2.5);
        // 同一个源里优先取严格同名（季数一致）的条目，没有才用模糊同名
        const hit = list.find(v => sameTitle(v.name, name)) || list.find(v => nameMatches(v.name, name));
        if (!hit) return null;
        return { ...hit, siteKey: site.key, siteName: site.name, speedMs: Date.now() - t0 };
      } catch (_) {
        return null;
      }
    }));
    for (const v of results) {
      if (!v || !v.vodId || isAdultVideo(v)) continue;
      const key = v.siteKey + '|' + v.vodId;
      if (!seen.has(key)) { seen.add(key); found.push(v); }
    }
    emitProgress(sender, { done: Math.min(i + batchSize, sites.length), total: sites.length, found: found.length });
  }
  return found;
}

let searchGeneration = 0;

async function searchAll(keyword, sender) {
  const kw = String(keyword || '').trim();
  if (!kw) return [];
  const gen = ++searchGeneration;
  const sites = currentSites().filter(s => s.searchable !== 0);
  const found = [];
  const batchSize = 6;

  const buildItems = () => {
    const map = new Map();
    for (const f of found) {
      let key = normalizeName(f.name);
      if (!key) key = f.siteKey + '#' + f.vodId;
      if (!map.has(key)) map.set(key, []);
      map.get(key).push(f);
    }
    const items = [];
    for (const [key, list] of map) {
      list.sort((a, b) => a.speedMs - b.speedMs);
      const seen = new Set();
      const videos = list.filter(v => {
        const k = v.siteKey + '#' + v.vodId;
        if (seen.has(k)) return false;
        seen.add(k);
        return true;
      });
      const first = videos[0];
      if (!first) continue;
      items.push({
        id: 'agg-' + key,
        name: first.name,
        pic: videos.find(v => v.pic)?.pic || '',
        remarks: videos.length + ' 个源',
        year: first.year,
        typeName: first.typeName,
        siteName: first.siteName,
        sources: videos,
        speedMs: list[0].speedMs
      });
    }
    items.sort((a, b) => a.name.localeCompare(b.name, 'zh-CN'));
    return items;
  };

  for (let i = 0; i < sites.length; i += batchSize) {
    if (gen !== searchGeneration) return [];
    const batch = sites.slice(i, i + batchSize);
    const perSite = await Promise.all(batch.map(async site => {
      const t0 = Date.now();
      try {
        const list = await cmsSearch(site, kw, 1, 4);
        return list.map(v => ({ ...v, siteKey: site.key, siteName: site.name, speedMs: Date.now() - t0 }));
      } catch (_) {
        return [];
      }
    }));
    for (const list of perSite) {
      for (const v of list) {
        if (!isAdultVideo(v)) found.push(v);
      }
    }
    const items = buildItems();
    emitProgress(sender, {
      done: Math.min(i + batchSize, sites.length),
      total: sites.length,
      found: found.length,
      items
    });
  }
  return buildItems();
}

// ---------------------------------------------------------------- 豆瓣目录

const doubanCatalogCache = new Map();
let doubanBuiltinCache = null;

function doubanType(typeId) {
  return DOUBAN_TYPES.find(t => t.typeId === typeId) || DOUBAN_TYPES[0];
}

function doubanHeaders(mobile) {
  return {
    'User-Agent': mobile ? DOUBAN_MOBILE_USER_AGENT : USER_AGENT,
    Referer: DOUBAN_API_REFERER,
    Accept: 'application/json, text/plain, */*'
  };
}

function doubanPoster(url) {
  const pic = String(url || '').split('@Referer=')[0];
  return pic && /^https?:\/\//i.test(pic) ? pic + '@Referer=' + DOUBAN_POSTER_REFERER : '';
}

// 豆瓣默认占位图（无真实海报）判定
function isDefaultDoubanPoster(url) {
  const pic = String(url || '').split('@Referer=')[0];
  return !pic || pic.indexOf('movie_default') >= 0 || pic.indexOf('/f/frodo/') >= 0;
}

function doubanBuiltin() {
  if (doubanBuiltinCache) return doubanBuiltinCache;
  try {
    const raw = JSON.parse(fs.readFileSync(path.join(__dirname, 'assets', 'douban_catalog.json'), 'utf8'));
    const list = (Array.isArray(raw.list) ? raw.list : []).map(item => {
      const typeName = flexString(item.type_name);
      if (!DOUBAN_TYPES.some(t => t.typeName === typeName)) return null;
      const doubanId = flexString(item.vod_id);
      const name = flexString(item.vod_name);
      if (!doubanId || !name) return null;
      return {
        catalog: true,
        doubanId,
        name,
        pic: doubanPoster(item.vod_pic),
        remarks: flexString(item.vod_remarks),
        year: flexString(item.vod_year),
        typeName,
        content: flexString(item.vod_content)
      };
    }).filter(Boolean);
    doubanBuiltinCache = { list };
  } catch (e) {
    console.error('[douban] 内置目录读取失败', e.message);
    doubanBuiltinCache = { list: [] };
  }
  return doubanBuiltinCache;
}

function doubanFallback(typeId) {
  const type = doubanType(typeId);
  const base = type.baseType || '';
  if (!base) return [];
  return doubanBuiltin().list.filter(item => item.typeName === base);
}

async function doubanOnlineItem(item, typeName) {
  const doubanId = flexString(item && item.id);
  if (!doubanId) return null;
  try {
    const detail = await fetchJson(DOUBAN_DETAIL_URL + encodeURIComponent(doubanId) + '?for_mobile=1', {
      headers: doubanHeaders(true),
      timeout: 10
    });
    const rating = detail.rating && typeof detail.rating === 'object' ? detail.rating : {};
    const pic = detail.pic && typeof detail.pic === 'object' ? detail.pic : {};
    const score = flexString(rating.value);
    // 详情无真实海报时回退列表封面，两者都是占位图则丢弃
    const detailPic = pic.large || pic.normal;
    const poster = isDefaultDoubanPoster(detailPic) ? item.cover : detailPic;
    if (isDefaultDoubanPoster(poster)) return null;
    return {
      catalog: true,
      doubanId,
      name: flexString(detail.title) || flexString(item.title),
      pic: doubanPoster(poster),
      remarks: score && score !== '0' ? score : flexString(item.rate),
      year: flexString(detail.year),
      typeName,
      content: flexString(detail.intro)
    };
  } catch (_) {
    return null;
  }
}

async function doubanOnlineDetails(list, typeName) {
  const items = [];
  for (let i = 0; i < list.length; i += 6) {
    const chunk = list.slice(i, i + 6);
    const details = await Promise.all(chunk.map(item => doubanOnlineItem(item, typeName)));
    for (const item of details) if (item && item.name) items.push(item);
  }
  return items;
}

async function doubanCategory(typeId, page) {
  const type = doubanType(typeId);
  const pageNum = Math.max(1, Number.parseInt(page, 10) || 1);
  const cacheKey = type.typeId + '_' + pageNum;
  const cached = doubanCatalogCache.get(cacheKey);
  if (cached) return { list: cached.list.slice(), fallback: cached.fallback };
  const displayType = type.baseType || type.typeName;
  const latest = typeId === 'movie' || typeId === 'tv';
  const year = new Date().getFullYear();
  const tags = latest ? `${type.tags || type.typeName},${year - Math.floor((pageNum - 1) / 5)}` : (type.tags || type.typeName);
  const start = latest ? ((pageNum - 1) % 5) * 20 : (pageNum - 1) * 20;
  try {
    const url = buildURL(DOUBAN_LIST_URL, [
      ['sort', type.sort || 'U'],
      ['range', '0,10'],
      ['tags', tags],
      ['start', String(start)]
    ]);
    const root = await fetchJson(url, { headers: doubanHeaders(false), timeout: 10 });
    if (!root || !Array.isArray(root.data)) throw new Error('豆瓣目录返回异常');
    // 豆瓣无真实封面的冷门片基本也搜不到播放源，直接过滤
    const data = root.data.slice(0, 20).filter(item => !isDefaultDoubanPoster(item && item.cover));
    let list = await doubanOnlineDetails(data, displayType);
    // 当年片源不足时补上一年的最新影片
    if (!list.length && pageNum === 1 && latest) {
      const retry = buildURL(DOUBAN_LIST_URL, [
        ['sort', type.sort || 'U'],
        ['range', '0,10'],
        ['tags', `${type.tags || type.typeName},${year - 1}`],
        ['start', '0']
      ]);
      const prev = await fetchJson(retry, { headers: doubanHeaders(false), timeout: 10 }).catch(() => null);
      if (prev && Array.isArray(prev.data)) {
        const prevData = prev.data.slice(0, 20).filter(item => !isDefaultDoubanPoster(item && item.cover));
        list = await doubanOnlineDetails(prevData, displayType);
      }
    }
    if (!list.length && pageNum === 1) {
      const fallback = { list: doubanFallback(type.typeId), fallback: true };
      doubanCatalogCache.set(cacheKey, fallback);
      return { list: fallback.list.slice(), fallback: true };
    }
    const result = { list, fallback: false };
    doubanCatalogCache.set(cacheKey, result);
    scheduleDoubanPrefetch(list);
    return { list: list.slice(), fallback: false };
  } catch (e) {
    console.error('[douban] 在线目录加载失败', e.message);
    const result = { list: pageNum === 1 ? doubanFallback(type.typeId) : [], fallback: pageNum === 1 };
    doubanCatalogCache.set(cacheKey, result);
    if (pageNum === 1) scheduleDoubanPrefetch(result.list);
    return { list: result.list.slice(), fallback: result.fallback };
  }
}

// 分类页加载后预解析前几部的真实可播源，点击时直接起播
// 不永久标记 miss：本轮预搜索没找到不缓存，下次点击时继续重试
const doubanResolvedCache = new Map();
const doubanPrefetchQueue = [];
const doubanPrefetchPending = new Set();
let doubanPrefetchActive = 0;
// 预搜索并发从 4 提高到 8，加快全部影片的预搜索完成速度
const DOUBAN_PREFETCH_PARALLEL = 8;

function scheduleDoubanPrefetch(list) {
  for (const item of list || []) {
    const id = flexString(item && item.doubanId);
    if (!id || doubanResolvedCache.has(id) || doubanPrefetchPending.has(id)) continue;
    doubanPrefetchPending.add(id);
    doubanPrefetchQueue.push({ ...item });
  }
  pumpDoubanPrefetch();
}

function pumpDoubanPrefetch() {
  while (doubanPrefetchActive < DOUBAN_PREFETCH_PARALLEL && doubanPrefetchQueue.length) {
    const next = doubanPrefetchQueue.shift();
    doubanPrefetchActive += 1;
    resolveDoubanCatalog(next)
      .catch(() => {})
      .finally(() => {
        doubanPrefetchPending.delete(flexString(next.doubanId));
        doubanPrefetchActive -= 1;
        pumpDoubanPrefetch();
      });
  }
}

async function resolveDoubanCatalog(reference) {
  const ref = {
    name: flexString(reference && reference.name).trim(),
    year: flexString(reference && reference.year),
    typeName: flexString(reference && reference.typeName),
    remarks: flexString(reference && reference.remarks),
    pic: doubanPoster(reference && reference.pic),
    content: flexString(reference && reference.content)
  };
  const doubanId = flexString(reference && (reference.doubanId || reference.vodId));
  if (!ref.name || !DOUBAN_TYPES.some(t => t.typeName === ref.typeName || t.baseType === ref.typeName)) {
    return { ok: false, error: DOUBAN_NOT_FOUND };
  }
  // 分类页预搜索命中：直接起播
  if (doubanId && doubanResolvedCache.has(doubanId)) {
    const hit = doubanResolvedCache.get(doubanId);
    return { ok: true, video: { ...hit.video }, sources: hit.sources.slice() };
  }
  // 不再永久标记 miss，允许预搜索没命中的条目后续点击时继续重试

  // 先搜索真实 type 0/1 CMS，只接受标准化严格同名且年份、影视形态兼容的候选。
  const items = await searchAll(ref.name, null);
  const candidates = [];
  const seen = new Set();
  for (const item of items) {
    const sources = Array.isArray(item.sources) && item.sources.length ? item.sources : [item];
    for (const source of sources) {
      if (!source || !source.vodId || !siteForKey(source.siteKey)) continue;
      if (!sameTitle(source.name, ref.name) || !compatible(source, ref) || isAdultVideo(source) || isCommentary(source.name)) continue;
      const key = source.siteKey + '|' + source.vodId;
      if (seen.has(key)) continue;
      seen.add(key);
      candidates.push(source);
    }
  }
  if (!candidates.length) {
    // 严格匹配为空时放宽为同名包含匹配，避免手动能搜到、点封面却提示未找到
    for (const item of items) {
      const sources = Array.isArray(item.sources) && item.sources.length ? item.sources : [item];
      for (const source of sources) {
        if (!source || !source.vodId || !siteForKey(source.siteKey)) continue;
        if (!nameMatches(source.name, ref.name) || isAdultVideo(source) || isCommentary(source.name)) continue;
        const key = source.siteKey + '|' + source.vodId;
        if (seen.has(key)) continue;
        seen.add(key);
        candidates.push(source);
      }
    }
  }
  if (!candidates.length) {
    // 不再永久标记 miss，本轮没找到就不缓存，下次点击时重新搜索
    return { ok: false, error: DOUBAN_NOT_FOUND };
  }
  candidates.sort((a, b) => (a.speedMs || 0) - (b.speedMs || 0));

  // 到这里才换成真实站点 ID；豆瓣 ID 从目录到播放都不会进入 cmsDetail。
  const first = candidates[0];
  const video = {
    ...first,
    doubanResolved: true,
    name: ref.name,
    pic: ref.pic || first.pic,
    year: ref.year || first.year,
    typeName: ref.typeName || first.typeName,
    remarks: ref.remarks || first.remarks,
    content: ref.content || first.content
  };
  if (doubanId) doubanResolvedCache.set(doubanId, { video, sources: candidates.slice() });
  return { ok: true, video, sources: candidates };
}

function mergeLine(lines, vod, speed, order) {
  const groups = parsePlayGroups(vod);
  const site = siteForKey(vod.siteKey);
  let referer = '';
  try { referer = site ? new URL(site.api).origin : ''; } catch (_) {}
  for (const group of groups) {
    const id = vod.siteKey + '|' + vod.vodId + '|' + group.flag;
    const dupKey = sourceBase(vod.siteName) + '|' + vod.vodId + '|' + group.flag;
    const existing = lines.find(l => l.id === id);
    if (existing) {
      existing.episodes = group.episodes;
      existing.speedMs = Math.min(existing.speedMs, speed);
      existing.vod = vod;
      continue;
    }
    if (lines.some(l => sourceBase(l.sourceName) + '|' + l.sourceId + '|' + l.flag === dupKey)) continue;
    lines.push({
      id, sourceKey: vod.siteKey, sourceId: vod.vodId, sourceName: vod.siteName,
      flag: group.flag, episodes: group.episodes, speedMs: speed, order, vod, referer
    });
  }
  lines.sort((a, b) => {
    if (a.order === 0 || b.order === 0) {
      if (a.order !== b.order) return a.order === 0 ? -1 : 1;
    }
    if (a.speedMs !== b.speedMs) return a.speedMs - b.speedMs;
    return a.order - b.order;
  });
}

async function aggregate(video, sources, onPartial) {
  const lines = [];
  if (!video || !video.name) return lines;
  // 搜索与拉详情分开计时：搜索到点后仍要保证已找到的候选源都能拉到线路，
  // 否则会出现「只有一个源的线路」的情况
  const searchDeadline = Date.now() + 22000;
  const detailDeadline = Date.now() + 45000;
  let reported = 0;
  const report = () => {
    if (!onPartial || lines.length <= reported) return;
    reported = lines.length;
    onPartial(lines.slice());
  };
  const maxCandidates = 20;
  // 当前影片的基准信息：优先用列表卡片字段，缺失时用当前源详情/搜索命中补齐，
  // 否则「动作片」这类没有明说电影的分类会被当成形态未知，把同名剧集也聚合进来
  const reference = { ...video };
  const enrich = other => {
    if (!other) return;
    if (!reference.typeName && other.typeName) reference.typeName = other.typeName;
    if (!reference.remarks && other.remarks) reference.remarks = other.remarks;
    if (!reference.year && other.year) reference.year = other.year;
    if (!reference.area && other.area) reference.area = other.area;
  };
  const pending = [];
  const strictCandidates = [];
  const fuzzyCandidates = [];
  const seen = new Set();
  const addCandidate = (v, speed, order) => {
    if (!v || !v.vodId) return;
    if (v.siteKey === video.siteKey && v.vodId === video.vodId) return;
    // 严格同名（季数一致）优先，模糊同名只在没有严格同名时兜底
    const strict = sameTitle(v.name, reference.name);
    if (!strict && !nameMatches(v.name, reference.name)) return;
    // 同名但形态不一致（电影 ↔ 剧集）或年份差太多：不是同一部作品
    if (!compatible(v, reference)) return;
    const key = sourceBase(v.siteName) + '|' + v.vodId;
    if (seen.has(key)) return;
    seen.add(key);
    (strict ? strictCandidates : fuzzyCandidates).push({ video: v, speed, order });
  };

  // 先取当前源详情，保证详情页几秒内就有可播线路；聚合其它源随后并行补充
  if (video.playUrl) {
    mergeLine(lines, video, 0, 0);
  } else {
    const site = siteForKey(video.siteKey);
    if (site) {
      try {
        const d = await cmsDetail(site, video.vodId, 5);
        enrich(d);
        if (d.playUrl) mergeLine(lines, d, 0, 0);
      } catch (_) {}
    }
    if (!lines.length) pending.push({ video, speed: 0, order: 0 });
  }
  report();

  if (Array.isArray(sources) && (sources.length > 1 || video.doubanResolved)) {
    enrich(sources.find(s => s.siteKey === video.siteKey && s.vodId === video.vodId));
    sources.slice(0, maxCandidates).forEach((s, i) => addCandidate(s, s.speedMs > 0 ? s.speedMs : i + 1, i + 1));

    // 预搜索线路先入池，保证点开即播，不必等全源搜索
    if (sources.length > 1) {
      await fetchCandidateDetails(pending.concat(strictCandidates.length ? strictCandidates : fuzzyCandidates));
      pending.length = 0;
      strictCandidates.length = 0;
      fuzzyCandidates.length = 0;
    }

    // 预搜索只是首批线路，进入详情/播放后继续按片名聚合全部源补线路
    const found = await searchAllSources(video.name, null, null, searchDeadline);
    enrich(found.find(v => v.siteKey === video.siteKey && v.vodId === video.vodId));
    found.sort((a, b) => a.speedMs - b.speedMs).slice(0, maxCandidates).forEach((v, i) => addCandidate(v, v.speedMs, i + 1));
  } else {
    const found = await searchAllSources(video.name, null, null, searchDeadline);
    enrich(found.find(v => v.siteKey === video.siteKey && v.vodId === video.vodId));
    found.sort((a, b) => a.speedMs - b.speedMs).slice(0, maxCandidates).forEach((v, i) => addCandidate(v, v.speedMs, i + 1));
  }

  // 严格同名一个都没有时，才退回带季数保护的模糊同名
  const candidates = pending.concat(strictCandidates.length ? strictCandidates : fuzzyCandidates);
  await fetchCandidateDetails(candidates);
  return lines;

  // 分批拉详情并合并线路，边拉边回传给详情页
  async function fetchCandidateDetails(cands) {
    for (let i = 0; i < cands.length; i += 4) {
      if (Date.now() >= detailDeadline) break;
      const chunk = cands.slice(i, i + 4);
      const results = await Promise.all(chunk.map(async item => {
        const site = siteForKey(item.video.siteKey);
        if (!site) return null;
        try {
          const d = await cmsDetail(site, item.video.vodId, 5);
          if (!d.playUrl) return null;
          return { detail: d, speed: item.speed, order: item.order };
        } catch (_) {
          return null;
        }
      }));
      for (const r of results) if (r) mergeLine(lines, r.detail, r.speed, r.order);
      report();
    }
  }
}

// ---------------------------------------------------------------- 解析

function playable(url) {
  const lower = String(url || '').toLowerCase();
  const pathPart = lower.split('?')[0];
  return ['.m3u8', '.mp4', '.mov', '.m4v', '.mpd', '.ts'].some(ext => pathPart.includes(ext)) || lower.includes('m3u8');
}

function enabledParses() {
  if (!config) return [];
  return (config.parses || []).filter(p => {
    const type = p.type == null ? 1 : Number(p.type);
    return type === 1 && String(p.url || '').trim();
  });
}

async function tryParseEntry(p, encoded) {
  const api = String(p.url || '');
  const target = api.includes('{url}') ? api.replace('{url}', encoded) : api + encoded;
  try {
    const text = (await fetchText(target, { timeout: 9 })).trim();
    if (text.startsWith('http') && playable(text)) return { url: text, name: p.name || '解析' };
    const sniffed = text.match(/https?:\/\/[^\s"'<>]+\.(?:m3u8|mp4|mov|m4v|ts)(?:[^\s"'<>]*)/i);
    if (sniffed) return { url: sniffed[0], name: p.name || '解析' };
    let obj;
    try { obj = JSON.parse(text); } catch (_) { return null; }
    const keys = ['url', 'play_url', 'video', 'm3u8'];
    const dict = obj && typeof obj === 'object' && !Array.isArray(obj) ? obj : null;
    if (dict) {
      const candidates = [];
      for (const k of keys) candidates.push(flexString(dict[k]));
      if (dict.data && typeof dict.data === 'object' && !Array.isArray(dict.data)) {
        for (const k of keys) candidates.push(flexString(dict.data[k]));
      } else if (typeof dict.data === 'string') {
        candidates.push(dict.data);
      }
      for (const c of candidates) if (c.startsWith('http') && playable(c)) return { url: c, name: p.name || '解析' };
    }
    if (Array.isArray(obj)) {
      for (const item of obj) {
        const c = flexString(item && item.url);
        if (c.startsWith('http') && playable(c)) return { url: c, name: p.name || '解析' };
      }
    }
  } catch (_) {}
  return null;
}

async function resolveParse(raw) {
  if (!raw) return null;
  // 分享页（/share/xxx）直接嗅探比重试解析接口快得多，先走这一步
  if (/\/share\//i.test(raw)) {
    const hit = await sniffMediaFromPage(raw);
    if (hit) return hit;
  }
  const parses = enabledParses();
  if (parses.length) {
    const encoded = encodeURIComponent(raw);
    for (let i = 0; i < parses.length; i += 4) {
      const chunk = parses.slice(i, i + 4);
      const results = await Promise.all(chunk.map(p => tryParseEntry(p, encoded)));
      const hit = results.find(Boolean);
      if (hit) return hit;
    }
  }
  // 无解析接口或全部失败时，直接读取分享页里的播放地址（多数 CMS 的 /share/ 页面如此）
  return await sniffMediaFromPage(raw);
}

async function sniffMediaFromPage(raw) {
  try {
    const origin = new URL(raw).origin;
    const text = await fetchText(raw, { headers: { Referer: origin }, timeout: 12 });
    const abs = p => {
      try { return new URL(String(p).replace(/\\\//g, '/'), raw).toString(); } catch (_) { return ''; }
    };
    const patterns = [
      /(?:const|let|var)\s+url\s*=\s*["']([^"']*\.m3u8[^"']*)["']/i,
      /["']((?:https?:)?\/\/[^"']+?\.m3u8[^"']*)["']/i,
      /["'](\/[^"']+?\.m3u8[^"']*)["']/i,
      /["']((?:https?:)?\/\/[^"']+?\.(?:mp4|m4v|mov)[^"']*)["']/i,
      /["'](\/[^"']+?\.(?:mp4|m4v|mov)[^"']*)["']/i
    ];
    for (const re of patterns) {
      const m = text.match(re);
      if (!m || !m[1]) continue;
      const url = abs(m[1]);
      if (url) return { url, name: '页面解析' };
    }
  } catch (_) {}
  return null;
}

// ---------------------------------------------------------------- 直播

function parseLive(text) {
  if (String(text).includes('#EXTM3U')) return parseLiveM3U(text);
  return parseLiveGenre(text);
}

function appendLive(order, map, name, url, group) {
  if (!order.includes(group)) order.push(group);
  if (!map[group]) map[group] = [];
  const list = map[group];
  const found = list.find(c => c.title === name);
  if (found) {
    if (!found.links.includes(url)) found.links.push(url);
  } else {
    list.push({ name, title: name, links: [url] });
  }
}

function liveGroups(order, map) {
  return order.map(g => {
    const channels = map[g] || [];
    if (!channels.length) return null;
    return { id: g, title: g, items: channels };
  }).filter(Boolean);
}

function parseLiveGenre(text) {
  const order = [];
  const map = {};
  let current = '默认分组';
  for (const raw of String(text).split(/\r?\n/)) {
    const line = raw.trim();
    if (!line || line.startsWith('//')) continue;
    if (line.includes('#genre#')) {
      current = line.split(',')[0].trim() || '其他';
      if (!order.includes(current)) order.push(current);
      continue;
    }
    const idx = line.indexOf(',');
    if (idx < 0) continue;
    const name = line.slice(0, idx).trim();
    const url = line.slice(idx + 1).trim();
    if (!name || !url.startsWith('http')) continue;
    appendLive(order, map, name, url, current);
  }
  return liveGroups(order, map);
}

function parseLiveM3U(text) {
  const order = [];
  const map = {};
  let name = '';
  let group = '默认分组';
  for (const raw of String(text).split(/\r?\n/)) {
    const line = raw.trim();
    if (line.startsWith('#EXTINF')) {
      name = line.split(',').pop().trim() || '频道';
      const m = line.match(/group-title="([^"]*)"/);
      if (m) group = m[1] || '默认分组';
    } else if (line.startsWith('http')) {
      appendLive(order, map, name || '频道', line, group);
      name = '';
    }
  }
  return liveGroups(order, map);
}

async function loadLive(force) {
  if (!force) {
    try {
      const cached = fs.readFileSync(liveCacheFile(), 'utf8');
      const groups = parseLive(cached);
      if (groups.length) return { ok: true, groups, cached: true };
    } catch (_) {}
  }
  let lastError = '';
  for (const url of LIVE_MIRRORS) {
    try {
      const text = await fetchText(url, { timeout: 20 });
      const groups = parseLive(text);
      if (groups.length) {
        try {
          fs.mkdirSync(path.dirname(liveCacheFile()), { recursive: true });
          fs.writeFileSync(liveCacheFile(), text);
        } catch (_) {}
        return { ok: true, groups };
      }
      lastError = '直播源格式不正确';
    } catch (e) {
      lastError = e.message;
    }
  }
  return { ok: false, error: lastError || '直播源加载失败' };
}

// ---------------------------------------------------------------- 弹幕

function stripHtml(s) {
  return String(s || '').replace(/<[^>]+>/g, '').replace(/&amp;/g, '&');
}

function parseEpisodeNumber(text) {
  const m = String(text || '').match(/[0-9]+/);
  if (m) return Number(m[0]);
  const map = { 一: 1, 二: 2, 三: 3, 四: 4, 五: 5, 六: 6, 七: 7, 八: 8, 九: 9, 十: 10 };
  for (const ch of String(text || '')) if (map[ch]) return map[ch];
  return 0;
}

function extractEpisodeNumber(norm) {
  const m = norm.match(/第([0-9]+|[一二三四五六七八九十]+)[集话期季]/);
  if (m) return parseEpisodeNumber(m[1]);
  const tail = norm.match(/[0-9]{1,3}$/);
  if (tail) return parseEpisodeNumber(tail[0]);
  return 0;
}

async function fetchDanmaku(title, episode) {
  if (!title) return [];
  const ua = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36';
  const cookie = 'buvid3=' + Math.random().toString(36).slice(2) + 'infoc; b_nut=' + Math.floor(Date.now() / 1000);
  const headers = { 'User-Agent': ua, Referer: 'https://search.bilibili.com/', Cookie: cookie };
  const targetEp = parseEpisodeNumber(episode);

  // 先搜 UGC 视频（支持合集/分P），再退回番剧正片库
  const cid = (await ugcDanmakuCid(title, targetEp, headers)) || (await bangumiDanmakuCid(title, targetEp, headers));
  if (!cid) return [];

  let xml = '';
  try {
    xml = await fetchText('https://api.bilibili.com/x/v1/dm/list.so?oid=' + cid, { headers, timeout: 12 });
  } catch (_) {
    return [];
  }
  const comments = [];
  const re = /<d[^>]*p="([^"]*)"[^>]*>([\s\S]*?)<\/d>/g;
  let m;
  let idx = 0;
  while ((m = re.exec(xml)) !== null) {
    const parts = m[1].split(',');
    const time = Number(parts[0]);
    if (!Number.isFinite(time)) continue;
    const text = decodeXmlEntities(m[2]).trim();
    if (!text) continue;
    const colorValue = Number(parts[3]) || 0xFFFFFF;
    const color = '#' + colorValue.toString(16).padStart(6, '0');
    comments.push({ id: m[1] + text, time, text, color, lane: idx % 14 });
    idx++;
  }
  comments.sort((a, b) => a.time - b.time);
  return comments;
}

/** UGC 视频搜索：关键词带集数，命中后按分P定位同一集 */
async function ugcDanmakuCid(title, targetEp, headers) {
  const keyword = targetEp > 0 ? `${title} 第${targetEp}集` : title;
  const searchURL = 'https://api.bilibili.com/x/web-interface/search/type?search_type=video&keyword=' + encodeURIComponent(keyword);
  let result = [];
  try {
    const obj = await fetchJson(searchURL, { headers, timeout: 10 });
    if (obj && obj.code === 0 && obj.data && Array.isArray(obj.data.result)) result = obj.data.result;
  } catch (_) {}
  if (!result.length) return null;

  const target = normalizeName(title);
  const noise = /预告|pv|花絮|解说|剪辑|混剪|片段|彩蛋|测评|吐槽|reaction|录播|搬运|主题曲|片头|片尾|抢先看|幕后|直播/i;
  const candidates = [];
  for (const item of result) {
    const bvid = item.bvid;
    if (!bvid) continue;
    const rawTitle = stripHtml(item.title);
    const norm = normalizeName(rawTitle);
    if (!norm || noise.test(norm)) continue;
    let score = 0;
    if (norm === target) score += 60;
    else if (norm.includes(target) || target.includes(norm)) score += 35;
    else if (nameMatches(rawTitle, title)) score += 20;
    else continue;
    const ep = extractEpisodeNumber(rawTitle);
    if (targetEp > 0 && ep > 0 && ep !== targetEp) continue;
    if (targetEp > 0 && ep === targetEp) score += 15;
    // 标题没写集号的合集：要靠分P确认，优先级略低
    if (targetEp > 1 && ep === 0) score -= 10;
    candidates.push({ bvid, score, ep });
  }
  candidates.sort((a, b) => b.score - a.score);
  for (const c of candidates.slice(0, 3)) {
    const cid = await pickCidByPage(c.bvid, targetEp, c.ep === targetEp, headers);
    if (cid) return cid;
  }
  return null;
}

/** 分P视频按集号取 cid；单P视频只有标题写明本集时才采用，避免放错集的弹幕 */
async function pickCidByPage(bvid, targetEp, titleMatch, headers) {
  let pages = [];
  try {
    const obj = await fetchJson('https://api.bilibili.com/x/player/pagelist?bvid=' + bvid, { headers, timeout: 10 });
    pages = Array.isArray(obj && obj.data) ? obj.data : [];
  } catch (_) {}
  if (!pages.length) return null;
  if (pages.length === 1) {
    if (targetEp > 1 && !titleMatch) return null;
    return pages[0].cid;
  }
  if (targetEp > 0) {
    const hit = pages.find(p => parseEpisodeNumber(p.part) === targetEp);
    if (hit) return hit.cid;
    if (targetEp <= pages.length) return pages[targetEp - 1].cid;
  }
  return pages[0].cid;
}

/** 番剧/影视正片：先搜季度，再从季度信息里按集号取 cid */
async function bangumiDanmakuCid(title, targetEp, headers) {
  const searchURL = 'https://api.bilibili.com/x/web-interface/search/type?search_type=media_bangumi&keyword=' + encodeURIComponent(title);
  let result = [];
  try {
    const obj = await fetchJson(searchURL, { headers, timeout: 10 });
    if (obj && obj.code === 0 && obj.data && Array.isArray(obj.data.result)) result = obj.data.result;
  } catch (_) {}
  const target = normalizeName(title);
  let seasonId = null;
  for (const item of result) {
    const name = normalizeName(stripHtml(item.title));
    if (!name) continue;
    if (name === target || nameMatches(name, title)) {
      if (item.season_id) { seasonId = String(item.season_id); break; }
    }
  }
  if (!seasonId) return null;
  let episodes = [];
  try {
    const obj = await fetchJson('https://api.bilibili.com/pgc/view/web/season?season_id=' + seasonId, { headers, timeout: 10 });
    episodes = obj && obj.result && Array.isArray(obj.result.episodes) ? obj.result.episodes : [];
  } catch (_) {}
  if (!episodes.length) return null;
  if (targetEp > 0) {
    const hit = episodes.find(e => parseEpisodeNumber(String(e.title || '') + String(e.long_title || '')) === targetEp);
    if (hit) return hit.cid;
    if (targetEp <= episodes.length) return episodes[targetEp - 1].cid;
  }
  return episodes[0].cid;
}

function decodeXmlEntities(s) {
  return String(s)
    .replace(/&lt;/g, '<').replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"').replace(/&#39;/g, "'")
    .replace(/&amp;/g, '&');
}

// ---------------------------------------------------------------- 本地媒体代理

function proxyURLFor(target, referer) {
  return proxyBase + '/proxy?url=' + encodeURIComponent(target) + (referer ? '&ref=' + encodeURIComponent(referer) : '');
}

function rewritePlaylist(text, baseURL, referer) {
  const toAbs = raw => {
    try { return new URL(raw, baseURL).toString(); } catch (_) { return raw; }
  };
  return text.split(/\r?\n/).map(line => {
    const trimmed = line.trim();
    if (!trimmed) return line;
    if (trimmed.startsWith('#')) {
      return line.replace(/URI="([^"]+)"/g, (all, uri) => {
        if (!uri || uri.startsWith('data:')) return all;
        return 'URI="' + proxyURLFor(toAbs(uri), referer) + '"';
      });
    }
    return proxyURLFor(toAbs(trimmed), referer);
  }).join('\n');
}

function corsHeaders(extra = {}) {
  return {
    'Access-Control-Allow-Origin': '*',
    'Access-Control-Allow-Methods': 'GET, HEAD, OPTIONS',
    'Access-Control-Allow-Headers': '*',
    ...extra
  };
}

// 图片代理内存缓存：同一封面只回源一次，<img> 与预加载共享，滚动/返回秒出
const proxyImageCache = new Map();
const PROXY_IMAGE_CACHE_LIMIT = 400;

async function handleProxy(req, res, u) {
  if (req.method === 'OPTIONS') {
    res.writeHead(204, corsHeaders());
    res.end();
    return;
  }
  const target = u.searchParams.get('url');
  const referer = u.searchParams.get('ref') || '';
  if (!target || !/^https?:\/\//i.test(target)) {
    res.writeHead(400, corsHeaders({ 'Content-Type': 'text/plain; charset=utf-8' }));
    res.end('bad url');
    return;
  }

  // 命中图片缓存直接返回，避免同一封面被 <img> 与预加载重复回源
  const cacheKey = target + '|' + referer;
  const wantCache = req.method !== 'HEAD' && !req.headers.range;
  if (wantCache) {
    const hit = proxyImageCache.get(cacheKey);
    if (hit) {
      res.writeHead(200, corsHeaders({ 'Content-Type': hit.contentType, 'Cache-Control': 'public, max-age=86400' }));
      res.end(hit.buf);
      return;
    }
  }

  const headers = { 'User-Agent': USER_AGENT, Accept: '*/*' };
  if (referer) headers.Referer = referer;
  else try { headers.Referer = new URL(target).origin; } catch (_) {}
  if (req.headers.range) headers.Range = req.headers.range;

  let upstream;
  try {
    upstream = await fetch(target, {
      method: req.method === 'HEAD' ? 'HEAD' : 'GET',
      headers,
      redirect: 'follow',
      signal: AbortSignal.timeout(30000)
    });
  } catch (e) {
    res.writeHead(502, corsHeaders({ 'Content-Type': 'text/plain; charset=utf-8' }));
    res.end('upstream error: ' + e.message);
    return;
  }

  const contentType = upstream.headers.get('content-type') || 'application/octet-stream';
  // 图片：读入内存并缓存，后续同 URL 直接命中，不再回源
  if (wantCache && upstream.status === 200 && /^image\//i.test(contentType)) {
    try {
      const buf = Buffer.from(await upstream.arrayBuffer());
      if (buf.length && buf.length <= 8 * 1024 * 1024) {
        proxyImageCache.set(cacheKey, { buf, contentType });
        if (proxyImageCache.size > PROXY_IMAGE_CACHE_LIMIT) proxyImageCache.delete(proxyImageCache.keys().next().value);
      }
      res.writeHead(200, corsHeaders({ 'Content-Type': contentType, 'Cache-Control': 'public, max-age=86400' }));
      res.end(buf);
    } catch (e) {
      res.writeHead(502, corsHeaders({ 'Content-Type': 'text/plain; charset=utf-8' }));
      res.end('image read error: ' + e.message);
    }
    return;
  }
  const finalURL = upstream.url || target;
  const isPlaylist = /mpegurl|m3u8/i.test(contentType) || /\.m3u8(?:$|\?)/i.test(finalURL);

  if (isPlaylist) {
    try {
      const text = await upstream.text();
      const rewritten = rewritePlaylist(text, finalURL, referer);
      res.writeHead(upstream.status === 206 ? 200 : upstream.status, corsHeaders({
        'Content-Type': 'application/vnd.apple.mpegurl; charset=utf-8',
        'Cache-Control': 'no-store'
      }));
      res.end(rewritten);
    } catch (e) {
      res.writeHead(502, corsHeaders({ 'Content-Type': 'text/plain; charset=utf-8' }));
      res.end('playlist rewrite error: ' + e.message);
    }
    return;
  }

  const outHeaders = corsHeaders({
    'Content-Type': contentType,
    'Accept-Ranges': upstream.headers.get('accept-ranges') || 'bytes',
    'Cache-Control': 'public, max-age=120'
  });
  const range = upstream.headers.get('content-range');
  if (range) outHeaders['Content-Range'] = range;
  if (upstream.status === 206) {
    const len = upstream.headers.get('content-length');
    if (len) outHeaders['Content-Length'] = len;
  }
  res.writeHead(upstream.status, outHeaders);
  if (req.method === 'HEAD') { res.end(); return; }
  if (!upstream.body) { res.end(); return; }
  try {
    await pipeline(Readable.fromWeb(upstream.body), res);
  } catch (_) {
    try { res.destroy(); } catch (_) {}
  }
}

function startProxyServer() {
  return new Promise(resolve => {
    proxyServer = http.createServer((req, res) => {
      try {
        const u = new URL(req.url, 'http://127.0.0.1');
        if (u.pathname === '/proxy') {
          handleProxy(req, res, u).catch(e => {
            console.error('[proxy]', e && e.message);
            try { res.destroy(); } catch (_) {}
          });
          return;
        }
        if (u.pathname === '/health') {
          res.writeHead(200, corsHeaders({ 'Content-Type': 'application/json' }));
          return res.end(JSON.stringify({ ok: true }));
        }
        res.writeHead(404, corsHeaders({ 'Content-Type': 'text/plain; charset=utf-8' }));
        res.end('not found');
      } catch (e) {
        res.writeHead(500, corsHeaders({ 'Content-Type': 'text/plain; charset=utf-8' }));
        res.end(e.message);
      }
    });
    proxyServer.listen(0, '127.0.0.1', () => {
      proxyBase = 'http://127.0.0.1:' + proxyServer.address().port;
      console.log('[proxy] ' + proxyBase);
      resolve();
    });
  });
}

// ---------------------------------------------------------------- IPC

function registerIPC() {
  ipcMain.handle('state:get', () => ({
    state: appState,
    proxyBase,
    version: app.getVersion(),
    configLoaded: !!config,
    siteCount: config ? currentSites().length : 0,
    configSource: currentConfigLabel
  }));

  ipcMain.handle('state:set', (_e, patch) => {
    const beforeFavorites = appState && Array.isArray(appState.favorites) ? appState.favorites.slice() : [];
    // 写入前按归一化片名去重，防止不同站点/线路把同一部剧反复收藏成多条
    if (patch && Array.isArray(patch.favorites)) patch.favorites = dedupeFavorites(patch.favorites);
    const st = saveState(patch);
    if (patch && Array.isArray(patch.history)) scheduleSyncUpload();
    if (patch && Array.isArray(patch.favorites)) {
      // 收藏有增删都要上传：删除的额外补一条墓碑
      queueRemovedFavorites(beforeFavorites, patch.favorites);
      scheduleSyncUpload();
    }
    return st;
  });

  ipcMain.handle('config:load', async (_e, opts) => {
    // 用户在设置面板手动点选某个镜像 / 自定义源：精确加载该 URL，不做回退遍历
    if (opts && opts.exactUrl) {
      return loadConfig(true, { exactUrl: opts.exactUrl });
    }
    // 用户选择「自动」：清除手动锁定，从主源开始自动遍历找第一个可用的
    if (opts && opts.auto) {
      appState.preferences.exactConfigURL = '';
      appState.preferences.useCustomConfig = false;
      appState.preferences.mirrorIndex = 0;
      mirrorIndex = 0;
      saveState();
      return loadConfig(true);
    }
    if (opts && Number.isInteger(opts.mirrorIndex)) {
      const idx = Math.max(0, Math.min(opts.mirrorIndex, MIRRORS.length - 1));
      mirrorIndex = idx;
      saveState({ preferences: { mirrorIndex: idx, useCustomConfig: false, exactConfigURL: '' } });
      return loadConfig(true);
    }
    return loadConfig(!!(opts && opts.force));
  });

  ipcMain.handle('config:mirrors', () => allMirrors().map((_, i) => mirrorMeta(i)));

  ipcMain.handle('config:pick-file', async () => {
    const r = await dialog.showOpenDialog(mainWindow, {
      title: '选择配置 JSON 文件',
      properties: ['openFile'],
      filters: [{ name: 'JSON', extensions: ['json', 'txt'] }]
    });
    if (r.canceled || !r.filePaths.length) return null;
    return r.filePaths[0];
  });

  ipcMain.handle('sites:list', () => currentSites().map(s => ({
    key: s.key, name: s.name, title: s.title, searchable: s.searchable
  })));

  ipcMain.handle('cms:home', async (_e, { siteKey }) => {
    if (!ensureConfigLoaded()) return { ok: false, error: '配置未加载' };
    const site = siteForKey(siteKey) || currentSites()[0];
    if (!site) return { ok: false, error: '没有可用站点' };
    try {
      const { list, classes } = await cmsHome(site);
      return { ok: true, site: { key: site.key, title: site.title }, list: list.filter(v => !isAdultVideo(v)), classes };
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });

  ipcMain.handle('cms:list', async (_e, { siteKey, tid, page }) => {
    if (!ensureConfigLoaded()) return { ok: false, error: '配置未加载' };
    const site = siteForKey(siteKey) || currentSites()[0];
    if (!site) return { ok: false, error: '没有可用站点' };
    try {
      const { list, classes } = await cmsList(site, tid, page);
      return { ok: true, list: list.filter(v => !isAdultVideo(v)), classes };
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });

  ipcMain.handle('aggregate:home', async () => {
    if (!ensureConfigLoaded()) return { ok: false, error: '配置未加载' };
    try {
      const result = await aggregateHome();
      return { ok: true, ...result };
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });

  ipcMain.handle('aggregate:quick-home', async () => {
    if (!ensureConfigLoaded()) return { ok: false, error: '配置未加载' };
    try {
      const result = await aggregateQuickHome();
      return { ok: true, ...result };
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });

  ipcMain.handle('aggregate:list', async (_e, { tid, page }) => {
    if (!ensureConfigLoaded()) return { ok: false, error: '配置未加载' };
    try {
      return { ok: true, list: await aggregateCategory(tid, page) };
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });

  ipcMain.handle('douban:home', async () => {
    try {
      const result = await doubanCategory('movie', 1);
      return { ok: true, classes: DOUBAN_TYPES.map(t => ({ ...t })), list: result.list, fallback: result.fallback };
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });

  ipcMain.handle('douban:list', async (_e, { tid, page }) => {
    try {
      const result = await doubanCategory(tid, page);
      return { ok: true, list: result.list, fallback: result.fallback };
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });

  ipcMain.handle('douban:resolve', async (_e, { video }) => {
    if (!ensureConfigLoaded()) return { ok: false, error: '配置未加载，请先在设置中加载配置源' };
    try {
      return await resolveDoubanCatalog(video);
    } catch (e) {
      return { ok: false, error: e.message || DOUBAN_NOT_FOUND };
    }
  });

  ipcMain.handle('search:cancel', () => {
    // 用户回到首页/清空搜索：作废正在跑的搜索，后续批次直接停止
    searchGeneration++;
    return { ok: true };
  });

  ipcMain.handle('search:all', async (e, { keyword }) => {
    if (!ensureConfigLoaded()) return { ok: false, error: '配置未加载' };
    try {
      const items = await searchAll(keyword, e.sender);
      return { ok: true, items };
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });

  ipcMain.handle('detail:aggregate', async (e, { video, sources, token }) => {
    if (!ensureConfigLoaded()) return { ok: false, error: '配置未加载' };
    if (video && (video.catalog || video.doubanId)) return { ok: false, error: DOUBAN_NOT_FOUND };
    try {
      const lines = await aggregate(video, sources, partial => {
        try {
          if (!e.sender.isDestroyed()) e.sender.send('detail:partial', { token, lines: partial });
        } catch (_) {}
      });
      return { ok: true, video, lines };
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });

  ipcMain.handle('resolve:parse', async (_e, { url }) => {
    try {
      const r = await resolveParse(url);
      return r ? { ok: true, url: r.url, name: r.name } : { ok: false, error: '自动解析失败' };
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });

  ipcMain.handle('live:load', async (_e, { force }) => {
    try {
      return await loadLive(!!force);
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });

  ipcMain.handle('danmaku:fetch', async (_e, { title, episode }) => {
    try {
      return { ok: true, comments: await fetchDanmaku(title, episode) };
    } catch (e) {
      return { ok: false, error: e.message, comments: [] };
    }
  });

  ipcMain.handle('proxy:base', () => proxyBase);

  ipcMain.handle('open:external', async (_e, { url }) => {
    if (url && /^https?:\/\//i.test(url)) await shell.openExternal(url);
  });

  // 账号与跨端投屏
  ipcMain.handle('sync:login', async (_e, { username, password }) => {
    try { return await syncAuth('/login', username, password); }
    catch (e) { return { ok: false, error: e.message }; }
  });

  ipcMain.handle('sync:register', async (_e, { username, password }) => {
    try { return await syncAuth('/register', username, password); }
    catch (e) { return { ok: false, error: e.message }; }
  });

  ipcMain.handle('sync:logout', async () => {
    const prefs = appState.preferences;
    try {
      if (prefs.syncToken) {
        await syncRequest('/device/leave', { method: 'POST', body: { id: prefs.deviceId } });
      }
    } catch (_) {}
    stopDeviceLoop();
    stopSyncLoop();
    devicePlaying = null;
    // 退出账号时清空本机播放记录与收藏，其它设置保留
    saveState({ preferences: { syncUsername: '', syncToken: '' }, history: [], favorites: [] });
    return { ok: true };
  });

  ipcMain.handle('sync:push', async () => {
    const r = await syncUploadHistory();
    return { ...r, history: appState.history };
  });

  ipcMain.handle('sync:pull', async () => {
    const r = await syncDownloadHistory(true);
    return { ...r, history: appState.history };
  });

  ipcMain.handle('sync:now', async () => {
    const up = await syncUploadHistory();
    if (!up.ok) return { ...up, history: appState.history };
    const down = await syncDownloadHistory(false);
    return { ...down, history: appState.history };
  });

  ipcMain.handle('device:info', () => ({
    id: appState.preferences.deviceId,
    name: appState.preferences.deviceName,
    type: DEVICE_TYPE,
    username: appState.preferences.syncUsername,
    loggedIn: false
  }));

  ipcMain.handle('device:playing', (_e, playing) => {
    devicePlaying = playing || null;
    if (!devicePlaying && syncUploadPending) {
      syncUploadPending = false;
      scheduleSyncUpload();
    }
    return { ok: true };
  });

  ipcMain.handle('devices:list', async () => {
    try {
      const data = await syncRequest('/devices', { method: 'GET' });
      return { ok: true, devices: data.devices || [] };
    } catch (e) {
      return { ok: false, error: e.message, devices: [] };
    }
  });

  ipcMain.handle('remote:play', async (_e, { target, payload }) => {
    try {
      return await syncRequest('/play', { method: 'POST', body: { target, payload } });
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });

  ipcMain.handle('remote:ack', async (_e, { id }) => {
    try {
      await syncRequest('/play/ack', { method: 'POST', body: { id } });
    } catch (_) {}
    return { ok: true };
  });

  ipcMain.handle('update:check', async () => {
    try {
      return await checkForUpdate();
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });

  ipcMain.handle('update:download', async (_e, { url, name }) => {
    try {
      const dest = path.join(app.getPath('downloads'), name || 'siyecao-update.zip');
      await httpsDownload(url, dest);
      shell.showItemInFolder(dest);
      return { ok: true, path: dest };
    } catch (e) {
      return { ok: false, error: e.message };
    }
  });
}

// ---------------------------------------------------------------- 自有更新源
// 发布规则：tag 为 v1.6.0 形式，资源里放 Windows 的 zip，例如
// 四叶草TV-Windows-1.6.0-win32-x64.zip。只挑比当前版本新的正式 release。

const UPDATE_REPO = 'moecao/dglz';

function httpsRequest(url, redirects = 5) {
  return new Promise((resolve, reject) => {
    const req = https.get(url, { headers: { 'User-Agent': USER_AGENT, Accept: 'application/vnd.github+json' } }, res => {
      if (res.statusCode >= 300 && res.statusCode < 400 && res.headers.location && redirects > 0) {
        res.resume();
        httpsRequest(new URL(res.headers.location, url).toString(), redirects - 1).then(resolve, reject);
        return;
      }
      if (res.statusCode !== 200) {
        res.resume();
        reject(new Error('HTTP ' + res.statusCode));
        return;
      }
      resolve(res);
    });
    req.setTimeout(30000, () => req.destroy(new Error('请求超时')));
    req.on('error', reject);
  });
}

async function httpsBuffer(url) {
  const res = await httpsRequest(url);
  const chunks = [];
  for await (const c of res) chunks.push(c);
  return Buffer.concat(chunks);
}

async function httpsDownload(url, dest) {
  const res = await httpsRequest(url);
  await pipeline(res, fs.createWriteStream(dest));
  return dest;
}

function newerVersion(candidate, current) {
  const a = String(candidate).replace(/^v/i, '').split('.').map(n => parseInt(n, 10) || 0);
  const b = String(current).split('.').map(n => parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    const x = a[i] || 0, y = b[i] || 0;
    if (x !== y) return x > y;
  }
  return false;
}

async function checkForUpdate() {
  const current = app.getVersion();
  const buf = await httpsBuffer(`https://api.github.com/repos/${UPDATE_REPO}/releases?per_page=30`);
  const list = JSON.parse(buf.toString('utf8'));
  if (!Array.isArray(list)) throw new Error('更新接口返回异常');
  for (const rel of list) {
    if (rel.draft || rel.prerelease) continue;
    const tag = String(rel.tag_name || '').replace(/^v/i, '');
    if (!newerVersion(tag, current)) continue;
    const assets = rel.assets || [];
    const asset = assets.find(a => /windows/i.test(a.name || '') && /\.zip$/i.test(a.name || '')) ||
      assets.find(a => /\.zip$/i.test(a.name || ''));
    if (!asset) continue;
    return { ok: true, current, latest: tag, notes: rel.body || '', url: asset.browser_download_url, name: asset.name };
  }
  return { ok: true, current, latest: '' };
}

// ---------------------------------------------------------------- 窗口

function createWindow() {
  mainWindow = new BrowserWindow({
    width: 1440,
    height: 900,
    minWidth: 520,
    minHeight: 360,
    alwaysOnTop: appState.preferences.alwaysOnTop === true,
    backgroundColor: '#0b0d10',
    icon: path.join(__dirname, 'assets', 'icon.png'),
    title: '四叶草TV',
    autoHideMenuBar: true,
    show: false,
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: false,
      backgroundThrottling: false
    }
  });
  mainWindow.setMenuBarVisibility(false);
  mainWindow.loadFile(path.join(__dirname, 'renderer', 'index.html'));
  mainWindow.once('ready-to-show', () => mainWindow.show());
  mainWindow.on('closed', () => { mainWindow = null; });

  // 把 renderer 里的 console 转发到 main.js stderr（Electron 日志）
  mainWindow.webContents.on('console-message', (_e, level, msg, line, source) => {
    const lvl = ['VERBOSE','INFO','WARNING','ERROR'][level] || String(level);
    process.stderr.write(`[renderer:${lvl}] ${msg}${line ? ` (${source}:${line})` : ''}\n`);
  });
  mainWindow.webContents.on('render-process-gone', (_e, details) => {
    process.stderr.write(`[RENDERER GONE] reason=${details.reason} exitCode=${details.exitCode}\n`);
  });
}

// 远端投屏触发时没有用户手势，需要允许自动播放
app.commandLine.appendSwitch('autoplay-policy', 'no-user-gesture-required');

app.whenReady().then(async () => {
  loadState();
  registerIPC();
  await startProxyServer();
  createWindow();
  startDeviceLoop();
  syncUploadHistory().catch(() => {});
  startSyncLoop();
  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) createWindow();
  });
});

app.on('window-all-closed', () => {
  if (proxyServer) try { proxyServer.close(); } catch (_) {}
  if (process.platform !== 'darwin') app.quit();
});
