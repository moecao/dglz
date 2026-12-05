'use strict';

// 全局崩溃兜底：把渲染进程里的异常打到 console（Electron stderr 可捕获）
window.addEventListener('error', e => {
  console.error('[GLOBAL ERROR]', e.message, '@', e.filename, e.lineno, e.colno, e.error);
});
window.addEventListener('unhandledrejection', e => {
  console.error('[UNHANDLED REJECTION]', e.reason && e.reason.message || e.reason);
});

const API = window.api;
const $ = sel => document.querySelector(sel);

const S = {
  proxyBase: '',
  version: '',
  prefs: {},
  history: [],
  favorites: [],
  sites: [],
  mirrors: [],
  page: 'home',
  latestSiteKey: '',
  latestClasses: [],
  currentTid: '',
  currentPage: 1,
  aggregateClasses: [],
  aggregateTid: '',
  aggregatePage: 1,
  aggregateItems: [],
  aggregateToken: 0,
  aggregateCatalogToken: 0,
  aggregateEmptyTids: new Set(),
  aggregateHasMore: false,
  aggregateLoading: false,
  aggregateCategoryCache: Object.create(null),
  doubanTid: 'movie',
  doubanPage: 1,
  doubanItems: [],
  doubanToken: 0,
  doubanHasMore: false,
  doubanLoading: false,
  doubanResolveToken: 0,
  searchToken: 0,
  searchKeyword: '',
  searchItems: [],
  live: { groups: [], group: '', filter: '', health: {}, probeToken: 0, probing: false },
  libTab: 'favorites',
  detail: null,
  detailToken: 0,
  quick: null,
  lastNonSearchPage: 'home'
};

const P = {
  active: false,
  video: null,
  title: '',
  lines: [],
  lineIndex: 0,
  epIndex: 0,
  failed: new Set(),
  switching: false,
  hls: null,
  currentUrl: '',
  currentRaw: '',
  referer: '',
  startedAt: 0,
  lastSave: 0,
  watchdog: null,
  hideTimer: null,
  // 卡顿自动换线路（与 6.1.3 各端一致）
  stallEpisodes: [],
  bufferStartedAt: 0,
  playbackReady: false,
  sessionReadyAt: 0,
  lastSeekAt: 0,
  lastStutterSwitchAt: 0,
  stutterSwitchCount: 0,
  stutterGaveUp: false,
  stutteredAt: {},
  // MEDIA_ERROR 重试计数：每次 loadMedia 重置；超过上限不再 recoverMediaError，直接换线，避免在解码能力弱的平台上无限重试卡死
  mediaErrorRetries: 0,
  filmKey: '',
  danmaku: [],
  danmakuSpawned: 0,
  danmakuItems: [],
  danmakuOn: true,
  danmakuRAF: null,
  live: false
};

// ---------------------------------------------------------------- 工具

function escapeHtml(s) {
  return String(s == null ? '' : s)
    .replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;').replace(/'/g, '&#39;');
}

function toast(msg, ms = 2200) {
  const el = $('#toast');
  el.textContent = msg;
  el.classList.add('show');
  clearTimeout(toast._t);
  toast._t = setTimeout(() => el.classList.remove('show'), ms);
}

function proxyUrl(url, referer) {
  return SiCover.proxyUrl(S.proxyBase || '', url, referer);
}

// 封面走 cover:// 协议：Windows/Android 上 WebView 会把它映射成 http://cover.localhost/，
// macOS/Linux 上是原生 scheme cover://localhost/（见 cover-url.js 的 detectCoverBase）；视频流仍走 /proxy
function coverUrl(url, referer, title) {
  return SiCover.coverUrl(url, referer, title);
}

function originOf(url) {
  try { return new URL(url).origin; } catch (_) { return ''; }
}

// 默认线路：优先首集可直接播放（m3u8/mp4 等）的线路；分享页类线路要走解析，可能等很久才失败
function bestLineIndex(lines) {
  if (!Array.isArray(lines) || !lines.length) return 0;
  let bestIdx = -1;
  let bestMs = Infinity;
  for (let i = 0; i < lines.length; i++) {
    const l = lines[i];
    if (!l || l.isPanLine || !l.episodes || !l.episodes[0] || !isPlayableUrl(l.episodes[0].url)) continue;
    const ms = l.speedMs > 0 ? l.speedMs : 999999;
    if (ms < bestMs) {
      bestMs = ms;
      bestIdx = i;
    }
  }
  return bestIdx >= 0 ? bestIdx : 0;
}

function isPlayableUrl(url) {
  const lower = String(url || '').toLowerCase();
  const path = lower.split('?')[0];
  return ['.m3u8', '.mp4', '.mov', '.m4v', '.mpd', '.ts'].some(ext => path.includes(ext)) || lower.includes('m3u8');
}

function normalizeTitle(name, keepSeason = false) {
  let t = String(name || '').toLowerCase();
  t = t.replace(/[（(\[【][^）)\]】]*[）)\]】]/g, '');
  try { t = t.replace(/[\s\p{P}\p{S}。，、！？：；“”‘’（）《》【】·…—-]+/gu, ''); }
  catch (_) { t = t.replace(/[\s。，、！？：；“”‘’（）《》【】·…—-]+/g, ''); }
  const suffix = keepSeason
    ? '(第[0-9一二三四五六七八九十百千]+[集话]|全[0-9]+集|更新至.*|(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|国语|粤语|英语|中字|字幕|完整版|抢先版|未删减|加长版)+)'
    : '(第[0-9一二三四五六七八九十百千]+[集话期季]|全[0-9]+集|更新至.*|(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|国语|粤语|英语|中字|字幕|完整版|抢先版|未删减|加长版)+)';
  return t.replace(new RegExp(suffix, 'gi'), '').trim();
}

/// 聚合列表去重键：片名去除画质/语言标签，再带上年份，避免不同年份的同名片被误合并
function isHKCategoryName(name) {
  return /港|粤语|粵語|TVB/i.test(String(name || ''));
}

function hasCantonese(v) {
  if (!v || typeof v !== 'object') return false;
  const text = [v.name, v.remarks, v.typeName, v.note, v.playFrom].filter(Boolean).join(' ').toLowerCase();
  return text.includes('粤语') || text.includes('粵語') || text.includes('cantonese');
}

function isMandarinOnly(v) {
  if (!v || typeof v !== 'object' || hasCantonese(v)) return false;
  const text = [v.name, v.remarks, v.typeName, v.note].filter(Boolean).join(' ').toLowerCase();
  if (text.includes('双语') || text.includes('雙語') || text.includes('粤语') || text.includes('粵語')) return false;
  return text.includes('国语') || text.includes('國語') || text.includes('普通话');
}

function filterHKCantonese(list) {
  const filtered = (list || []).filter(v => !isMandarinOnly(v));
  return filtered.sort((a, b) => (hasCantonese(a) ? 0 : 1) - (hasCantonese(b) ? 0 : 1));
}

function aggVideoKey(item) {
  const v = item && typeof item === 'object' ? item : { name: item };
  const name = normalizeTitle(v.name, true);
  if (!name) return '';
  return name + '|' + String(v.year || '');
}

/// 是否是同一部影片：季数一致优先，缺季数时允许长度接近的前后缀匹配
function sameFilmName(a, b) {
  const sa = normalizeTitle(a, true);
  const sb = normalizeTitle(b, true);
  if (!sa || !sb) return false;
  if (sa === sb) return true;
  const qa = (String(a).match(/第[0-9一二三四五六七八九十百千]+季/) || [''])[0];
  const qb = (String(b).match(/第[0-9一二三四五六七八九十百千]+季/) || [''])[0];
  if (qa && qb && qa !== qb) return false;
  const pa = normalizeTitle(a);
  const pb = normalizeTitle(b);
  if (!pa || !pb) return false;
  if (pa === pb) return true;
  const min = Math.min(pa.length, pb.length);
  const max = Math.max(pa.length, pb.length);
  return min >= 4 && max - min <= 2 && (pa.includes(pb) || pb.includes(pa));
}

function fmtTime(sec) {
  const s = Math.max(0, Math.floor(Number(sec) || 0));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = s % 60;
  return (h ? String(h).padStart(2, '0') + ':' : '') + String(m).padStart(2, '0') + ':' + String(ss).padStart(2, '0');
}

function savePrefs(patch) {
  S.prefs = { ...S.prefs, ...patch };
  return API.setState({ preferences: S.prefs });
}

/** 同步顶部导航与播放页的「置顶」按钮状态（与 Mac 端行为一致） */
function syncOntopUI() {
  const on = S.prefs.alwaysOnTop === true;
  [$('#top-ontop'), $('#player-ontop')].forEach(btn => {
    if (!btn) return;
    btn.classList.toggle('on', on);
    btn.title = on ? '取消窗口置顶' : '窗口始终显示在最前';
  });
}

function toggleOntop() {
  const on = !(S.prefs.alwaysOnTop === true);
  savePrefs({ alwaysOnTop: on });
  syncOntopUI();
  toast(on ? '窗口已置顶' : '已取消置顶');
}

function debounce(fn, wait) {
  let t;
  return (...args) => { clearTimeout(t); t = setTimeout(() => fn(...args), wait); };
}

// ---------------------------------------------------------------- 启动

async function boot() {
  try {
    const st = await API.getState();
    S.proxyBase = st.proxyBase || '';
    S.version = st.version || '';
    S.prefs = st.state.preferences || {};
    S.history = Array.isArray(st.state.history) ? st.state.history : [];
    S.favorites = Array.isArray(st.state.favorites) ? st.state.favorites : [];
    if (API.configMirrors) {
      try {
        const ms = await API.configMirrors();
        S.mirrors = Array.isArray(ms) ? ms : [];
      } catch (_) {}
    }
    $('#version-text').textContent = '终极版本1.0' + (S.version ? ' (v' + S.version + ')' : '');
    applyNavPin();
    syncSettingsUI();
    renderContinue();
    await refreshConfig(false);
    await loadHome();
    populateSites();
    API.onSearchProgress(onSearchProgress);
    API.onDetailPartial(onDetailPartial);
    API.onRemoteCommand(handleRemoteCommand);
    API.onSyncUpdated(onSyncUpdated);
    if (API.onGstMissing) API.onGstMissing(onGstMissing);
  if (API.onMiniSync) API.onMiniSync(data => {
    if (!data) return;
    P.externalMini = false;
    if (data.restore && P.active && P.currentUrl) {
      showPlayer();
      const curLine = (P.lines && P.lines[P.lineIndex]) || {};
      loadMedia(P.currentUrl, Number(data.currentTime) || 0, {
        ...curLine,
        isLocalCache: !!P.playingLocalCache,
        isSharedCache: !!P.playingSharedCache
      });
      if (data.paused) {
        const v = $('#video');
        if (v) v.addEventListener('playing', () => { try { v.pause(); } catch (_) {} }, { once: true });
      }
    } else if (data.closed) {
      hidePlayer();
    }
  });
    await refreshSyncUI();
    if (syncInfo.loggedIn) pullHistory(true);
    checkForUpdate(false);
  } catch (e) {
    console.error(e);
    $('#home-loading-text').textContent = '启动失败：' + e.message;
  }
}

async function refreshConfig(force) {
  const r = await API.loadConfig({ force });
  if (!r.ok) {
    $('#brand-sub').textContent = '配置加载失败';
    $('#config-status').textContent = '配置加载失败：' + (r.error || '未知错误');
    return false;
  }
  $('#brand-sub').textContent = r.siteCount + ' 个站点 · ' + r.source;
  $('#config-status').textContent = '已加载 ' + r.siteCount + ' 个站点（' + r.source + '）' + (r.warning ? '；' + r.warning : '');
  S.sites = await API.listSites();
  if (!S.prefs.preferredSiteKey && S.sites.length) {
    S.prefs.preferredSiteKey = S.sites[0].key;
    savePrefs({ preferredSiteKey: S.prefs.preferredSiteKey });
  }
  populateSites();
  return true;
}

function populateSites() {
  const box = $('#site-list');
  if (!box) return;
  box.innerHTML = S.sites.map(s =>
    `<div class="site-item" title="${escapeHtml(s.name)}"><b>${escapeHtml(s.title || s.name)}</b><span>${s.searchable ? '可搜索' : '仅浏览'}</span></div>`
  ).join('') || '<p class="muted small">暂无可用站点</p>';
}

// ---------------------------------------------------------------- 自有更新源

async function checkForUpdate(manual) {
  const status = $('#update-status');
  if (status) status.textContent = '正在检查更新…';
  const r = await API.updateCheck();
  if (!r.ok) {
    if (status) status.textContent = '检查更新失败：' + r.error;
    if (manual) toast('检查更新失败：' + r.error);
    return;
  }
  S.update = r;
  if (r.latest) {
    const isExe = /\.exe$/i.test(r.name || '');
    if (status) status.textContent = isExe
      ? `发现新版本 ${r.latest}（当前 ${r.current}），点击「下载更新」，校验通过后可一键安装`
      : `发现新版本 ${r.latest}（当前 ${r.current}），下载 zip 解压覆盖旧目录即可`;
    $('#update-download').classList.remove('hidden');
    $('#update-notes').textContent = r.notes || '';
    toast(`发现新版本 ${r.latest}，可在「设置 → 版本更新」中下载`);
  } else {
    if (status) status.textContent = `当前已是最新版本 ${r.current} · 更新来自四叶草自有发布仓库`;
    if (manual) toast('当前已是最新版本');
  }
}

async function downloadAppUpdate() {
  if (!S.update || !S.update.url) return;
  toast('开始下载更新包…');
  const r = await API.updateDownload({ url: S.update.url, name: S.update.name, sha256: S.update.sha256 || '', sha256Url: S.update.sha256Url || '' });
  if (!r.ok) { toast('下载更新失败：' + r.error); return; }
  if (r.installable) {
    if (confirm('更新包已下载并通过 SHA256 校验。现在运行安装程序吗？\n（安装程序将覆盖升级当前版本，请先保存正在进行的操作）')) {
      const i = await API.updateInstall();
      if (!i.ok) toast('启动安装失败：' + i.error, 4000);
    } else {
      toast('更新包已下载并校验，可稍后在「设置 → 版本更新」重新下载安装', 4000);
    }
  } else {
    toast('更新包已下载，解压覆盖旧目录即可', 4000);
  }
}

// ---------------------------------------------------------------- 通用卡片

// 封面图内存缓存：首次加载后转成缩小版 dataURL，切分类/重建卡片时直接同步赋值，不重新下载也不闪白。
const coverCache = new Map();
const COVER_CACHE_LIMIT = 300;

function storeCoverData(url, img) {
  try {
    const w = img.naturalWidth || img.width;
    const h = img.naturalHeight || img.height;
    if (!w || !h) return;
    // 卡片封面显示尺寸很小，缩到 480px 再编码，控制内存与编码耗时
    const scale = Math.min(1, 480 / Math.max(w, h));
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.round(w * scale));
    canvas.height = Math.max(1, Math.round(h * scale));
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
    const entry = coverCache.get(url);
    if (entry) entry.dataURL = canvas.toDataURL('image/jpeg', 0.85);
  } catch (_) {
    // 取不到像素时保留 Image 对象，下次渲染仍可直接复用
  }
}

function warmCover(url) {
  if (!url) return null;
  let entry = coverCache.get(url);
  if (entry) {
    // 命中即刷新到队尾（最近使用），实现真正的 LRU
    coverCache.delete(url);
    coverCache.set(url, entry);
    return entry;
  }
  entry = { img: null, dataURL: '' };
  coverCache.set(url, entry);
  // 不再主动预下载：真正可见的 <img loading=lazy> 加载完成后再由 markLoaded 回填缓存
  while (coverCache.size > COVER_CACHE_LIMIT) {
    coverCache.delete(coverCache.keys().next().value);
  }
  return entry;
}

function coverReady(img) {
  return !!(img && img.complete && img.naturalWidth > 0);
}

const coverQueue = SiQueue.create(document, window);

function makeCard(item, opts = {}) {
  const card = document.createElement('div');
  card.className = 'card';
  if (item && item.id) card.dataset.itemId = String(item.id);
  const title = opts.title || item.name || '';
  const sub = opts.sub != null ? opts.sub : [item.year, item.typeName, item.remarks].filter(Boolean).join(' · ');
  const badge = opts.badge || '';
  const pic = item.pic || '';
  card._item = item;
  card._opts = opts;
  card._pic = pic;
  const coverSrc = pic ? coverUrl(pic, '', title) : '';
  // 已缓存的封面用 dataURL 同步赋值，首次渲染就带 loaded，避免占位图闪一下
  const coverEntry = coverSrc ? warmCover(coverSrc) : null;
  const coverData = coverEntry && coverEntry.dataURL;
  const coverLoaded = !!coverData || coverReady(coverEntry && coverEntry.img);
  const img = coverSrc
    ? (coverData
        ? `<img src="${coverData}" crossorigin="anonymous" alt="" class="loaded" decoding="async" />`
        : (coverLoaded
            ? `<img src="${escapeHtml(coverSrc)}" crossorigin="anonymous" alt="" class="loaded" decoding="async" />`
            : `<img data-src="${escapeHtml(coverSrc)}" crossorigin="anonymous" alt="" decoding="async" />`))
    : '';
  const progress = opts.progress != null
    ? `<div class="progress"><i style="width:${Math.min(100, Math.max(0, opts.progress))}%"></i></div>` : '';
  const remove = opts.onRemove
    ? `<button class="remove" title="移除"><svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16"/><path d="M9 7V5h6v2"/><path d="M6 7l1 13h10l1-13"/></svg></button>`
    : '';
  // 右上角：投屏到其它设备（与 mac 端一致）
  const cast = '';
  const play = opts.play ? '<button class="play-hover" title="播放">▶</button>' : '';
  card.innerHTML = `
    <div class="poster">
      <div class="poster-fallback"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M7 4v16M17 4v16M3 9h4M3 15h4M17 9h4M17 15h4"/></svg></div>
      ${img}
      ${badge ? `<span class="badge ${opts.badgeGold ? 'gold' : ''}">${escapeHtml(badge)}</span>` : ''}
      ${remove}
      ${cast}
      ${play}
      ${progress}
    </div>
    <div class="caption"><strong title="${escapeHtml(title)}">${escapeHtml(title)}</strong><span title="${escapeHtml(sub)}">${escapeHtml(sub)}</span></div>
  `;
  const showFallbackTitle = () => {
    const fb = card.querySelector('.poster-fallback');
    if (fb) fb.style.display = '';
    if (fb && title && !fb.classList.contains('has-title')) {
      fb.classList.add('has-title');
      const t = document.createElement('span');
      t.className = 'fb-title';
      t.textContent = title;
      fb.appendChild(t);
    }
  };
  const demoteNoCover = () => {
    if (card.dataset.coverDemoted === '1') return;
    card.dataset.coverDemoted = '1';
    card.classList.add('hidden');
    if (card.parentElement) card.parentElement.appendChild(card);
  };
  const healCardCover = async () => {
    if (card.dataset.coverHealed === '1') {
      demoteNoCover();
      return;
    }
    card.dataset.coverHealed = '1';
    if (!title || !API.matchCover) {
      demoteNoCover();
      return;
    }
    try {
      const res = await API.matchCover({ title });
      if (res && res.ok && res.pic) {
        const posterEl = card.querySelector('.poster');
        let imgEl = card.querySelector('img');
        if (!imgEl && posterEl) {
          imgEl = document.createElement('img');
          imgEl.alt = title;
          imgEl.referrerPolicy = 'no-referrer';
          imgEl.addEventListener('load', () => {
            imgEl.classList.add('loaded');
            const fb = card.querySelector('.poster-fallback');
            if (fb) fb.style.display = 'none';
          });
          imgEl.addEventListener('error', demoteNoCover, { once: true });
          posterEl.insertBefore(imgEl, posterEl.firstChild);
        }
        if (imgEl) {
          const proxied = coverUrl(res.pic, item?.siteKey || '', title);
          if (proxied) {
            imgEl.src = proxied;
            return;
          }
        }
      }
    } catch (_) {}
    demoteNoCover();
  };
  // 没有封面地址：占位图下直接显示片名并自动匹配豆瓣封面
  if (!coverSrc) {
    showFallbackTitle();
    healCardCover();
  }
  const image = card.querySelector('img');
  if (image) {
    const markLoaded = () => {
      image.classList.add('loaded');
      const fb = card.querySelector('.poster-fallback');
      if (fb) fb.style.display = 'none';
    };
    image.addEventListener('load', () => {
      markLoaded();
      if (coverEntry && !coverEntry.dataURL) {
        coverEntry.img = image;
        const scheduleEncode = () => {
          if (image.complete && image.naturalWidth > 0 && !coverEntry.dataURL) {
            storeCoverData(coverSrc, image);
            if (coverEntry.dataURL) coverEntry.img = null;
          }
        };
        if (typeof requestIdleCallback === 'function') requestIdleCallback(scheduleEncode, { timeout: 600 });
        else setTimeout(scheduleEncode, 120);
      }
    });
    image.addEventListener('error', () => {
      image.classList.remove('loaded');
      image.removeAttribute('src');
      showFallbackTitle();
      healCardCover();
    });
    if (image.complete && image.naturalWidth > 0) markLoaded();
    else if (image.dataset.src) coverQueue.register(image);
  }
  const removeBtn = card.querySelector('.remove');
  if (removeBtn) removeBtn.addEventListener('click', e => { e.stopPropagation(); card._opts.onRemove && card._opts.onRemove(card._item); });
  const castBtn = card.querySelector('.cast-hover');
  if (castBtn) castBtn.addEventListener('click', e => { e.stopPropagation(); card._opts.onCast && card._opts.onCast(card._item); });
  const hover = card.querySelector('.play-hover');
  if (hover) hover.addEventListener('click', e => { e.stopPropagation(); const fn = card._opts.onPlay || card._opts.onClick; fn && fn(card._item); });
  card.addEventListener('click', () => card._opts.onClick && card._opts.onClick(card._item));
  // 悬停预取：停留 150ms 才触发，离开取消；每张卡片最多预取一次，后端自带去重与并发上限
  if (item && item.siteKey && item.vodId && !item.catalog && !item.doubanId && API.prefetchDetail) {
    let timer = null;
    let done = false;
    card.addEventListener('pointerenter', () => {
      if (done) return;
      timer = setTimeout(() => {
        done = true;
        API.prefetchDetail({ video: item, sources: item.sources || null }).catch(() => {});
      }, 150);
    });
    card.addEventListener('pointerleave', () => { if (timer) { clearTimeout(timer); timer = null; } });
  }
  return card;
}

const PREWARMED_COVER_URLS = new Set();

function renderGrid(container, items, opts = {}) {
  container.innerHTML = '';
  appendGrid(container, items, opts);
}

function appendGrid(container, items, opts = {}) {
  if (!Array.isArray(items) || !items.length) return;
  const frag = document.createDocumentFragment();
  const prewarm = [];
  for (const item of items) {
    if (item && item.pic && prewarm.length < 24 && !PREWARMED_COVER_URLS.has(item.pic)) {
      if (PREWARMED_COVER_URLS.size >= 500) PREWARMED_COVER_URLS.clear();
      PREWARMED_COVER_URLS.add(item.pic);
      prewarm.push(item.pic);
    }
    frag.appendChild(makeCard(item, {
      title: opts.titleOf ? opts.titleOf(item) : item.name,
      sub: opts.subOf ? opts.subOf(item) : undefined,
      badge: opts.badgeOf ? opts.badgeOf(item) : '',
      badgeGold: opts.badgeGold,
      progress: opts.progressOf ? opts.progressOf(item) : null,
      onClick: () => opts.onClick && opts.onClick(item),
      onPlay: () => (opts.onPlay ? opts.onPlay(item) : opts.onClick && opts.onClick(item)),
      onCast: opts.onCast ? () => opts.onCast(item) : null,
      onRemove: opts.onRemove ? () => opts.onRemove(item) : null,
      play: !!opts.play
    }));
  }
  container.appendChild(frag);
  if (prewarm.length && S.prefs.preloadCovers !== false && API.prewarmCovers) {
    API.prewarmCovers(prewarm).catch(() => {});
  }
}

// ---------------------------------------------------------------- 首页

function homeMode() {
  return ['aggregate', 'douban', 'config'].includes(S.prefs.homeMode) ? S.prefs.homeMode : 'aggregate';
}

function aggregateCardOptions() {
  return {
    play: true,
    badgeOf: item => item.remarks,
    subOf: item => [item.year, item.typeName, item.siteName].filter(Boolean).join(' · '),
    onClick: item => openDetail(item),
    onPlay: item => quickPlay(item),
    onCast: item => openDeviceDialog(cardCastTarget(item))
  };
}

function bindAutoLoadMore(wrapId, btnId) {
  const wrap = document.getElementById(wrapId);
  const btn = document.getElementById(btnId);
  const mainEl = document.querySelector('main');
  if (!wrap || !btn || !mainEl) return;
  // 每次最多自动续载 5 页；滚完 5 页到底后再向下滚轮或点击按钮才继续下一批 5 页，严禁无上限狂刷
  let autoBatch = 0;
  let lastKickAt = 0;
  const distToBottom = () => mainEl.scrollHeight - mainEl.scrollTop - mainEl.clientHeight;
  const isVisible = () => !wrap.classList.contains('hidden') && wrap.offsetParent !== null;
  const kick = () => {
    if (Date.now() - lastKickAt < 450) return false;
    if (!isVisible() || btn.disabled) return false;
    lastKickAt = Date.now();
    btn.dataset.autoKick = '1';
    btn.click();
    return true;
  };
  btn.addEventListener('click', () => {
    if (btn.dataset.autoKick === '1') {
      delete btn.dataset.autoKick;
    } else {
      autoBatch = 0;
    }
  });
  mainEl.addEventListener('scroll', () => {
    if (mainEl.scrollTop <= 40 || !isVisible() || btn.disabled) return;
    if (distToBottom() < 260 && autoBatch < 5) {
      if (kick()) autoBatch++;
    }
  }, { passive: true });
  mainEl.addEventListener('wheel', e => {
    if (e.deltaY <= 0 || !isVisible() || btn.disabled) return;
    if (autoBatch >= 5 && distToBottom() < 140) {
      autoBatch = 0;
      if (kick()) autoBatch = 1;
    }
  }, { passive: true });
}

function renderAggregateCards() {
  const grid = $('#aggregate-grid');
  renderGrid(grid, S.aggregateItems, aggregateCardOptions());
  if (!S.aggregateItems.length) {
    grid.innerHTML = '<div class="empty" style="grid-column:1/-1"><p>该分类下暂时没有带封面的影片</p></div>';
  }
  $('#aggregate-more-wrap').classList.toggle('hidden', !S.aggregateHasMore && (S.aggregatePage || 1) <= 1);
  const aggPrev = $('#aggregate-prev');
  if (aggPrev) aggPrev.classList.toggle('hidden', (S.aggregatePage || 1) <= 1);
  updateNavBackBtn();
}

function renderAggregateChips() {
  const box = $('#aggregate-chips');
  box.innerHTML = '';
  // 二级分类（parent=电视剧）只在选中「电视剧」或其子类时显示
  const activeCls = S.aggregateClasses.find(x => x.typeId === S.aggregateTid);
  const showSubs = !!activeCls && (activeCls.typeName === '电视剧' || activeCls.parent === '电视剧');
  for (const c of S.aggregateClasses) {
    if (c.parent && !showSubs) continue;
    const button = document.createElement('button');
    button.className = 'chip' + (c.parent ? ' sub' : '') + (c.typeId === S.aggregateTid ? ' active' : '');
    button.textContent = c.typeName;
    button.dataset.tid = c.typeId;
    button.addEventListener('click', () => {
      if (S.aggregateTid === c.typeId && S.aggregateItems.length) return;
      const cached = S.aggregateCategoryCache[c.typeId];
      if (cached && cached.items && cached.items.length) {
        // 已加载过的分类：立即恢复列表与分页位置，不发请求、不闪加载态
        S.aggregateToken++;
        S.doubanToken++;
        S.aggregateLoading = false;
        S.aggregateTid = c.typeId;
        S.aggregateItems = cached.items;
        S.aggregatePage = cached.page || 1;
        S.aggregateHasMore = !!cached.hasMore;
        $('#aggregate-more').disabled = false;
        renderAggregateChips();
        renderAggregateCards();
        return;
      }
      loadAggregateCategory(c.typeId, 1, false);
    });
    box.appendChild(button);
  }
}

function cacheAggregateCategory(tid, items, page, hasMore) {
  if (!tid || !Array.isArray(items) || !items.length) return;
  S.aggregateCategoryCache[tid] = { items: items.slice(), page: page || 1, hasMore: !!hasMore };
}

function clearAggregateCategoryCache() {
  S.aggregateCategoryCache = Object.create(null);
}

async function loadAggregateHome() {
  const token = ++S.aggregateToken;
  const catalogToken = ++S.aggregateCatalogToken;
  S.aggregateEmptyTids = new Set();
  S.doubanToken++;
  S.doubanLoading = false;
  S.aggregateLoading = true;
  $('#latest-section').classList.add('hidden');
  $('#category-section').classList.add('hidden');
  $('#aggregate-section').classList.add('hidden');
  $('#douban-section').classList.add('hidden');
  const loadingBox = $('#home-loading');
  if (!loadingBox.querySelector('#home-loading-text')) {
    loadingBox.innerHTML = '<div class="spinner"></div><p id="home-loading-text">正在加载聚合目录…</p>';
  }
  loadingBox.classList.remove('hidden');
  $('#home-loading-text').textContent = '正在优先加载首批影片…';

  const fullPromise = API.aggregateHome().then(value => ({ value }), error => ({ error }));
  const apply = (r, quick) => {
    if (!r || !r.ok) throw new Error((r && r.error) || '聚合目录加载失败');
    for (const tid of Array.isArray(r.emptyIds) ? r.emptyIds : []) S.aggregateEmptyTids.add(tid);
    S.aggregateClasses = (Array.isArray(r.classes) ? r.classes : []).filter(c => !S.aggregateEmptyTids.has(c.typeId));
    const selectedExists = S.aggregateClasses.some(c => c.typeId === r.tid);
    S.aggregateTid = (selectedExists && r.tid) || (S.aggregateClasses[0] && S.aggregateClasses[0].typeId) || '';
    S.aggregatePage = 1;
    S.aggregateItems = Array.isArray(r.list) ? r.list : [];
    S.aggregateHasMore = S.aggregateItems.length > 0;
    cacheAggregateCategory(S.aggregateTid, S.aggregateItems, 1, S.aggregateHasMore);
    $('#aggregate-source').textContent = quick
      ? '首批 ' + S.aggregateClasses.length + ' 个分类 · 正在后台补全…'
      : S.aggregateClasses.length + ' 个分类 · 全部配置源';
    renderAggregateChips();
    renderAggregateCards();
    loadingBox.classList.add('hidden');
    $('#aggregate-section').classList.remove('hidden');
  };

  let displayed = false;
  try {
    const r = await API.aggregateQuickHome();
    if (token !== S.aggregateToken) return;
    apply(r, true);
    displayed = true;
  } catch (_) {}

  if (!displayed && token === S.aggregateToken) {
    // 首屏没凑够时等完整目录：并发扫描已提速，通常几秒内完成
    const outcome = await fullPromise;
    if (token !== S.aggregateToken) return;
    try {
      if (outcome.error) throw outcome.error;
      apply(outcome.value, false);
      S.aggregateLoading = false;
    } catch (_) {
      S.aggregateLoading = false;
      toast('聚合源不足，已切换单源首页');
      return loadHome(null, true);
    }
    if (!S.aggregateItems.length && S.aggregateTid) loadAggregateCategory(S.aggregateTid, 1, false);
    return;
  }
  if (token === S.aggregateToken) S.aggregateLoading = false;
  if (displayed && !S.aggregateItems.length && !S.aggregateLoading && S.aggregateTid) {
    loadAggregateCategory(S.aggregateTid, 1, false);
  }
  if (!displayed) return;

  // 完整目录在后台补全，只更新分类栏，不清空首屏或打断当前分类。
  const outcome = await fullPromise;
  if (catalogToken !== S.aggregateCatalogToken) return;
  if (outcome.error || !outcome.value || !outcome.value.ok) {
    $('#aggregate-source').textContent = '首批 ' + S.aggregateClasses.length + ' 个分类 · 完整分类稍后重试';
    return;
  }
  for (const tid of Array.isArray(outcome.value.emptyIds) ? outcome.value.emptyIds : []) S.aggregateEmptyTids.add(tid);
  const classes = (Array.isArray(outcome.value.classes) ? outcome.value.classes : []).filter(c => !S.aggregateEmptyTids.has(c.typeId));
  if (!classes.length) {
    S.aggregateClasses = [];
    S.aggregateTid = '';
    S.aggregateItems = [];
    S.aggregateHasMore = false;
    $('#aggregate-source').textContent = '0 个分类 · 暂无非空内容';
    renderAggregateChips();
    renderAggregateCards();
    return;
  }
  const selectedExists = classes.some(c => c.typeId === S.aggregateTid);
  S.aggregateClasses = classes;
  $('#aggregate-source').textContent = classes.length + ' 个分类 · 全部配置源';
  if (!selectedExists) {
    const fullTidExists = classes.some(c => c.typeId === outcome.value.tid);
    S.aggregateTid = (fullTidExists && outcome.value.tid) || (classes[0] && classes[0].typeId) || '';
    S.aggregateItems = [];
  }
  renderAggregateChips();
  if (!selectedExists || !S.aggregateItems.length) {
    renderAggregateCards();
  }
  if (!S.aggregateItems.length && !S.aggregateLoading && S.aggregateTid) {
    const fullList = outcome.value.tid === S.aggregateTid && Array.isArray(outcome.value.list) ? outcome.value.list : [];
    if (fullList.length) {
      S.aggregateItems = fullList;
      S.aggregatePage = 1;
      S.aggregateHasMore = true;
      cacheAggregateCategory(S.aggregateTid, S.aggregateItems, 1, true);
      renderAggregateCards();
    } else {
      loadAggregateCategory(S.aggregateTid, 1, false);
    }
  }
}

function isBaseAggregateTid(tid) {
  const cls = (S.aggregateClasses || []).find(c => c.typeId === tid);
  return !!cls && /^(电影|电视剧)$/.test(cls.typeName);
}

const aggregateRetryOnce = new Set();

async function loadAggregateCategory(tid, page, append) {  if (S.aggregateLoading || !tid) return;
  const token = ++S.aggregateToken;
  S.doubanToken++;
  S.aggregateLoading = true;
  S.aggregateHasMore = false;
  // 加载更多时保留到底部提示，显示转圈，避免用户误以为已经到底
  setAggregateMoreLoading(append);
  if (!append) $('#aggregate-more-wrap').classList.add('hidden');
  $('#aggregate-more').disabled = true;
  if (!append) {
    S.aggregateTid = tid;
    S.aggregateItems = [];
    renderAggregateChips();
    $('#aggregate-grid').innerHTML = '<div class="loading-block" style="grid-column:1/-1"><div class="spinner"></div><p>正在聚合该分类的封面影片…</p></div>';
  }
  try {
    const r = await API.aggregateList({ tid, page });
    if (token !== S.aggregateToken) return;
    if (!r || !r.ok) throw new Error((r && r.error) || '聚合分类加载失败');
    const list = Array.isArray(r.list) ? r.list : [];
    if (!append && !list.length) {
      // 与 mac 一致：分类暂时没内容也保留芯片，不删除、不隐藏，避免点一下就消失
      delete S.aggregateCategoryCache[tid];
      S.aggregateItems = [];
      S.aggregateHasMore = false;
      const retrying = !aggregateRetryOnce.has(tid);
      $('#aggregate-grid').innerHTML = `<div class="empty" style="grid-column:1/-1"><p>${retrying ? '该分类暂时没有可用封面，正在自动重试…' : '该分类暂时没有可用封面，稍后可再点一次'}</p></div>`;
      if (retrying) {
        aggregateRetryOnce.add(tid);
        setTimeout(() => {
          if (S.page === 'home' && S.aggregateTid === tid && !S.aggregateLoading) loadAggregateCategory(tid, 1, false);
        }, 1800);
      }
      return;
    }
    const curSec = (S.aggregateClasses || []).find(s => s.typeId === tid);
    const hkMode = isHKCategoryName(tid) || isHKCategoryName(curSec && curSec.typeName);
    const cleanList = hkMode ? filterHKCantonese(list) : list;
    let appendedFresh = [];
    if (append) {
      const seenId = new Set(S.aggregateItems.map(item => item.siteKey + '|' + item.vodId));
      const idxByKey = new Map();
      S.aggregateItems.forEach((it, idx) => { const k = aggVideoKey(it); if (k && !idxByKey.has(k)) idxByKey.set(k, idx); });
      const fresh = [];
      for (const item of cleanList) {
        if (seenId.has(item.siteKey + '|' + item.vodId)) continue;
        const key = aggVideoKey(item);
        if (key && idxByKey.has(key)) {
          const prevIdx = idxByKey.get(key);
          if (hkMode && !hasCantonese(S.aggregateItems[prevIdx]) && hasCantonese(item)) {
            S.aggregateItems[prevIdx] = item;
            seenId.add(item.siteKey + '|' + item.vodId);
          }
          continue;
        }
        if (key) idxByKey.set(key, S.aggregateItems.length + fresh.length);
        seenId.add(item.siteKey + '|' + item.vodId);
        fresh.push(item);
      }
      S.aggregateItems = S.aggregateItems.concat(fresh);
      appendedFresh = fresh;
      // 自动加载时若本页没有新增内容就停止，避免同一页反复触发
      S.aggregateHasMore = fresh.length > 0;
    } else {
      // 同一页内也可能出现同名重复（多镜像源）：港剧优先保留粤语版
      const idxByKey = new Map();
      const deduped = [];
      for (const item of cleanList) {
        const key = aggVideoKey(item);
        if (!key) { deduped.push(item); continue; }
        if (idxByKey.has(key)) {
          const prevIdx = idxByKey.get(key);
          if (hkMode && !hasCantonese(deduped[prevIdx]) && hasCantonese(item)) {
            deduped[prevIdx] = item;
          }
          continue;
        }
        idxByKey.set(key, deduped.length);
        deduped.push(item);
      }
      S.aggregateItems = hkMode ? filterHKCantonese(deduped) : deduped;
      S.aggregateHasMore = list.length > 0;
    }
    S.aggregatePage = page;
    cacheAggregateCategory(tid, S.aggregateItems, S.aggregatePage, S.aggregateHasMore);
    if (append) {
      appendGrid($('#aggregate-grid'), appendedFresh, aggregateCardOptions());
      $('#aggregate-more-wrap').classList.toggle('hidden', !S.aggregateHasMore && (S.aggregatePage || 1) <= 1);
      const aggPrev = $('#aggregate-prev');
      if (aggPrev) aggPrev.classList.toggle('hidden', (S.aggregatePage || 1) <= 1);
      updateNavBackBtn();
    } else {
      renderAggregateCards();
    }
    if (append && list.length) toast('已加载第 ' + page + ' 页');
  } catch (e) {
    if (token === S.aggregateToken) {
      if (append) toast('聚合分类加载失败：' + e.message);
      else $('#aggregate-grid').innerHTML = `<div class="empty" style="grid-column:1/-1"><p>${escapeHtml(e.message)}</p></div>`;
    }
  } finally {
    if (token === S.aggregateToken) {
      S.aggregateLoading = false;
      setAggregateMoreLoading(false);
      $('#aggregate-more').disabled = false;
      $('#aggregate-more-wrap').classList.toggle('hidden', !S.aggregateHasMore && (S.aggregatePage || 1) <= 1);
  const aggPrev = $('#aggregate-prev');
  if (aggPrev) aggPrev.classList.toggle('hidden', (S.aggregatePage || 1) <= 1);
  updateNavBackBtn();
    }
  }
}

/** 聚合分类底部「正在加载更多…」转圈提示（与 mac 端一致） */
function setAggregateMoreLoading(loading) {
  const wrap = $('#aggregate-more-wrap');
  const spin = $('#aggregate-more-loading');
  if (!wrap || !spin) return;
  spin.classList.toggle('hidden', !loading);
  if (loading) wrap.classList.remove('hidden');
}

const DOUBAN_NOT_FOUND_TEXT = '未找到与片名、年份和类型匹配的播放源';

function doubanScore(raw) {
  const value = Number(raw);
  return Number.isFinite(value) && value > 0 ? value.toFixed(1) : (raw || '');
}

function doubanCardOptions() {
  return {
    play: true,
    badgeGold: true,
    badgeOf: item => doubanScore(item.remarks),
    subOf: item => [item.year, item.typeName].filter(Boolean).join(' · '),
    onClick: item => openDoubanDetail(item),
    onPlay: item => quickPlayDouban(item),
    onCast: item => castDouban(item)
  };
}

function renderDoubanCards() {
  const grid = $('#douban-grid');
  renderGrid(grid, S.doubanItems, doubanCardOptions());
  if (!S.doubanItems.length) {
    grid.innerHTML = '<div class="empty" style="grid-column:1/-1"><p>该分类下暂时没有豆瓣条目</p></div>';
  }
  $('#douban-more-wrap').classList.toggle('hidden', !S.doubanHasMore && (S.doubanPage || 1) <= 1);
  const dbPrev = $('#douban-prev');
  if (dbPrev) dbPrev.classList.toggle('hidden', (S.doubanPage || 1) <= 1);
  updateNavBackBtn();
}

function renderDoubanChips(classes) {
  const box = $('#douban-chips');
  box.innerHTML = '';
  for (const c of classes || []) {
    if (!c || !c.typeId || !c.typeName) continue;
    const button = document.createElement('button');
    button.className = 'chip' + (c.typeId === S.doubanTid ? ' active' : '');
    button.textContent = c.typeName;
    button.dataset.tid = c.typeId;
    button.addEventListener('click', () => {
      if (S.doubanTid === c.typeId && S.doubanItems.length) return;
      loadDoubanCategory(c.typeId, 1, false);
    });
    box.appendChild(button);
  }
}

async function loadDoubanHome() {
  const token = ++S.doubanToken;
  S.aggregateToken++;
  S.aggregateCatalogToken++;
  S.aggregateLoading = false;
  S.doubanLoading = true;
  $('#latest-section').classList.add('hidden');
  $('#category-section').classList.add('hidden');
  $('#aggregate-section').classList.add('hidden');
  $('#douban-section').classList.add('hidden');
  const loadingBox = $('#home-loading');
  if (!loadingBox.querySelector('#home-loading-text')) {
    loadingBox.innerHTML = '<div class="spinner"></div><p id="home-loading-text">正在加载豆瓣目录…</p>';
  }
  loadingBox.classList.remove('hidden');
  $('#home-loading-text').textContent = '正在加载豆瓣目录…';
  try {
    const r = await API.doubanHome();
    if (token !== S.doubanToken) return;
    if (!r || !r.ok) throw new Error((r && r.error) || '豆瓣目录加载失败');
    S.doubanTid = 'movie';
    S.doubanPage = 1;
    S.doubanItems = Array.isArray(r.list) ? r.list : [];
    S.doubanHasMore = !r.fallback && S.doubanItems.length > 0;
    $('#douban-source').textContent = r.fallback ? '内置真实目录 · 在线不可用' : '在线目录';
    renderDoubanChips(r.classes || []);
    renderDoubanCards();
    loadingBox.classList.add('hidden');
    $('#douban-section').classList.remove('hidden');
  } catch (e) {
    if (token === S.doubanToken) showHomeError('豆瓣目录加载失败：' + e.message);
  } finally {
    if (token === S.doubanToken) S.doubanLoading = false;
  }
}

async function loadDoubanCategory(tid, page, append) {
  if (S.doubanLoading) return;
  const token = ++S.doubanToken;
  S.doubanLoading = true;
  S.doubanHasMore = false;
  $('#douban-more-wrap').classList.add('hidden');
  $('#douban-more').disabled = true;
  if (!append) {
    S.doubanTid = tid;
    S.doubanItems = [];
    document.querySelectorAll('#douban-chips .chip').forEach(chip => chip.classList.toggle('active', chip.dataset.tid === tid));
    $('#douban-grid').innerHTML = '<div class="loading-block" style="grid-column:1/-1"><div class="spinner"></div><p>正在加载豆瓣目录…</p></div>';
  }
  try {
    const r = await API.doubanList({ tid, page });
    if (token !== S.doubanToken) return;
    if (!r || !r.ok) throw new Error((r && r.error) || '豆瓣目录加载失败');
    const list = Array.isArray(r.list) ? r.list : [];
    if (append) {
      const seen = new Set(S.doubanItems.map(item => item.doubanId));
      S.doubanItems = S.doubanItems.concat(list.filter(item => !seen.has(item.doubanId)));
    } else {
      S.doubanItems = list;
    }
    S.doubanPage = page;
    S.doubanHasMore = !r.fallback && list.length > 0;
    $('#douban-source').textContent = r.fallback ? '内置真实目录 · 在线不可用' : '在线目录';
    renderDoubanCards();
    if (append && list.length) toast('已加载第 ' + page + ' 页');
  } catch (e) {
    if (token === S.doubanToken) {
      if (append) toast('豆瓣目录加载失败：' + e.message);
      else $('#douban-grid').innerHTML = `<div class="empty" style="grid-column:1/-1"><p>${escapeHtml(e.message)}</p></div>`;
    }
  } finally {
    if (token === S.doubanToken) {
      S.doubanLoading = false;
      $('#douban-more').disabled = false;
    }
  }
}

async function runDoubanMatch(video, onMatched) {
  const token = ++S.doubanResolveToken;
  // 预搜索命中时几乎立即返回，只有真的需要搜索才提示等待
  const hintTimer = setTimeout(() => {
    if (token === S.doubanResolveToken) toast('正在按片名、年份和类型匹配播放源…');
  }, 350);
  try {
    const r = await API.doubanResolve({
      video: {
        doubanId: video.doubanId || video.vodId,
        name: video.name,
        year: video.year,
        typeName: video.typeName,
        remarks: video.remarks,
        pic: video.pic,
        content: video.content
      }
    });
    if (token !== S.doubanResolveToken) return;
    if (!r || !r.ok || !r.video || !r.video.siteKey || !r.video.vodId) {
      throw new Error((r && r.error) || DOUBAN_NOT_FOUND_TEXT);
    }
    await onMatched(r);
  } catch (e) {
    if (token === S.doubanResolveToken) toast(e.message || DOUBAN_NOT_FOUND_TEXT, 4000);
  } finally {
    clearTimeout(hintTimer);
  }
}

function openDoubanDetail(video) {
  return runDoubanMatch(video, r => openDetail(r.video, r.sources));
}

function quickPlayDouban(video) {
  return runDoubanMatch(video, r => beginStreamingPlay(r.video, r.sources));
}

function castDouban(video) {
  return runDoubanMatch(video, r => openDeviceDialog(cardCastTarget(r.video)));
}

async function loadHome(forceSiteKey, forceSingle = false) {
  if (!forceSiteKey && !forceSingle && homeMode() === 'aggregate') return loadAggregateHome();
  if (!forceSiteKey && homeMode() === 'douban') return loadDoubanHome();
  S.aggregateToken++;
  S.aggregateCatalogToken++;
  S.aggregateLoading = false;
  $('#aggregate-section').classList.add('hidden');
  $('#douban-section').classList.add('hidden');
  const homeToken = ++S.doubanToken;
  const loadingBox = $('#home-loading');
  if (!loadingBox.querySelector('#home-loading-text')) {
    loadingBox.innerHTML = '<div class="spinner"></div><p id="home-loading-text">正在连接内置源…</p>';
  }
  loadingBox.classList.remove('hidden');
  $('#home-loading-text').textContent = '正在连接内置源…';
  if (!forceSiteKey) {
    $('#latest-section').classList.add('hidden');
    $('#category-section').classList.add('hidden');
  }

  if (!S.sites.length && !(await refreshConfig(false))) {
    if (homeToken !== S.doubanToken) return;
    showHomeError('配置加载失败，请到设置中更换配置源');
    return;
  }
  if (homeToken !== S.doubanToken) return;

  const ordered = [];
  const preferred = S.sites.find(s => s.key === (forceSiteKey || S.prefs.preferredSiteKey));
  if (preferred) ordered.push(preferred);
  for (const s of S.sites) if (s !== preferred) ordered.push(s);
  // 手动选源时把同名镜像站（如 2-非凡 / 3-非凡）一起并发试，坏源不会拖慢切换
  let pool;
  if (forceSiteKey) {
    const chosen = S.sites.find(s => s.key === forceSiteKey);
    const family = chosen ? String(chosen.title || chosen.name || '') : '';
    const mirrors = chosen
      ? S.sites.filter(s => s.key !== chosen.key && String(s.title || s.name || '') === family)
      : [];
    pool = chosen ? [chosen, ...mirrors] : ordered.slice(0, 8);
  } else {
    pool = ordered.slice(0, 8);
  }

  const trySite = async site => {
    try {
      const r = await API.home({ siteKey: site.key });
      if (r && r.ok && r.list && r.list.length) return { site, r };
      return { site, error: (r && r.error) || '没有数据' };
    } catch (e) {
      return { site, error: e.message };
    }
  };

  let hit = null;
  let lastError = '';
  if (pool.length) {
    // 并发竞速：谁先成功用谁，坏源/慢源不会拖住首页和手动换源
    const first = await new Promise(resolve => {
      let left = pool.length;
      let settled = false;
      pool.forEach(site => {
        trySite(site).then(res => {
          left--;
          if (settled) return;
          if (res.r) { settled = true; resolve({ hit: res, error: '' }); }
          else if (left === 0) { settled = true; resolve({ hit: null, error: res.error || '没有数据' }); }
        });
      });
    });
    if (homeToken !== S.doubanToken) return;
    hit = first.hit;
    lastError = first.error;
    if (hit && forceSiteKey && hit.site.key !== forceSiteKey) {
      toast('已自动切换到可用镜像：' + (hit.site.title || hit.site.name));
    }
  }

  if (hit) {
    const { site, r } = hit;
    S.latestSiteKey = site.key;
    S.latestClasses = r.classes || [];
    S.currentTid = '';
    S.currentPage = 1;
    $('#latest-site').textContent = site.title + ' · ' + (r.source || '');
    renderGrid($('#latest-grid'), r.list.slice(0, 18), {
      onClick: v => openDetail(v),
      onPlay: v => quickPlay(v),
      onCast: v => openDeviceDialog(cardCastTarget(v)),
      play: true,
      badgeOf: v => v.remarks,
      subOf: v => [v.year, v.typeName].filter(Boolean).join(' · ')
    });
    renderSiteChips();
    renderCategories(r.classes || []);
    $('#latest-section').classList.remove('hidden');
    $('#category-section').classList.remove('hidden');
    $('#home-loading').classList.add('hidden');
    savePrefs({ preferredSiteKey: site.key });
    return;
  }
  if (forceSiteKey) {
    // 单个站点打不开时保留当前首页，只提示，不清空
    $('#home-loading').classList.add('hidden');
    if (S.latestSiteKey) {
      $('#latest-section').classList.remove('hidden');
      $('#category-section').classList.remove('hidden');
      renderSiteChips();
    }
    toast('该站点暂时打不开：' + (lastError || '没有数据'));
    return;
  }
  showHomeError('首页加载失败：' + (lastError || '没有可用站点') + '，可到设置中更换配置');
}

function showHomeError(msg) {
  $('#home-loading').classList.remove('hidden');
  $('#home-loading').innerHTML = `<div class="empty"><div class="empty-icon">!</div><p>${escapeHtml(msg)}</p><button class="btn ghost" id="home-retry">重试</button></div>`;
  const retry = $('#home-retry');
  if (retry) retry.addEventListener('click', async () => {
    $('#home-loading').innerHTML = '<div class="spinner"></div><p id="home-loading-text">正在连接内置源…</p>';
    await loadHome();
  });
}

function siteTitle(site) {
  return String((site && (site.title || site.name)) || '');
}

function renderSiteChips() {
  const box = $('#site-chips');
  if (!box) return;
  box.innerHTML = '';
  // 同名站点（非凡 / 量子等有多个镜像）只显示一个芯片，点它会自动挑可用的镜像
  const activeTitle = (() => {
    const cur = S.sites.find(s => s.key === S.latestSiteKey);
    return siteTitle(cur);
  })();
  const seen = new Set();
  for (const s of S.sites) {
    const title = siteTitle(s);
    if (!title || seen.has(title)) continue;
    seen.add(title);
    const b = document.createElement('button');
    b.className = 'chip' + (title === activeTitle ? ' active' : '');
    b.textContent = title;
    b.title = s.name;
    b.addEventListener('click', () => {
      if (title === activeTitle) return;
      b.blur();
      loadHome(s.key);
    });
    box.appendChild(b);
  }
}

function renderCategories(classes) {
  const box = $('#category-chips');
  box.innerHTML = '';
  // 按 tid 去重，防止站点返回重复分类
  const seen = new Set();
  const unique = [];
  for (const c of classes || []) {
    if (!c || !c.typeId || !c.typeName) continue;
    if (seen.has(c.typeId)) continue;
    seen.add(c.typeId);
    unique.push(c);
  }

  // 兜底：如果没有"粤语 / 港产 / 港台"类，追加一个粤语影视 chip（触发全站聚合搜索）
  const hasHK = unique.some(c => /粤语|港产|港台|TVB|香港/i.test(c.typeName));
  if (!hasHK) {
    unique.push({ typeId: '__hk', typeName: '粤语影视' });
  }

  unique.forEach((c, idx) => {
    const b = document.createElement('button');
    b.className = 'chip';
    b.textContent = c.typeName;
    b.dataset.tid = c.typeId;
    b.addEventListener('click', () => {
      [...box.children].forEach(x => x.classList.remove('active'));
      b.classList.add('active');
      // 先清空旧 grid 再加载，避免旧内容残留
      const grid = $('#category-grid');
      if (grid) grid.innerHTML = '';
      if (c.typeId === '__hk') {
        loadHKCategory();
      } else {
        loadCategory(c.typeId, 1, false);
      }
    });
    box.appendChild(b);
    // 站点有分类时，默认加载第一个（用户截图 chips 存在但 grid 空的兜底）
    if (idx === 0) b.click();
  });
}

async function loadHKCategory() {
  // 模拟全站聚合搜索「港产剧」—— 走 searchAll 把结果渲染到 category-grid
  if (!S.latestSiteKey) return;
  const grid = $('#category-grid');
  if (!grid) return;
  grid.innerHTML = '<div class="loading-block" style="grid-column:1/-1"><div class="spinner"></div><p>正在聚合全网港产剧 / 粤语影视…</p></div>';
  const r = await API.searchAll('港产剧');
  if (!r.ok) {
    grid.innerHTML = `<div class="empty" style="grid-column:1/-1"><p>${escapeHtml(r.error || '聚合搜索失败')}</p></div>`;
    return;
  }
  const items = filterHKCantonese(r.items || []).slice(0, 60);
  if (!items.length) {
    grid.innerHTML = '<div class="empty" style="grid-column:1/-1"><p>聚合结果里没找到港产剧，试试搜索「香港」或「TVB」</p></div>';
    return;
  }
  const frag = document.createElement('div');
  frag.style.display = 'contents';
  for (const v of items) {
    frag.appendChild(makeCard(v, {
      onClick: () => openDetail(v),
      onPlay: () => quickPlay(v),
      onCast: () => openDeviceDialog(cardCastTarget(v)),
      play: true,
      badge: (v.sources && v.sources.length ? v.sources.length + ' 源' : '') + (v.remarks ? ' · ' + v.remarks : ''),
      sub: [v.year, v.typeName].filter(Boolean).join(' · ')
    }));
  }
  grid.innerHTML = '';
  grid.appendChild(frag);
}

async function loadCategory(tid, page, append) {
  if (!S.latestSiteKey) return;
  S.currentTid = tid;
  S.currentPage = page;
  if (!append) {
    $('#category-grid').innerHTML = '<div class="loading-block" style="grid-column:1/-1"><div class="spinner"></div><p>正在加载分类…</p></div>';
    $('#category-more-wrap').classList.add('hidden');
  }
  let r;
  try {
    r = await API.list({ siteKey: S.latestSiteKey, tid, page });
  } catch (e) {
    if (!append) $('#category-grid').innerHTML = `<div class="empty" style="grid-column:1/-1"><p>请求异常：${escapeHtml(String(e && e.message || e))}</p></div>`;
    return;
  }
  if (!r || !r.ok) {
    const err = (r && r.error) || '加载失败';
    if (!append) $('#category-grid').innerHTML = `<div class="empty" style="grid-column:1/-1"><p>${escapeHtml(err)}</p></div>`;
    return;
  }
  const raw = Array.isArray(r.list) ? r.list : [];
  const activeChip = $('#category-chips .chip.active');
  const hkCat = isHKCategoryName(activeChip && activeChip.textContent);
  const baseItems = raw.filter(v => v && typeof v === 'object');
  const items = hkCat ? filterHKCantonese(baseItems) : baseItems;
  if (!append) $('#category-grid').innerHTML = '';
  if (!items.length && !append) {
    $('#category-grid').innerHTML = '<div class="empty" style="grid-column:1/-1"><p>该分类下暂时没有影片</p></div>';
    return;
  }
  const frag = document.createElement('div');
  frag.style.display = 'contents';
  for (const v of items) {
    try {
      frag.appendChild(makeCard(v, {
        onClick: () => openDetail(v),
        onPlay: () => quickPlay(v),
        onCast: () => openDeviceDialog(cardCastTarget(v)),
        play: true,
        badge: v.remarks,
        sub: [v.year, v.typeName].filter(Boolean).join(' · ')
      }));
    } catch (e) {
      // 单张卡片渲染失败不影响整个 grid
      console.error('[loadCategory] makeCard failed', e, v && v.name);
    }
  }
  $('#category-grid').appendChild(frag);
  const catPrev = $('#category-prev');
  if (catPrev) catPrev.classList.toggle('hidden', (S.currentPage || 1) <= 1);
  if (items.length || (S.currentPage || 1) > 1) $('#category-more-wrap').classList.remove('hidden');
  updateNavBackBtn();
  if (append) toast('已加载第 ' + page + ' 页');
}

function dedupeHistory(list) {
  // 同一部剧来自不同线路/源时只保留最近一条，避免继续观看重复占位
  const map = new Map();
  for (const h of list || []) {
    if (!h) continue;
    const key = historyIdFor(h.name || (h.video && h.video.name)) || h.id || '';
    if (!key) continue;
    const prev = map.get(key);
    if (!prev || (Number(h.updatedAt) || 0) > (Number(prev.updatedAt) || 0)) map.set(key, h);
  }
  return Array.from(map.values()).sort((a, b) => (Number(b.updatedAt) || 0) - (Number(a.updatedAt) || 0));
}

function renderContinue() {
  const box = $('#continue-row');
  const list = dedupeHistory(S.history);
  if (!list.length) {
    $('#continue-section').classList.add('hidden');
    return;
  }
  box.innerHTML = '';
  for (const h of list) {
    const pct = h.duration ? (h.position / h.duration) * 100 : 0;
    box.appendChild(makeCard({
      name: h.name, pic: h.pic
    }, {
      sub: h.epName || '继续观看',
      badge: fmtTime(h.position),
      progress: pct,
      play: true,
      onClick: () => resumeHistory(h),
      onCast: () => openDeviceDialog(cardCastTarget(h.video || { name: h.name, pic: h.pic }, h)),
      onRemove: () => {
        S.history = S.history.filter(x => x.id !== h.id);
        API.setState({ history: S.history });
        renderContinue();
        toast('已从观看历史移除');
      }
    }));
  }
  $('#continue-count').textContent = list.length + ' 条记录';
  $('#continue-section').classList.remove('hidden');
}

// ---------------------------------------------------------------- 搜索

let searchProgressHandler = null;
let searchRenderTimer = null;

function renderSearchGrid(container, items) {
  const existing = new Map();
  for (const el of container.querySelectorAll('.card[data-item-id]')) {
    existing.set(el.dataset.itemId, el);
  }
  const opts = searchCardOptions();
  const frag = document.createDocumentFragment();
  for (const item of items) {
    const id = item && item.id ? String(item.id) : '';
    const pic = item.pic || '';
    const card = id ? existing.get(id) : null;
    const title = item.name || '';
    const sub = opts.subOf(item);
    const badge = opts.badgeOf(item);
    if (card && card._pic === pic) {
      card._item = item;
      card._opts = {
        onClick: it => opts.onClick(it),
        onPlay: it => opts.onPlay(it),
        onCast: it => opts.onCast(it)
      };
      const badgeEl = card.querySelector('.badge');
      if (badgeEl) badgeEl.textContent = badge;
      const strongEl = card.querySelector('.caption strong');
      if (strongEl) { strongEl.textContent = title; strongEl.title = title; }
      const subEl = card.querySelector('.caption span');
      if (subEl) { subEl.textContent = sub; subEl.title = sub; }
      frag.appendChild(card);
    } else {
      frag.appendChild(makeCard(item, {
        title,
        sub,
        badge,
        onClick: it => opts.onClick(it),
        onPlay: it => opts.onPlay(it),
        onCast: it => opts.onCast(it)
      }));
    }
  }
  container.replaceChildren(frag);
}

function onSearchProgress(data) {
  if (S.searchToken === 0 || S.page !== 'home') return;
  if (!S.searchKeyword) return;
  const p = data || {};
  $('#search-progress').textContent =
    '已搜索 ' + (p.done || 0) + '/' + (p.total || 0) + ' 个站点' + (p.found ? ' · ' + p.found + ' 个结果' : '');
  if (p.items && p.items.length) {
    S.searchItems = p.items;
    if (!searchRenderTimer) {
      const token = S.searchToken;
      searchRenderTimer = setTimeout(() => {
        searchRenderTimer = null;
        if (token !== S.searchToken || S.page !== 'home' || !S.searchKeyword) return;
        renderSearchGrid($('#search-grid'), S.searchItems);
      }, 220);
    }
  }
}

function searchCardOptions() {
  return {
    badgeOf: item => (item.sources ? item.sources.length + ' 源' : ''),
    subOf: item => [item.year, item.typeName].filter(Boolean).join(' · ') || (item.sources ? item.sources.length + ' 个可用源' : ''),
    onClick: item => openDetail(item, item.sources),
    onPlay: item => quickPlay(item, item.sources),
    onCast: item => openDeviceDialog(cardCastTarget(item))
  };
}

async function doSearch(keyword, opts = {}) {
  const kw = String(keyword || '').trim();
  if (!kw) return;
  S.searchToken++;
  if (searchRenderTimer) { clearTimeout(searchRenderTimer); searchRenderTimer = null; }
  const token = S.searchToken;
  S.searchKeyword = kw;
  S.page = 'home';
  switchPage('home');
  $('#continue-section').classList.add('hidden');
  $('#latest-section').classList.add('hidden');
  $('#category-section').classList.add('hidden');
  $('#aggregate-section').classList.add('hidden');
  $('#douban-section').classList.add('hidden');
  S.doubanToken++;
  S.doubanResolveToken++;
  S.aggregateToken++;
  S.aggregateCatalogToken++;
  S.aggregateLoading = false;
  $('#search-section').classList.remove('hidden');
  if ($('#vod-search-wrap')) $('#vod-search-wrap').classList.remove('hidden');
  if (!opts.keepMagnet && $('#magnet-search-wrap')) $('#magnet-search-wrap').classList.add('hidden');
  $('#home-loading').classList.add('hidden');
  $('#search-title').textContent = '在线点播「' + kw + '」';
  $('#search-progress').textContent = '正在搜索…';
  $('#search-grid').innerHTML = '<div class="loading-block" style="grid-column:1/-1"><div class="spinner"></div><p>正在并发搜索全部站点…</p></div>';
  $('#search-empty').classList.add('hidden');
  S.searchItems = [];
  const r = await API.searchAll(kw);
  if (token !== S.searchToken) return;
  if (searchRenderTimer) { clearTimeout(searchRenderTimer); searchRenderTimer = null; }
  if (!r.ok) {
    $('#search-grid').innerHTML = '';
    $('#search-progress').textContent = '搜索失败';
    toast(r.error || '搜索失败');
    return;
  }
  S.searchItems = r.items || [];
  renderSearchGrid($('#search-grid'), S.searchItems);
  $('#search-progress').textContent = '共 ' + S.searchItems.length + ' 部结果';
  if (!S.searchItems.length) $('#search-empty').classList.remove('hidden');
}

function clearSearch() {
  S.searchToken++;
  activeMagnetSearchToken++;
  // 通知主进程作废在跑的搜索，后续批次直接停止，不再推送结果
  if (API.searchCancel) API.searchCancel();
  S.searchKeyword = '';
  S.searchItems = [];
  S.magnetMediaInfo = null;
  $('#search-input').value = '';
  $('#search-clear').classList.add('hidden');
  $('#search-section').classList.add('hidden');
  $('#search-empty').classList.add('hidden');
  if ($('#vod-search-wrap')) $('#vod-search-wrap').classList.remove('hidden');
  if ($('#magnet-search-wrap')) $('#magnet-search-wrap').classList.add('hidden');
  if ($('#magnet-hero')) { $('#magnet-hero').classList.add('hidden'); $('#magnet-hero').innerHTML = ''; }
  if ($('#magnet-list')) $('#magnet-list').innerHTML = '';
  if ($('#magnet-empty')) $('#magnet-empty').classList.add('hidden');
  // 恢复首页区块
  if (homeMode() === 'aggregate') {
    loadAggregateHome();
  } else if (homeMode() === 'douban') {
    loadDoubanHome();
  } else if (S.latestSiteKey) {
    $('#latest-section').classList.remove('hidden');
    $('#category-section').classList.remove('hidden');
  } else {
    loadHome();
  }
  renderContinue();
}

// ---------------------------------------------------------------- 详情

// 封面播放按钮 / 其它设备投屏共用：跳过详情页，原源线路先起播，其余源后台继续聚合
// opts.pick(lines) 可指定起播线路与集数；opts.startAt 为起播秒数
async function beginStreamingPlay(video, sources, opts = {}) {
  if (!video) return false;
  const token = ++S.detailToken;
  S.detail = null;
  S.quick = { video, token, started: false, pick: opts.pick || null, startAt: Math.max(0, Number(opts.startAt) || 0) };
  P.video = video;
  P.title = video.name || '正在播放';
  P.lines = [];
  P.lineIndex = 0;
  P.epIndex = 0;
  P.currentRaw = '';
  showPlayer();
  setPlayerStatus('正在获取播放线路…');
  $('#player-title-text').textContent = P.title;
  $('#player-sub').textContent = video.siteName || video.typeName || '';
  $('#player-line-name').textContent = '聚合中';
  const r = await API.aggregate({ video, sources: sources || null, token });
  const q = S.quick;
  if (!q || q.token !== token) return true;
  if (!r || !r.ok || !r.lines || !r.lines.length) {
    if (q.started) return true; // 已经在播当前源，聚合失败不影响观看
    let okFallback = await tryAutoMagnetPlay(P.title);
    if (!okFallback) okFallback = await tryAutoPanFallback(P.title);
    if (!okFallback) {
      setPlayerStatus('没有找到可播放的在线、磁力或网盘片源', false);
      toast('没有找到可播放片源');
    }
    return okFallback;
  }
  if (q.started) {
    applyAggregateLines(r.lines);
    return true;
  }
  P.lines = r.lines;
  renderLineDrawer();
  const sel = opts.pick ? opts.pick(r.lines) : { line: r.lines[0], lineIndex: 0, epIndex: 0 };
  P.lineIndex = sel.lineIndex || 0;
  await playEpisode(sel.line || r.lines[0], sel.epIndex || 0, q.startAt);
  return true;
}

async function quickPlay(video, sources) {
  return beginStreamingPlay(video, sources);
}

// 聚合过程中线路池增量变大时刷新抽屉，已经在播的那条不能被打断
function applyAggregateLines(lines) {
  if (!Array.isArray(lines) || !lines.length) return;
  const cur = P.lines[P.lineIndex];
  const curId = cur && cur.id;
  if (P.lines.length) {
    const idx = curId ? lines.findIndex(l => l.id === curId) : -1;
    if (idx < 0) return; // 找不到当前线路就保持原样，避免播放中断
    P.lines = lines;
    P.lineIndex = idx;
  } else {
    P.lines = lines;
  }
  renderLineDrawer();
}

async function openDetail(video, sources) {
  if (!video) return;
  const token = ++S.detailToken;
  S.quick = null;
  S.detail = {
    video,
    sources: sources || null,
    lines: [],
    lineIndex: 0,
    epIndex: 0,
    loading: true,
    token
  };
  $('#detail').classList.remove('hidden');
  $('#detail-pic').src = video.pic ? coverUrl(video.pic, '', video.name) : '';
  $('#detail-pic').style.display = video.pic ? 'block' : 'none';
  $('#detail-title').textContent = video.name || '';
  $('#detail-meta').textContent = [video.year, video.area, video.typeName, video.remarks].filter(Boolean).join(' · ') || '暂无信息';
  $('#detail-content').textContent = (video.content || '暂无简介').replace(/<[^>]+>/g, '');
  $('#detail-lines').innerHTML = '';
  $('#detail-episodes').innerHTML = '<div class="muted small">正在聚合全部线路，可能需要几秒…</div>';
  $('#detail-line-status').textContent = '聚合中…';
  $('#detail-ep-status').textContent = '';
  $('#detail-play').disabled = true;
  syncFavoriteButton();
  loadDetailActors(video, token);
  loadDetailPhotos(video, token);
  if (S.prefs.preloadDetail !== false && video.name) {
    const cleanKw = String(video.name).replace(/[\[\(（【][^\]\)）】]*[\]\)）】]/g, '').trim();
    if (cleanKw) {
      if (API.panSearch) API.panSearch({ keyword: cleanKw, provider: 'all' }).catch(() => {});
      if (API.magnetSearch) API.magnetSearch({ keyword: cleanKw, enTitle: video.vodEn || video.enName || '', year: video.year || '' }).catch(() => {});
    }
  }

  let r;
  try {
    // 不再用 12 秒竞速打断：partial 会先推当前源线路，后续线路在后台继续补充
    r = await API.aggregate({ video, sources, token });
  } catch (e) {
    r = { ok: false, error: e.message || '线路聚合失败' };
  }
  if (!S.detail || S.detail.video !== video) return;
  S.detail.loading = false;
  if (!r.ok || !r.lines || !r.lines.length) {
    if (S.detail.lines.length) return; // 已有 partial 线路，保留展示
    $('#detail-line-status').textContent = '没有可用播放源';
    $('#detail-episodes').innerHTML = '<div class="muted small">没有可用播放源（可点击上方「网盘」或「磁力/P2P」切换备用资源）</div>';
    toast('没有可用播放源');
    return;
  }
  const prevLine = S.detail.lines[S.detail.lineIndex];
  const prevId = prevLine && prevLine.id;
  S.detail.lines = r.lines;
  const keepIdx = prevId ? r.lines.findIndex(l => l.id === prevId) : -1;
  S.detail.lineIndex = keepIdx >= 0 ? keepIdx : bestLineIndex(r.lines);
  S.detail.epIndex = Math.min(S.detail.epIndex, Math.max(0, (r.lines[S.detail.lineIndex] || { episodes: [] }).episodes.length - 1));
  $('#detail-play').disabled = false;
  renderDetailLines();
  renderDetailEpisodes();
}

// 主进程聚合到新线路就推一次，详情页/直接播放不用等全部聚合完
function onDetailPartial(data) {
  if (!data) return;
  // 封面直接播放：当前源线路一出来就先起播，后续线路只更新抽屉
  const q = S.quick;
  if (!S.detail && q && data.token === q.token && Array.isArray(data.lines) && data.lines.length) {
    if (!q.started) {
      q.started = true;
      P.lines = data.lines;
      const sel = q.pick ? q.pick(data.lines) : { line: data.lines[0], lineIndex: 0, epIndex: 0 };
      P.lineIndex = sel.lineIndex || 0;
      renderLineDrawer();
      playEpisode(sel.line || data.lines[0], sel.epIndex || 0, q.startAt || 0);
    } else {
      applyAggregateLines(data.lines);
    }
    return;
  }
  const d = S.detail;
  if (!d || !d.loading || !data || data.token !== d.token) return;
  if (!Array.isArray(data.lines) || !data.lines.length) return;
  // 增量推送会重新排序，按线路 id 保留用户当前选中的那条
  const cur = d.lines[d.lineIndex];
  const curId = cur && cur.id;
  d.lines = data.lines;
  const idx = curId ? data.lines.findIndex(l => l.id === curId) : -1;
  d.lineIndex = idx >= 0 ? idx : bestLineIndex(data.lines);
  d.epIndex = Math.min(d.epIndex, Math.max(0, (data.lines[d.lineIndex] || { episodes: [] }).episodes.length - 1));
  $('#detail-play').disabled = false;
  renderDetailLines();
  renderDetailEpisodes();
}

function renderDetailLines() {
  const d = S.detail;
  if (!d) return;
  const box = $('#detail-lines');
  box.innerHTML = '';
  d.lines.forEach((line, i) => {
    const b = document.createElement('button');
    b.className = 'chip' + (i === d.lineIndex ? ' active' : '');
    const msText = line.speedMs > 0 ? ` · ${Math.round(line.speedMs)}ms` : '';
    b.title = [line.flag || '', line.speedMs > 0 ? `延迟 ${Math.round(line.speedMs)}ms` : ''].filter(Boolean).join(' · ');
    b.textContent = (line.sourceName || '线路') + ' · ' + (line.episodes.length + '集') + msText;
    b.addEventListener('click', () => {
      d.lineIndex = i;
      d.epIndex = Math.min(d.epIndex, Math.max(0, line.episodes.length - 1));
      renderDetailLines();
      renderDetailEpisodes();
    });
    box.appendChild(b);
  });
  $('#detail-line-status').textContent = d.lines.length + ' 条线路（已按延迟从快到慢排序）';
}

function renderDetailEpisodes() {
  const d = S.detail;
  if (!d) return;
  const line = d.lines[d.lineIndex];
  const box = $('#detail-episodes');
  box.innerHTML = '';
  if (!line || !line.episodes.length) {
    box.innerHTML = '<div class="muted small">该线路没有剧集</div>';
    return;
  }
  line.episodes.forEach((ep, i) => {
    const b = document.createElement('button');
    b.className = 'ep' + (i === d.epIndex ? ' active' : '');
    b.textContent = ep.name;
    b.title = ep.name;
    b.addEventListener('click', () => {
      d.epIndex = i;
      renderDetailEpisodes();
      if (ep.panUrl) {
        openPanShareModal({
          name: ep.name,
          panUrl: ep.panUrl,
          panPwd: ep.panPwd || '',
          panLabel: line.flag || '网盘资源',
          panProvider: ep.panProvider || ''
        });
        return;
      }
      playEpisode(line, i, 0);
    });
    box.appendChild(b);
  });
  $('#detail-ep-status').textContent = line.episodes.length + ' 集 · ' + (line.flag || '');
}

function syncFavoriteButton() {
  const v = S.detail && S.detail.video;
  if (!v) return;
  const key = favoriteKeyOf(v.name);
  const fav = S.favorites.some(f => favoriteKeyOf(f.name) === key || f.id === key);
  $('#detail-fav').textContent = fav ? '已收藏' : '收藏';
  $('#detail-fav').classList.toggle('primary', false);
}

function toggleFavorite() {
  const v = S.detail && S.detail.video;
  if (!v) return;
  const id = favoriteKeyOf(v.name) || v.name;
  const matched = f => favoriteKeyOf(f.name) === id || f.id === id;
  if (S.favorites.some(matched)) {
    // 同一部剧跨线路只保留一个收藏身份，取消时一并移除旧版本可能留下的重复项
    S.favorites = S.favorites.filter(f => !matched(f));
    toast('已取消收藏');
  } else {
    S.favorites.unshift({
      id,
      name: v.name,
      pic: v.pic || '',
      year: v.year || '',
      area: v.area || '',
      typeName: v.typeName || '',
      remarks: v.remarks || '',
      content: v.content || '',
      sources: S.detail.sources || null,
      updatedAt: Date.now()
    });
    toast('已加入收藏');
  }
  API.setState({ favorites: S.favorites });
  syncFavoriteButton();
  if (S.page === 'library') renderLibrary();
}

function closeDetail() {
  $('#detail').classList.add('hidden');
  S.detail = null;
}

// ---------------------------------------------------------------- 播放器

function setPlayerStatus(text, spinner = true) {
  const box = $('#player-status');
  if (!text) { box.classList.add('hidden'); return; }
  box.classList.remove('hidden');
  box.innerHTML = (spinner ? '<div class="spinner"></div>' : '') + `<p>${escapeHtml(text)}</p>`;
}

function destroyHls() {
  if (P.hls) {
    try { P.hls.destroy(); } catch (_) {}
    P.hls = null;
  }
}

function stopWatchdog() {
  if (P.watchdog) { clearInterval(P.watchdog); P.watchdog = null; }
}

function formatCacheBytes(b) {
  const n = Number(b) || 0;
  if (n < 1024) return n + ' B';
  if (n < 1024 * 1024) return (n / 1024).toFixed(1) + ' KB';
  if (n < 1024 * 1024 * 1024) return (n / 1024 / 1024).toFixed(1) + ' MB';
  return (n / 1024 / 1024 / 1024).toFixed(2) + ' GB';
}

function stopCachePoll() {
  if (P.cacheTimer) { clearInterval(P.cacheTimer); P.cacheTimer = null; }
}

function currentCacheTitle() {
  const line = P.lines && P.lines[P.lineIndex];
  const ep = line && line.episodes && line.episodes[P.epIndex];
  const epName = ep && ep.name ? '_' + ep.name : '';
  return (P.title || '四叶草TV影片') + epName;
}

async function refreshSettingsCache() {
  if (!API.cacheInfo) return;
  try {
    const r = await API.cacheInfo();
    if (!r || !r.ok) return;
    if (r.cacheRoot) {
      const rp = $('#settings-cache-root-path'); if (rp) rp.textContent = r.cacheRoot;
      const badge = $('#settings-cache-root-badge');
      if (badge) badge.textContent = r.isCustomCacheDir ? '自定义' : '默认·安装目录';
      const resetBtn = $('#settings-reset-cache-dir');
      if (resetBtn) resetBtn.classList.toggle('hidden', !r.isCustomCacheDir);
    }
    const sum = $('#settings-cache-summary');
    if (sum) sum.textContent = '总计占用 ' + formatCacheBytes(r.totalBytes || 0);
    if (r.mediaCache) {
      const s = $('#settings-cache-media-size'); if (s) s.textContent = formatCacheBytes(r.mediaCache.bytes) + ' · ' + r.mediaCache.files + ' 个文件';
      const p = $('#settings-cache-media-path'); if (p) p.textContent = r.mediaCache.path || '-';
    }
    if (r.p2pCache) {
      const s = $('#settings-cache-p2p-size'); if (s) s.textContent = formatCacheBytes(r.p2pCache.bytes) + ' · ' + r.p2pCache.files + ' 个文件';
      const p = $('#settings-cache-p2p-path'); if (p) p.textContent = r.p2pCache.path || '-';
    }
    if (r.coverCache) {
      const s = $('#settings-cache-cover-size'); if (s) s.textContent = formatCacheBytes(r.coverCache.bytes) + ' · ' + r.coverCache.files + ' 个文件';
      const p = $('#settings-cache-cover-path'); if (p) p.textContent = r.coverCache.path || '-';
    }
  } catch (_) {}
}

async function clearAllVideoCache() {
  if (!API.cacheClear) return;
  try {
    const r = await API.cacheClear();
    if (r && r.ok) {
      coverCache.clear();
      toast('已清除视频缓存，释放 ' + formatCacheBytes(r.freedBytes || 0), 3200);
      refreshSettingsCache();
      if (P.active) updateCacheUI({ status: 'idle', progress: 0, bytes: 0 });
    } else {
      toast((r && r.error) || '清除缓存失败');
    }
  } catch (e) {
    toast('清除缓存失败：' + (e.message || e));
  }
}

function makeThumbFallbackHtml(title, tag, cls = 'magnet-thumb-gen') {
  const ch = escapeHtml((String(title || '影').trim().slice(0, 1)) || '影');
  const t = escapeHtml(String(tag || 'BT').slice(0, 6));
  return `<div class="${cls}"><b>${ch}</b><span>${t}</span></div>`;
}

function renderMagnetHero(info) {
  const hero = $('#magnet-hero');
  if (!hero) return;
  if (!info || (!info.cover && !info.summary && !(info.actors && info.actors.length))) {
    hero.classList.add('hidden');
    hero.innerHTML = '';
    return;
  }
  S.magnetMediaInfo = info;
  const proxiedCover = info.cover ? coverUrl(info.cover, '', info.title || '') : '';
  const posterHtml = proxiedCover
    ? `<div class="magnet-hero-poster"><img src="${escapeHtml(proxiedCover)}" alt="${escapeHtml(info.title || '')}" referrerpolicy="no-referrer" /></div>`
    : '';
  const metaParts = [];
  if (info.enTitle) metaParts.push(escapeHtml(info.enTitle));
  if (info.year) metaParts.push(escapeHtml(info.year));
  if (info.genres && info.genres.length) metaParts.push(escapeHtml(info.genres.slice(0, 3).join(' / ')));
  if (info.directors && info.directors.length) metaParts.push('导演：' + escapeHtml(info.directors.slice(0, 2).join('、')));
  const ratingHtml = info.rating ? `<span class="status-pill completed">评分 ${escapeHtml(String(info.rating))}</span>` : '';
  const actors = Array.isArray(info.actors) ? info.actors.filter(Boolean).slice(0, 8) : [];
  const actorsHtml = actors.length
    ? `<div class="magnet-actors"><span class="muted" style="font-size:12px">主演：</span>${actors.map(a => `<button type="button" class="actor-chip" data-actor="${escapeHtml(a)}">${escapeHtml(a)}</button>`).join('')}</div>`
    : '';
  hero.innerHTML = `${posterHtml}
    <div class="magnet-hero-info">
      <div class="magnet-hero-head">
        <h3>${escapeHtml(info.title || S.searchKeyword || '影视详情')}</h3>
        ${ratingHtml}
      </div>
      ${metaParts.length ? `<div class="magnet-hero-sub">${metaParts.join(' · ')}</div>` : ''}
      ${info.summary ? `<p class="magnet-hero-summary">${escapeHtml(info.summary)}</p>` : ''}
      ${actorsHtml}
    </div>`;
  const heroPosterImg = hero.querySelector('.magnet-hero-poster img');
  if (heroPosterImg) {
    heroPosterImg.addEventListener('error', () => {
      if (heroPosterImg.parentElement) heroPosterImg.parentElement.style.display = 'none';
    });
  }
  hero.querySelectorAll('.actor-chip').forEach(btn => {
    btn.addEventListener('click', () => {
      const actor = btn.dataset.actor || '';
      if (!actor) return;
      const inp = $('#search-input');
      if (inp) inp.value = actor;
      $('#search-clear').classList.remove('hidden');
      runUnifiedSearch(actor);
    });
  });
  hero.classList.remove('hidden');
}

let magnetFilterQuality = 'all';
let magnetSortBy = 'default';

function getFilteredMagnetItems(rawItems) {
  const src = Array.isArray(rawItems) ? rawItems : (S.magnetRawItems || []);
  let arr = src.filter(it => {
    if (magnetFilterQuality === 'all') return true;
    if (magnetFilterQuality === 'seeded') return Number(it.seeders || 0) > 0;
    const q = String(it.quality || it.qualityTag || '').toUpperCase();
    return q === magnetFilterQuality;
  });
  if (magnetSortBy === 'seeders') {
    arr = [...arr].sort((a, b) => Number(b.seeders || 0) - Number(a.seeders || 0));
  } else if (magnetSortBy === 'size_asc') {
    arr = [...arr].sort((a, b) => {
      const sa = Number(a.sizeBytes || 0) || Number.MAX_SAFE_INTEGER;
      const sb = Number(b.sizeBytes || 0) || Number.MAX_SAFE_INTEGER;
      return sa - sb;
    });
  }
  return arr;
}

function renderFilteredMagnetCards(rawItems, mediaInfo) {
  if (Array.isArray(rawItems)) S.magnetRawItems = rawItems;
  const filtered = getFilteredMagnetItems(S.magnetRawItems);
  const empty = $('#magnet-empty');
  if (!filtered.length) {
    const list = $('#magnet-list');
    if (list) list.innerHTML = '';
    if (empty) empty.classList.remove('hidden');
    return;
  }
  if (empty) empty.classList.add('hidden');
  renderMagnetSearchCards(filtered, mediaInfo);
}

function renderMagnetSearchCards(items, mediaInfo) {
  const list = $('#magnet-list');
  if (!list) return;
  const info = mediaInfo || S.magnetMediaInfo || null;
  list.innerHTML = '';
  const frag = document.createDocumentFragment();
  for (const it of items) {
    const el = document.createElement('div');
    el.className = 'magnet-list-item';
    const rawCover = it.cover || info?.cover || '';
    const cover = rawCover ? coverUrl(rawCover, '', it.title || info?.title || '') : '';
    const summary = it.summary || info?.summary || '';
    const qLabel = it.quality || it.qualityTag || '';
    const qTag = qLabel ? `<span class="status-pill downloading">${escapeHtml(qLabel)}</span>` : '';
    const fallbackBox = makeThumbFallbackHtml(info?.title || itemTitleOf(it), qLabel || it.source || 'BT');
    const thumbHtml = cover
      ? `<img class="magnet-list-thumb" src="${escapeHtml(cover)}" alt="" referrerpolicy="no-referrer" />`
      : fallbackBox;
    el.innerHTML = `${thumbHtml}
      <div class="magnet-list-body">
        <div class="magnet-list-title">${qTag} ${escapeHtml(it.title || '')}</div>
        <div class="magnet-meta">
          ${it.size ? `<span>大小 ${escapeHtml(it.size)}</span>` : ''}
          <span>做种 ${Number(it.seeders || 0)}</span>
          <span>来源 ${escapeHtml(it.source || 'P2P')}</span>
        </div>
        ${summary ? `<div class="magnet-list-desc">${escapeHtml(summary)}</div>` : ''}
      </div>
      <div class="magnet-list-actions">
        <button class="btn primary small-btn mag-play-btn" type="button">边下边播</button>
        <button class="btn ghost small-btn mag-dl-btn" type="button">+ 离线</button>
        <button class="btn ghost small-btn mag-copy-btn" type="button">复制</button>
      </div>`;
    const thumbImg = el.querySelector('.magnet-list-thumb');
    if (thumbImg) {
      thumbImg.addEventListener('error', () => {
        thumbImg.outerHTML = fallbackBox;
      });
    }
    el.querySelector('.mag-play-btn').addEventListener('click', e => { e.stopPropagation(); playMagnet(it, it.title); });
    el.querySelector('.mag-dl-btn').addEventListener('click', e => { e.stopPropagation(); addMagnetOffline(it, it.title); });
    el.querySelector('.mag-copy-btn').addEventListener('click', e => { e.stopPropagation(); copyText(it.magnet, '已复制磁力链接'); });
    el.addEventListener('click', () => openMagnetPreview(it));
    frag.appendChild(el);
  }
  list.appendChild(frag);
}

async function renderHotMagnetKeywords(containerSel, onPick) {
  const box = $(containerSel);
  if (!box || !API.magnetHotKeywords) return;
  try {
    const r = await API.magnetHotKeywords();
    if (!r || !r.ok || !Array.isArray(r.items) || !r.items.length) return;
    box.innerHTML = `<span class="magnet-hot-label">${escapeHtml(r.label || '本月热门磁力热搜')}：</span>`;
    for (const it of r.items) {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'hot-chip';
      b.title = it.tag || '';
      b.textContent = it.keyword + (it.tag ? ` · ${it.tag}` : '');
      b.addEventListener('click', () => onPick(it.keyword));
      box.appendChild(b);
    }
    box.classList.remove('hidden');
  } catch (_) {}
}

let activeMagnetSearchToken = 0;

async function doMagnetSearch(keyword, opts = {}) {
  const kw = String(keyword || '').trim();
  const tok = ++activeMagnetSearchToken;
  if (!opts.keepVod) S.searchToken++;
  S.searchKeyword = kw || '热门磁力';
  S.magnetMediaInfo = null;
  S.page = 'home';
  switchPage('home');
  $('#continue-section').classList.add('hidden');
  $('#latest-section').classList.add('hidden');
  $('#category-section').classList.add('hidden');
  $('#aggregate-section').classList.add('hidden');
  $('#douban-section').classList.add('hidden');
  $('#search-section').classList.remove('hidden');
  if (!opts.keepVod && $('#vod-search-wrap')) $('#vod-search-wrap').classList.add('hidden');
  if ($('#magnet-search-wrap')) $('#magnet-search-wrap').classList.remove('hidden');
  $('#home-loading').classList.add('hidden');
  renderHotMagnetKeywords('#magnet-hot-bar', k => {
    const inp = $('#search-input');
    if (inp) inp.value = k;
    $('#search-clear').classList.remove('hidden');
    runUnifiedSearch(k);
  });
  if (!kw) {
    $('#magnet-search-title').textContent = '磁力热搜 · 本月热门推荐';
    $('#magnet-search-progress').textContent = '点击上方本月热门搜索词，或输入片名回车搜索';
    $('#magnet-hero').classList.add('hidden');
    $('#magnet-hero').innerHTML = '';
    $('#magnet-list').innerHTML = '';
    $('#magnet-empty').classList.add('hidden');
    updateNavBackBtn();
    return;
  }
  $('#magnet-search-title').textContent = '磁力种子「' + kw + '」';
  $('#magnet-search-progress').textContent = '正在并发检索 100 个磁力站点…';
  $('#magnet-hero').classList.add('hidden');
  $('#magnet-hero').innerHTML = '';
  $('#magnet-list').innerHTML = '<div class="loading-block"><div class="spinner"></div><p>正在并发检索 100 个磁力站点与影视详情…</p></div>';
  $('#magnet-empty').classList.add('hidden');
  const r = await API.magnetSearch({ keyword: kw });
  if (tok !== activeMagnetSearchToken) return;
  if (!r || !r.ok) {
    $('#magnet-list').innerHTML = '';
    $('#magnet-search-progress').textContent = '磁力搜索失败';
    toast((r && r.error) || '磁力搜索失败');
    return;
  }
  if (r.mediaInfo) renderMagnetHero(r.mediaInfo);
  const items = r.items || [];
  P.magnets = items;
  S.magnetRawItems = items;
  const hints = [];
  if (r.correctedTitle) hints.push(`已纠错「${r.correctedTitle}」`);
  if (r.resolvedTitle) hints.push(`原名「${r.resolvedTitle}」`);
  const hintStr = hints.length ? `（${hints.join(' · ')}）` : '';
  $('#magnet-search-progress').textContent = '共 ' + items.length + ' 条高匹配磁力' + hintStr;
  if (!items.length) { $('#magnet-list').innerHTML = ''; $('#magnet-empty').classList.remove('hidden'); return; }
  renderFilteredMagnetCards(items, r.mediaInfo);
  updateNavBackBtn();
}

function runUnifiedSearch(keyword) {
  const kw = String(keyword || '').trim();
  if (!kw) {
    doMagnetSearch('');
    return;
  }
  const useVod = $('#opt-search-vod') ? $('#opt-search-vod').checked : true;
  const useMag = $('#opt-search-mag') ? $('#opt-search-mag').checked : true;
  if (!useVod && !useMag) {
    toast('请至少勾选「在线」或「磁力」其中一项');
    return;
  }
  if (useVod && useMag) {
    doSearch(kw, { keepMagnet: true });
    doMagnetSearch(kw, { keepVod: true });
  } else if (useVod) {
    doSearch(kw, { keepMagnet: false });
  } else {
    doMagnetSearch(kw, { keepVod: false });
  }
}

async function addMagnetOffline(item, title) {
  if (!item || !item.magnet || !API.magnetAddDownload) { toast('无效的磁力链接'); return; }
  const r = await API.magnetAddDownload({
    magnet: item.magnet,
    title: title || item.title || '磁力离线任务',
    sizeBytes: item.sizeBytes || 0,
    episode: item.episode || ''
  });
  if (r && r.ok) {
    toast(r.alreadyExists ? '该磁力已在离线下载队列中，已恢复下载' : '已添加到「下载」页面，正在后台缓存', 3000);
    if (S.page === 'downloads') refreshDownloadsPage();
  } else {
    toast((r && r.error) || '添加离线缓存失败');
  }
}

async function copyText(txt, okMsg = '已复制') {
  const s = String(txt || '').trim();
  if (!s) return false;
  try {
    if (navigator.clipboard && navigator.clipboard.writeText) {
      await navigator.clipboard.writeText(s);
      if (okMsg) toast(okMsg);
      return true;
    }
  } catch (_) {}
  try {
    const ta = document.createElement('textarea');
    ta.value = s;
    ta.setAttribute('readonly', '');
    ta.style.cssText = 'position:fixed;left:-9999px;top:-9999px;opacity:0;';
    document.body.appendChild(ta);
    ta.select();
    ta.setSelectionRange(0, s.length);
    const ok = document.execCommand('copy');
    document.body.removeChild(ta);
    if (ok) {
      if (okMsg) toast(okMsg);
      return true;
    }
  } catch (_) {}
  return false;
}

function attachP2pFilesLine(item, r) {
  const files = Array.isArray(r && r.files) ? r.files : [];
  if (files.length <= 1) return;
  const eps = files.map(f => ({
    name: (f.name || '').split(/[\\/]/).pop() || `文件 ${f.id}`,
    url: item.magnet,
    magnet: item.magnet,
    fileId: f.id,
    size: f.size || '',
    isP2pFile: true
  }));
  const p2pLine = {
    sourceName: 'P2P合集',
    flag: 'P2P合集',
    isP2P: true,
    episodes: eps
  };
  const baseLines = (P.lines || []).filter(l => l.sourceName !== 'P2P合集');
  baseLines.push(p2pLine);
  P.lines = baseLines;
  P.lineIndex = baseLines.length - 1;
  const curIdx = files.findIndex(f => f.id === r.fileId);
  P.epIndex = curIdx >= 0 ? curIdx : 0;
  renderLineDrawer();
  renderEpisodeDrawer(p2pLine);
}

async function playMagnet(item, title) {
  if (!item || !item.magnet || !API.magnetPlay) { toast('无效的磁力链接'); return; }
  copyText(item.magnet, '已复制磁力链接，正在连接 P2P…');
  showPlayer();
  P.live = false;
  P.p2pTried = true;
  P.p2pStreamId = '';
  P.title = title || item.title || 'P2P 磁力播放';
  P.currentRaw = item.magnet;
  $('#player-title-text').textContent = P.title;
  $('#player-sub').textContent = 'P2P 磁力边下边播 · ' + (item.size || '');
  $('#player-line-name').textContent = 'P2P磁力';
  setPlayerStatus('正在连接 P2P 节点并解析磁力元数据…');
  const epHint = P.lines && P.lines[P.lineIndex] && P.lines[P.lineIndex].episodes && P.lines[P.lineIndex].episodes[P.epIndex]
    ? P.lines[P.lineIndex].episodes[P.epIndex].name : '';
  const payload = { magnet: item.magnet, title: P.title, episode: epHint };
  if (item.fileId !== undefined && item.fileId !== null) payload.fileId = item.fileId;
  const r = await API.magnetPlay(payload);
  if (!P.active) return;
  if (!r || !r.ok || !r.streamUrl) {
    setPlayerStatus('磁力播放失败：' + ((r && r.error) || '无可用节点'), false);
    toast((r && r.error) || '磁力播放失败');
    return;
  }
  P.p2pStreamId = r.streamId || '';
  attachP2pFilesLine(item, r);
  if (r.fileName) {
    const shortName = String(r.fileName).split(/[\\/]/).pop() || r.fileName;
    $('#player-sub').textContent = `P2P 磁力边下边播 · ${shortName}`;
  }
  if (r.cacheDir) {
    const dirEl = $('#cache-dir-text');
    if (dirEl) dirEl.textContent = r.cacheDir;
  }
  const subs = Array.isArray(r.subtitles) ? r.subtitles : [];
  if (subs.length) toast('已自动匹配中文字幕：' + (subs[0].source || '字幕'), 2600);
  setPlayerStatus('正在 P2P 缓冲起播…');
  loadMedia(r.streamUrl, 0, { sourceName: 'P2P磁力', flag: 'P2P', isP2P: true, fileName: r.fileName || '', subtitles: subs });
  const inp = $('#cache-url-input');
  if (inp) inp.value = item.magnet;
}

async function tryAutoMagnetPlay(title) {
  const kw = String(title || '').trim();
  if (!kw || !API.magnetSearch || P.p2pTried) return false;
  P.p2pTried = true;
  setPlayerStatus('原片源不可播，正在自动匹配磁力资源…');
  try {
    const v = P.video || (S.detail && S.detail.video) || {};
    const r = await API.magnetSearch({
      keyword: kw,
      enTitle: v.vodEn || v.enName || '',
      year: v.year || ''
    });
    const items = (r && r.ok && r.items) || [];
    P.magnets = items;
    const best = items.find(x => Number(x.seeders || 0) > 0) || items[0];
    if (!best) return false;
    toast('已自动匹配磁力：' + (best.title || kw), 3000);
    await playMagnet(best, kw);
    return true;
  } catch (_) {
    return false;
  }
}

let pendingPanAutoPlay = null;

function executePanPlay(item, title) {
  if (!item) return;
  const dl = $('#pan-login-drawer');
  if (dl) dl.classList.add('hidden');
  pendingPanAutoPlay = null;
  if (item.panUrl) {
    const copyStr = item.panPwd ? `${item.panUrl} 提取码: ${item.panPwd}` : item.panUrl;
    copyText(copyStr, `已匹配「${item.panLabel || '网盘'}」片源，已复制链接并打开播放`);
    setPlayerStatus(`已切换到 ${item.panLabel || '网盘'} 片源：${item.name || title}`, false);
    if (API.openExternal) API.openExternal(item.panUrl);
  }
}

async function tryAutoPanFallback(title) {
  const kw = String(title || '').trim();
  if (!kw || !API.panSearch) return false;
  setPlayerStatus('在线与磁力均不可播，正在自动匹配网盘兜底资源…');
  try {
    const [r, ckRes] = await Promise.all([
      API.panSearch({ keyword: kw, provider: 'all' }),
      API.panCookiesGet ? API.panCookiesGet() : Promise.resolve({ ok: true, cookies: {} })
    ]);
    const items = (r && r.ok && Array.isArray(r.items)) ? r.items : [];
    if (!items.length) return false;
    const cookies = (ckRes && ckRes.ok && ckRes.cookies) || {};
    // 已经登录过（Cookie 已配置）的网盘直接播放，不弹出配置侧边栏
    const loggedItem = items.find(it => it.panProvider && (cookies[it.panProvider] || '').trim());
    if (loggedItem) {
      executePanPlay(loggedItem, kw);
      return true;
    }
    const best = items[0];
    pendingPanAutoPlay = { item: best, title: kw };
    const drawer = $('#pan-login-drawer');
    if (drawer) {
      $('#pan-drawer-title').textContent = `${best.panLabel || '网盘'} 登录配置`;
      $('#pan-drawer-hint').textContent = `在线与磁力源均不可播，已为您匹配到「${best.panLabel || '网盘'}」资源。完成登录后将自动播放并关闭此页面：`;
      $('#pan-drawer-item').innerHTML = `<div class="settings-cache-info"><b>${escapeHtml(best.name || kw)}</b><span class="muted small">${escapeHtml(best.panLabel || '')} ${best.panPwd ? '· 提取码 ' + escapeHtml(best.panPwd) : ''}</span></div>`;
      const inp = $('#pan-drawer-cookie-input');
      if (inp) inp.value = '';
      $('#pan-drawer-oauth-btn').onclick = async () => {
        if (API.panOpenLogin && best.panProvider) {
          const res = await API.panOpenLogin(best.panProvider);
          if (res && res.ok) toast(`已打开「${best.panLabel}」官方登录页，登录成功后将自动播放并关闭配置页`, 3500);
        }
      };
      $('#pan-drawer-save-play').onclick = async () => {
        const val = (inp && inp.value.trim()) || '';
        if (!val) { toast('请先扫码登录或粘贴 Cookie'); return; }
        const next = { ...cookies, [best.panProvider]: val };
        if (API.panCookiesSet) await API.panCookiesSet(next);
        executePanPlay(best, kw);
      };
      drawer.classList.remove('hidden');
      setPlayerStatus(`请在右侧登录「${best.panLabel || '网盘'}」，完成后将自动播放`, false);
      return true;
    }
    return false;
  } catch (_) {
    return false;
  }
}

async function loadDetailActors(video, token) {
  const box = $('#detail-actors');
  if (!box || !API.detailActors) return;
  box.innerHTML = '';
  box.classList.add('hidden');
  try {
    const r = await API.detailActors({ title: video.name || '', actor: video.actor || '' });
    if (!S.detail || S.detail.token !== token || !r || !r.ok || !Array.isArray(r.actors) || !r.actors.length) return;
    box.innerHTML = '';
    const frag = document.createDocumentFragment();
    for (const a of r.actors) {
      const card = document.createElement('div');
      card.className = 'actor-card';
      card.title = `${a.name}${a.role ? ' · ' + a.role : ''}（点击查看全部作品）`;
      const initialRaw = (a.name || '?').slice(0, 1);
      const initial = escapeHtml(initialRaw);
      const avHtml = a.avatar
        ? `<div class="actor-avatar"><img src="${escapeHtml(coverUrl(a.avatar, '', a.name))}" alt="${escapeHtml(a.name)}" referrerpolicy="no-referrer" /></div>`
        : `<div class="actor-avatar">${initial}</div>`;
      card.innerHTML = `${avHtml}<div class="actor-card-name">${escapeHtml(a.name)}</div>`;
      const avImg = card.querySelector('.actor-avatar img');
      if (avImg) {
        avImg.addEventListener('error', () => {
          if (avImg.parentElement) avImg.parentElement.textContent = initialRaw;
        });
      }
      card.addEventListener('click', () => openActorWorks(a.name, a.id || ''));
      frag.appendChild(card);
    }
    box.appendChild(frag);
    box.classList.remove('hidden');
  } catch (_) {}
}

let photoLightboxState = { list: [], index: 0, title: '', pinned: false };

function showPhotoLightbox(list, index, title, pinned = false) {
  const lb = $('#photo-lightbox');
  const img = $('#photo-lb-img');
  const counter = $('#photo-lb-counter');
  if (!lb || !img || !Array.isArray(list) || !list.length) return;
  const n = list.length;
  const idx = ((index % n) + n) % n;
  photoLightboxState = { list, index: idx, title, pinned: photoLightboxState.pinned || pinned };
  img.src = coverUrl(list[idx], '', title || '');
  if (counter) counter.textContent = `${idx + 1} / ${n}（滚轮或左右方向键切换）`;
  lb.classList.remove('hidden');
  lb.setAttribute('aria-hidden', 'false');
}

function closePhotoLightbox() {
  const lb = $('#photo-lightbox');
  if (!lb) return;
  lb.classList.add('hidden');
  lb.setAttribute('aria-hidden', 'true');
  photoLightboxState.pinned = false;
}

function stepPhotoLightbox(delta) {
  if (!photoLightboxState.list.length) return;
  showPhotoLightbox(photoLightboxState.list, photoLightboxState.index + delta, photoLightboxState.title, photoLightboxState.pinned);
}

(function bindPhotoLightbox() {
  const lb = $('#photo-lightbox');
  if (!lb) return;
  const card = lb.querySelector('.photo-lightbox-card');
  const closeBtn = $('#photo-lb-close');
  const prevBtn = $('#photo-lb-prev');
  const nextBtn = $('#photo-lb-next');
  if (closeBtn) closeBtn.addEventListener('click', closePhotoLightbox);
  if (prevBtn) prevBtn.addEventListener('click', e => { e.stopPropagation(); stepPhotoLightbox(-1); });
  if (nextBtn) nextBtn.addEventListener('click', e => { e.stopPropagation(); stepPhotoLightbox(1); });
  lb.addEventListener('click', e => { if (e.target === lb) closePhotoLightbox(); });
  lb.addEventListener('wheel', e => {
    if (lb.classList.contains('hidden')) return;
    e.preventDefault();
    stepPhotoLightbox(e.deltaY > 0 ? 1 : -1);
  }, { passive: false });
  if (card) {
    card.addEventListener('pointerleave', () => {
      if (!photoLightboxState.pinned) closePhotoLightbox();
    });
  }
  document.addEventListener('keydown', e => {
    if (lb.classList.contains('hidden')) return;
    if (e.key === 'Escape') closePhotoLightbox();
    else if (e.key === 'ArrowLeft') { e.preventDefault(); stepPhotoLightbox(-1); }
    else if (e.key === 'ArrowRight') { e.preventDefault(); stepPhotoLightbox(1); }
  });
})();

async function loadDetailPhotos(video, token) {
  const box = $('#detail-photos');
  if (!box || !API.detailPhotos) return;
  box.innerHTML = '';
  box.classList.add('hidden');
  try {
    const r = await API.detailPhotos({ title: video.name || '', doubanId: video.doubanId || '' });
    if (!S.detail || S.detail.token !== token || !r || !r.ok || !Array.isArray(r.photos) || !r.photos.length) return;
    const photos = r.photos.slice(0, 8);
    if (S.prefs.preloadCovers !== false && API.prewarmCovers) {
      API.prewarmCovers(photos).catch(() => {});
    }
    const frag = document.createDocumentFragment();
    photos.forEach((url, idx) => {
      const img = document.createElement('img');
      img.className = 'detail-photo-thumb';
      img.src = coverUrl(url, '', video.name || '');
      img.alt = video.name || '剧照预览';
      img.title = '悬停或点击放大预览 · 支持滚轮/左右方向键切换';
      img.referrerPolicy = 'no-referrer';
      img.addEventListener('error', () => { img.style.display = 'none'; });
      let hoverTimer = null;
      img.addEventListener('pointerenter', () => {
        hoverTimer = setTimeout(() => {
          showPhotoLightbox(photos, idx, video.name || '', false);
        }, 120);
      });
      img.addEventListener('pointerleave', () => {
        if (hoverTimer) { clearTimeout(hoverTimer); hoverTimer = null; }
      });
      img.addEventListener('click', e => {
        e.stopPropagation();
        if (hoverTimer) { clearTimeout(hoverTimer); hoverTimer = null; }
        showPhotoLightbox(photos, idx, video.name || '', true);
      });
      frag.appendChild(img);
    });
    box.appendChild(frag);
    box.classList.remove('hidden');
  } catch (_) {}
}

async function openActorWorks(actorName, celebrityId = '') {
  const actor = String(actorName || '').trim();
  if (!actor) return;
  closeDetail();
  const inp = $('#search-input');
  if (inp) inp.value = actor;
  $('#search-clear').classList.remove('hidden');
  S.searchToken++;
  const tok = S.searchToken;
  S.searchKeyword = actor;
  S.page = 'home';
  switchPage('home');
  $('#continue-section').classList.add('hidden');
  $('#latest-section').classList.add('hidden');
  $('#category-section').classList.add('hidden');
  $('#aggregate-section').classList.add('hidden');
  $('#douban-section').classList.add('hidden');
  $('#search-section').classList.remove('hidden');
  if ($('#vod-search-wrap')) $('#vod-search-wrap').classList.remove('hidden');
  if ($('#magnet-search-wrap')) $('#magnet-search-wrap').classList.add('hidden');
  $('#search-title').textContent = `演员「${actor}」全部作品`;
  $('#search-progress').textContent = '正在秒级聚合该演员作品…';
  $('#search-grid').innerHTML = '<div class="loading-block" style="grid-column:1/-1"><div class="spinner"></div><p>正在搜索演员作品…</p></div>';
  $('#search-empty').classList.add('hidden');
  try {
    const r = await API.detailActorWorks({ actor, celebrityId });
    if (tok !== S.searchToken) return;
    const items = (r && r.ok && Array.isArray(r.items)) ? r.items : [];
    S.searchItems = items;
    renderSearchGrid($('#search-grid'), items);
    $('#search-progress').textContent = `共找到 ${items.length} 部「${actor}」相关作品`;
    if (!items.length) $('#search-empty').classList.remove('hidden');
  } catch (_) {
    if (tok !== S.searchToken) return;
    $('#search-grid').innerHTML = '';
    $('#search-empty').classList.remove('hidden');
  }
}

async function searchAndAttachPanLines(title) {
  const kw = String(title || '').replace(/[\[\(（【][^\]\)）】]*[\]\)）】]/g, '').trim() || String(title || '').trim();
  if (!kw || !API.panSearch) return;
  toast('正在并发检索各大网盘资源…');
  const r = await API.panSearch({ keyword: kw, provider: 'all' });
  if (!S.detail || !r || !r.ok || !Array.isArray(r.items) || !r.items.length) {
    toast('暂未找到相关网盘资源');
    return;
  }
  const byProvider = new Map();
  for (const it of r.items) {
    const label = it.panLabel || '网盘资源';
    if (!byProvider.has(label)) byProvider.set(label, []);
    byProvider.get(label).push({
      name: (it.name || '网盘资源').slice(0, 26) + (it.panPwd ? ` [码:${it.panPwd}]` : ''),
      panUrl: it.panUrl || '',
      panPwd: it.panPwd || '',
      panProvider: it.panProvider || '',
      url: it.panUrl || ''
    });
  }
  // 移除旧的网盘线路后追加新线路，支持在线与网盘线路自由切换
  S.detail.lines = S.detail.lines.filter(l => !l.isPanLine);
  const firstPanIdx = S.detail.lines.length;
  for (const [label, eps] of byProvider.entries()) {
    S.detail.lines.push({
      sourceName: '网盘·' + label,
      flag: label,
      isPanLine: true,
      episodes: eps
    });
  }
  S.detail.lineIndex = firstPanIdx;
  S.detail.epIndex = 0;
  renderDetailLines();
  renderDetailEpisodes();
  toast(`已挂载 ${byProvider.size} 条网盘线路（共 ${r.items.length} 条资源），可点击上方线路自由切换`, 3200);
}

async function searchAndAttachMagnets(title) {
  const kw = String(title || '').replace(/[\[\(（【][^\]\)）】]*[\]\)）】]/g, '').trim() || String(title || '').trim();
  if (!kw || !API.magnetSearch) return;
  const v = (S.detail && S.detail.video) || {};
  const statusEl0 = $('#detail-ep-status');
  if (statusEl0) statusEl0.textContent = '正在搜索磁力/P2P资源…';
  toast('正在并发检索磁力/P2P资源…');
  const r = await API.magnetSearch({
    keyword: kw,
    enTitle: v.vodEn || v.enName || '',
    year: v.year || ''
  });
  if (!S.detail || !r || !r.ok || !r.items || !r.items.length) return;
  P.magnets = r.items;
  const box = $('#detail-episodes');
  const statusEl = $('#detail-ep-status');
  if (statusEl) statusEl.textContent = '已匹配 ' + r.items.length + ' 条磁力资源（支持边下边播或离线缓存）';
  const wrap = document.createElement('div');
  wrap.className = 'episodes';
  for (const it of r.items.slice(0, 12)) {
    const b = document.createElement('button');
    b.className = 'ep';
    b.title = it.title || '';
    b.textContent = `[P2P·做种${it.seeders || 0}] ${(it.title || '').slice(0, 18)} (${it.size || ''})`;
    b.addEventListener('click', () => playMagnet(it, S.detail?.video?.name || it.title));
    wrap.appendChild(b);

    const dlBtn = document.createElement('button');
    dlBtn.className = 'ep';
    dlBtn.title = '添加到离线缓存下载页';
    dlBtn.textContent = '+离线';
    dlBtn.addEventListener('click', () => addMagnetOffline(it, S.detail?.video?.name || it.title));
    wrap.appendChild(dlBtn);
  }
  box.appendChild(wrap);
}

function renderPlayerMagnetList(items) {
  const box = $('#player-magnet-list');
  if (!box) return;
  box.innerHTML = '';
  const list = Array.isArray(items) ? items : (P.magnets || []);
  if (!list.length) {
    box.innerHTML = '<div class="muted small" style="padding:12px">暂无磁力源，可在上方输入英文名或年份搜索</div>';
    return;
  }
  const frag = document.createDocumentFragment();
  for (const it of list) {
    const b = document.createElement('button');
    b.className = 'line-item' + (P.currentRaw && it.magnet === P.currentRaw ? ' active' : '');
    const title = escapeHtml(it.title || '未知资源');
    const meta = `做种 ${Number(it.seeders || 0)} · ${escapeHtml(it.size || '未知大小')} · ${escapeHtml(it.source || 'P2P')}`;
    b.innerHTML = `<span class="line-item-name">${title}</span><span class="muted small">${meta}</span>`;
    b.addEventListener('click', () => {
      const md = $('#magnet-drawer');
      if (md) md.classList.add('hidden');
      playMagnet(it, P.title || it.title);
    });
    frag.appendChild(b);
  }
  box.appendChild(frag);
}

async function searchPlayerMagnets(kw) {
  const q = String(kw || '').trim();
  const box = $('#player-magnet-list');
  if (!q || !API.magnetSearch) return;
  if (box) box.innerHTML = '<div class="muted small" style="padding:12px">正在并发搜索磁力源…</div>';
  try {
    const r = await API.magnetSearch({ keyword: q });
    const items = (r && r.ok && r.items) || [];
    P.magnets = items;
    renderPlayerMagnetList(items);
  } catch (_) {
    if (box) box.innerHTML = '<div class="muted small" style="padding:12px">磁力搜索失败，请更换关键词重试</div>';
  }
}

function renderSeekVisuals() {
  const v = $('#video');
  if (!v) return;
  const d = Number(v.duration) || 0;
  const cur = Number(v.currentTime) || 0;
  const playedEl = $('#seek-played-bar');
  const cacheLayer = $('#seek-cache-layer');
  const bufLayer = $('#seek-buffered-layer');
  const bufLabel = $('#player-buffer');

  if (playedEl) {
    const playedPct = d > 0 ? Math.max(0, Math.min(100, (cur / d) * 100)) : 0;
    playedEl.style.width = playedPct.toFixed(2) + '%';
  }

  const cachePct = P.playingLocalCache || P.cacheStatus === 'ready'
    ? 100
    : Math.max(0, Math.min(100, Number(P.cacheProgress) || 0));
  if (cacheLayer) {
    const ranges = Array.isArray(P.cachedRanges) && P.cachedRanges.length
      ? P.cachedRanges
      : (cachePct > 0 ? [[0, cachePct]] : []);
    if (ranges.length) {
      let chtml = '';
      for (const r of ranges) {
        const s = Math.max(0, Math.min(100, Number(r[0]) || 0));
        const e = Math.max(s, Math.min(100, Number(r[1]) || 0));
        const w = e - s;
        if (w > 0.05) {
          chtml += `<span class="seek-cache-seg" style="left:${s.toFixed(2)}%;width:${w.toFixed(2)}%"></span>`;
        }
      }
      cacheLayer.innerHTML = chtml;
    } else {
      cacheLayer.innerHTML = '';
    }
  }

  let totalBufSec = 0;
  let aheadSec = 0;
  if (bufLayer) {
    if (d > 0 && v.buffered && v.buffered.length) {
      let html = '';
      for (let i = 0; i < v.buffered.length; i++) {
        const s = Math.max(0, Math.min(d, v.buffered.start(i)));
        const e = Math.max(s, Math.min(d, v.buffered.end(i)));
        totalBufSec += (e - s);
        if (cur >= s - 1 && cur <= e) aheadSec = Math.max(aheadSec, e - cur);
        const leftPct = (s / d) * 100;
        const widthPct = ((e - s) / d) * 100;
        if (widthPct > 0.05) {
          html += `<span class="seek-buf-seg" style="left:${leftPct.toFixed(2)}%;width:${widthPct.toFixed(2)}%"></span>`;
        }
      }
      bufLayer.innerHTML = html;
    } else {
      bufLayer.innerHTML = '';
    }
  }

  if (bufLabel) {
    if (!d) {
      bufLabel.textContent = cachePct > 0 ? `${P.p2pStreamId ? 'P2P' : '离线'} ${Math.round(cachePct)}%` : '';
    } else {
      const bufPct = Math.min(100, Math.round((totalBufSec / d) * 100));
      if (P.playingLocalCache || P.cacheStatus === 'ready') {
        bufLabel.textContent = '已离线缓存 100%';
      } else if (P.cacheStatus === 'caching' && cachePct > 0) {
        bufLabel.textContent = `缓冲 ${bufPct}% · ${P.p2pStreamId ? 'P2P' : '离线'} ${Math.round(cachePct)}%`;
      } else if (bufPct > 0) {
        bufLabel.textContent = `已缓冲 ${bufPct}%${aheadSec >= 2 ? ` (+${Math.round(aheadSec)}s)` : ''}`;
      } else {
        bufLabel.textContent = '';
      }
    }
  }
}

function updateCacheUI(st) {
  const btn = $('#player-cache-btn');
  const textEl = $('#cache-status-text');
  const fillEl = $('#cache-progress-fill');
  const saveBtn = $('#cache-save-btn');
  const retryBtn = $('#cache-retry-btn');
  const urlInput = $('#cache-url-input');
  if (urlInput && (P.currentRaw || P.currentUrl)) urlInput.value = P.p2pStreamId ? P.currentRaw : (P.currentUrl || P.currentRaw);
  const dirEl = $('#cache-dir-text');
  if (dirEl && st && st.cacheDir) dirEl.textContent = st.cacheDir;
  if (!st || !btn) return;
  const pct = Math.max(0, Math.min(100, Number(st.progress) || 0));
  P.cacheProgress = st.status === 'ready' ? 100 : pct;
  P.cacheStatus = st.status || 'idle';
  if (Array.isArray(st.cachedRanges)) {
    P.cachedRanges = st.cachedRanges;
  } else if (st.status === 'ready') {
    P.cachedRanges = [[0, 100]];
  }
  if (fillEl) fillEl.style.width = pct + '%';
  renderSeekVisuals();
  const sizeStr = st.bytes ? ' · ' + formatCacheBytes(st.bytes) : '';
  const bps = st.speedBps > 0 ? Number(st.speedBps) : (st.speedMbps > 0 ? Number(st.speedMbps) * 1024 * 1024 : 0);
  const spdStr = bps > 0 ? ' · ' + formatCacheBytes(bps) + '/s' : '';
  const peerCount = Number(st.peers || 0);
  const peerStr = P.p2pStreamId ? ` · ${peerCount} 节点` : '';
  if (P.p2pStreamId && !P.playbackStarted && P.active) {
    const spd = st.speedMbps ? Number(st.speedMbps).toFixed(2) + ' MB/s · ' : '';
    const extra = peerCount === 0 && (st.bytes || 0) === 0 ? '（正在寻找做种节点…）' : '';
    setPlayerStatus(`P2P 缓冲中 · ${spd}${peerCount} 节点 · 已下 ${formatCacheBytes(st.bytes || 0)}${extra}`);
  }
  if (st.status === 'ready') {
    btn.textContent = '已缓存·另存';
    if (textEl) textEl.textContent = '缓存完成 (100%' + sizeStr + ')，已切换本地缓存播放';
    if (saveBtn) saveBtn.disabled = false;
    if (retryBtn) retryBtn.classList.add('hidden');
    stopCachePoll();
    if (P.active && !P.live && !P.p2pStreamId && !P.playingLocalCache && !P.playingSharedCache && !P.externalMini && st.id && API.cachePlay && !P.switching) {
      const cacheId = st.id;
      API.cachePlay(cacheId).then(pr => {
        if (!P.active || P.live || P.p2pStreamId || P.playingLocalCache || P.switching) return;
        if (!pr || !pr.ok || !pr.streamUrl) return;
        const v = $('#video');
        const resumeAt = (v && isFinite(v.currentTime) && v.currentTime > 0) ? v.currentTime : (P.pendingStartAt || 0);
        const curLine = (P.lines && P.lines[P.lineIndex]) || {};
        loadMedia(pr.streamUrl, resumeAt, { ...curLine, isM3u8: !!pr.isM3u8, isLocalCache: true });
        toast('影片已缓存完成，已自动切换本地播放', 2500);
      }).catch(() => {});
    }
  } else if (st.status === 'caching') {
    btn.textContent = `缓存 ${pct}%${spdStr}`;
    const segInfo = st.total > 0 && st.ext === 'ts' ? ` (${st.done}/${st.total} 分片)` : '';
    if (textEl) textEl.textContent = `正在边看边缓存 ${pct}%${segInfo}${sizeStr}${spdStr}${peerStr}`;
    if (saveBtn) saveBtn.disabled = true;
    if (retryBtn) retryBtn.classList.add('hidden');
  } else if (st.status === 'error') {
    btn.textContent = '缓存失败';
    if (textEl) textEl.textContent = '缓存失败：' + (st.error || '未知错误');
    if (saveBtn) saveBtn.disabled = true;
    if (retryBtn) retryBtn.classList.remove('hidden');
    stopCachePoll();
  } else {
    btn.textContent = '缓存';
    if (textEl) textEl.textContent = P.live ? '电视直播不支持整片缓存，可复制播放地址' : '尚未开始缓存';
    if (saveBtn) saveBtn.disabled = true;
    if (retryBtn) retryBtn.classList.toggle('hidden', !!P.live || !P.currentUrl);
  }
}

function startSharedCachePoll(sourceUrl) {
  stopCachePoll();
  if (!sourceUrl || !API.cacheStatus) return;
  P.cacheTimer = setInterval(() => {
    if (!P.active || P.cacheSourceUrl !== sourceUrl) { stopCachePoll(); return; }
    API.cacheStatus({ url: sourceUrl }).then(s => {
      if (P.cacheSourceUrl === sourceUrl) updateCacheUI(s);
    }).catch(() => {});
  }, 1200);
}

function startMediaCache(url) {
  stopCachePoll();
  const urlInput = $('#cache-url-input');
  if (urlInput) urlInput.value = P.p2pStreamId ? (P.currentRaw || url || '') : (url || '');
  if (P.p2pStreamId && API.magnetStatus) {
    const sid = P.p2pStreamId;
    API.magnetStatus({ streamId: sid }).then(updateCacheUI).catch(() => {});
    P.cacheTimer = setInterval(() => {
      if (!P.active || P.p2pStreamId !== sid) { stopCachePoll(); return; }
      API.magnetStatus({ streamId: sid }).then(updateCacheUI).catch(() => {});
    }, 1200);
    return;
  }
  if (!url || P.live || !API.cacheStart) {
    updateCacheUI({ status: 'idle', progress: 0, bytes: 0 });
    return;
  }
  const epTitle = (P.lines && P.lines[P.lineIndex] && P.lines[P.lineIndex].episodes && P.lines[P.lineIndex].episodes[P.epIndex]) ? P.lines[P.lineIndex].episodes[P.epIndex].name : '';
  const cacheTitle = [P.title, epTitle].filter(Boolean).join(' · ');
  API.cacheStart({ url, referer: P.referer || originOf(url), title: cacheTitle }).then(st => {
    if (P.currentUrl !== url) return;
    if (st && st.ok === false) { updateCacheUI({ status: 'error', error: st.error || '启动缓存失败' }); return; }
    updateCacheUI(st);
    if (st && st.status === 'caching') {
      P.cacheTimer = setInterval(() => {
        if (!P.active || P.currentUrl !== url) { stopCachePoll(); return; }
        API.cacheStatus({ url }).then(s => {
          if (P.currentUrl === url) updateCacheUI(s);
        }).catch(() => {});
      }, 1200);
    }
  }).catch(() => {});
}

function isLocalProxyStreamUrl(url) {
  if (!url) return false;
  return url.includes('/p2p/')
    || url.includes('/local-cache/')
    || url.includes('/hls-cache/')
    || url.includes('/authed/')
    || !!(S.proxyBase && url.startsWith(S.proxyBase));
}

async function openExternalMiniPlayer() {
  if (!API.miniOpen || !P.active || !P.currentUrl) return false;
  const v = $('#video');
  const curLine = (P.lines && P.lines[P.lineIndex]) || {};
  const isP2p = !!(curLine.isP2P) || P.currentUrl.includes('/p2p/');
  const isLocalCache = !!P.playingLocalCache || P.currentUrl.includes('/local-cache/');
  const isSharedCache = !!P.playingSharedCache || P.currentUrl.includes('/hls-cache/');
  const isAuthed = P.currentUrl.includes('/authed/');
  const isLocalProxy = isP2p || isLocalCache || isSharedCache || isAuthed || isLocalProxyStreamUrl(P.currentUrl);
  const isM3u8 = !isP2p && !isAuthed && (!!(curLine.isM3u8) || isSharedCache || /\.m3u8(?:$|\?)/i.test(P.currentUrl) || P.currentUrl.toLowerCase().includes('m3u8'));
  const streamUrl = isLocalProxy ? P.currentUrl : proxyUrl(P.currentUrl, P.referer || originOf(P.currentUrl));
  try {
    const r = await API.miniOpen({
      streamUrl,
      title: P.title || '四叶草TV',
      sub: ($('#player-sub') && $('#player-sub').textContent) || '',
      currentTime: (v && isFinite(v.currentTime)) ? v.currentTime : 0,
      paused: v ? v.paused : false,
      volume: v ? v.volume : 1,
      playbackRate: v ? v.playbackRate : 1,
      isM3u8,
      isP2P: isP2p,
      isLocalCache
    });
    if (r && r.ok) {
      P.externalMini = true;
      destroyHls();
      stopWatchdog();
      if (v) { try { v.pause(); } catch (_) {} }
      const pl = $('#player');
      if (pl) pl.classList.add('hidden');
      document.body.style.overflow = '';
      toast('已弹出独立系统悬浮小窗，可拖出主窗口到屏幕任意位置', 3000);
      return true;
    }
  } catch (_) {}
  return false;
}

function setMiniPlayer(mini) {
  const pl = $('#player');
  const btn = $('#player-mini-btn');
  if (!pl) return;
  pl.classList.toggle('mini', !!mini);
  if (!mini) {
    pl.style.left = '';
    pl.style.top = '';
    pl.style.right = '';
    pl.style.bottom = '';
    pl.style.width = '';
    pl.style.height = '';
  }
  if (btn) btn.textContent = mini ? '还原' : '小窗';
  if (P.active) {
    document.body.style.overflow = mini ? '' : 'hidden';
  }
}

function showPlayer() {
  if (P.externalMini) {
    P.externalMini = false;
    if (API.miniClose) API.miniClose().catch(() => {});
  }
  const pl = $('#player');
  pl.classList.remove('hidden');
  P.active = true;
  document.body.style.overflow = pl.classList.contains('mini') ? '' : 'hidden';
}

function hidePlayer() {
  if (P.externalMini) {
    P.externalMini = false;
    if (API.miniClose) API.miniClose().catch(() => {});
  }
  setMiniPlayer(false);
  saveHistoryNow(true);
  S.quick = null;
  P.lines = [];
  P.p2pTried = false;
  P.p2pStreamId = '';
  destroyHls();
  stopWatchdog();
  stopCachePoll();
  if (P.startFuse) { clearTimeout(P.startFuse); P.startFuse = null; }
  stopDanmaku();
  const cd = $('#cache-drawer');
  if (cd) cd.classList.add('hidden');
  const cb = $('#player-cache-btn');
  if (cb) cb.textContent = '缓存';
  const v = $('#video');
  try { v.pause(); } catch (_) {}
  v.removeAttribute('src');
  try { v.load(); } catch (_) {}
  $('#player').classList.add('hidden');
  P.active = false;
  document.body.style.overflow = '';
  P.failed.clear();
  reportPlaying(true);
  showTopbar();
}

function playerTitle(video) {
  const d = S.detail;
  return (d && d.video && d.video.name) || P.title || (video && video.name) || '正在播放';
}

async function playEpisode(line, epIndex, startAt) {
  if (!line || !line.episodes || !line.episodes.length) {
    toast('该线路没有可播放的剧集');
    return;
  }
  const ep = line.episodes[Math.max(0, Math.min(epIndex, line.episodes.length - 1))];
  if (!ep || !ep.url) { toast('剧集地址为空'); return; }
  if (ep.isP2pFile && ep.magnet) {
    P.epIndex = epIndex;
    playMagnet({ magnet: ep.magnet, title: ep.name, size: ep.size || '', fileId: ep.fileId }, P.title || ep.name);
    return;
  }
  if (ep.isPanCloudFile && ep.panShareCtx) {
    P.epIndex = epIndex;
    playPanCloudFile(ep.panShareCtx, ep.panFile, epIndex);
    return;
  }

  showPlayer();
  P.live = false;
  P.video = (S.detail && S.detail.video) || P.video;
  P.lines = S.detail ? S.detail.lines : P.lines;
  P.lineIndex = Math.max(0, P.lines.indexOf(line));
  P.epIndex = epIndex;
  P.title = playerTitle(P.video);
  P.currentRaw = ep.url;
  P.referer = line.referer || '';
  P.startedAt = Date.now();
  if (!line.isP2P) { P.p2pTried = false; P.p2pStreamId = ''; }

  // 同一集换线路保留抖动计数与冷却；换片/换集才重置
  const epNum = (String(ep.name || '').match(/[0-9]{1,4}/) || [])[0] || String(epIndex);
  const filmKey = ((P.video && P.video.name) || P.title) + '#' + epNum;
  if (filmKey !== P.filmKey) {
    P.filmKey = filmKey;
    resetStutterWatch();
  } else {
    beginLineWatch();
  }

  $('#player-title-text').textContent = P.title;
  const _msTxt = line.speedMs > 0 ? ` · ${Math.round(line.speedMs)}ms` : '';
  $('#player-sub').textContent = (line.sourceName || '') + ' · ' + ep.name + _msTxt;
  $('#player-line-name').textContent = line.flag || line.sourceName || '默认线路';
  renderLineDrawer();
  renderEpisodeDrawer(line);

  const myPlayToken = (P.playToken = (P.playToken || 0) + 1);
  P.pendingStartAt = startAt || 0;
  const cacheTitle = [P.title, ep.name].filter(Boolean).join(' · ');

  // 优先检查本地是否已有完整或未完成的共享分片缓存（按地址或「片名 · 集数」命中），命中直接复用/断点续传
  if (API.cacheFind) {
    try {
      const hit = await API.cacheFind({ url: ep.url, title: cacheTitle });
      if (!P.active || myPlayToken !== P.playToken) return;
      if (hit && hit.ok && hit.streamUrl) {
        P.switching = false;
        const isReady = hit.status === 'ready' || !hit.sharedCache;
        P.playingLocalCache = isReady;
        P.playingSharedCache = !!hit.sharedCache;
        P.cacheSourceUrl = hit.url || ep.url;
        P.cachedRanges = Array.isArray(hit.cachedRanges) ? hit.cachedRanges : (isReady ? [[0, 100]] : []);
        $('#player-sub').textContent = (line.sourceName || '') + ' · ' + ep.name + (isReady ? ' · 本地缓存' : ` · 断点续传 ${hit.progress || 0}%`);
        updateCacheUI({ status: isReady ? 'ready' : 'caching', progress: isReady ? 100 : (hit.progress || 0), done: hit.done || 0, total: hit.total || 0, bytes: hit.bytes || 0, id: hit.id, ext: hit.ext || 'ts', cachedRanges: P.cachedRanges, cacheDir: hit.cacheDir });
        setPlayerStatus(isReady ? '正在加载本地缓存…' : '正在从本地已缓存分片继续播放…');
        loadMedia(hit.streamUrl, startAt || 0, { ...line, isM3u8: !!hit.isM3u8, isLocalCache: isReady, isSharedCache: !!hit.sharedCache });
        if (!isReady && API.cacheStart) {
          API.cacheStart({ url: P.cacheSourceUrl, referer: P.referer || originOf(P.cacheSourceUrl), title: cacheTitle })
            .then(st => { if (P.active && P.cacheSourceUrl === (hit.url || ep.url)) { updateCacheUI(st); startSharedCachePoll(P.cacheSourceUrl); } })
            .catch(() => {});
        }
        toast(isReady ? '已自动读取本地缓存播放' : `已接续上次缓存 (${hit.progress || 0}%)，播放与下载共用本地文件`, 2400);
        return;
      }
    } catch (_) {}
  }

  setPlayerStatus('正在解析播放地址…');
  let mediaURL = ep.url;
  if (!isPlayableUrl(mediaURL)) {
    const r = await API.resolveParse(mediaURL);
    if (!P.active || myPlayToken !== P.playToken) return;
    if (!r || !r.ok) {
      P.switching = false;
      if (!P.live && P.lines && P.lines.length > 1) {
        autoSwitchLine('解析失败');
      } else {
        setPlayerStatus('解析失败：' + ((r && r.error) || '请更换线路'), false);
        toast('播放地址解析失败，可尝试切换线路');
      }
      return;
    }
    mediaURL = r.url;
    // 解析出真实播放地址后再校验一次本地缓存
    if (API.cacheFind) {
      try {
        const hit2 = await API.cacheFind({ url: mediaURL, title: cacheTitle });
        if (!P.active || myPlayToken !== P.playToken) return;
        if (hit2 && hit2.ok && hit2.streamUrl) {
          P.switching = false;
          const isReady = hit2.status === 'ready' || !hit2.sharedCache;
          P.playingLocalCache = isReady;
          P.playingSharedCache = !!hit2.sharedCache;
          P.cacheSourceUrl = hit2.url || mediaURL;
          P.cachedRanges = Array.isArray(hit2.cachedRanges) ? hit2.cachedRanges : (isReady ? [[0, 100]] : []);
          $('#player-sub').textContent = (line.sourceName || '') + ' · ' + ep.name + (isReady ? ' · 本地缓存' : ` · 断点续传 ${hit2.progress || 0}%`);
          updateCacheUI({ status: isReady ? 'ready' : 'caching', progress: isReady ? 100 : (hit2.progress || 0), done: hit2.done || 0, total: hit2.total || 0, bytes: hit2.bytes || 0, id: hit2.id, ext: hit2.ext || 'ts', cachedRanges: P.cachedRanges, cacheDir: hit2.cacheDir });
          setPlayerStatus(isReady ? '正在加载本地缓存…' : '正在从本地已缓存分片继续播放…');
          loadMedia(hit2.streamUrl, startAt || 0, { ...line, isM3u8: !!hit2.isM3u8, isLocalCache: isReady, isSharedCache: !!hit2.sharedCache });
          if (!isReady && API.cacheStart) {
            API.cacheStart({ url: P.cacheSourceUrl, referer: P.referer || originOf(P.cacheSourceUrl), title: cacheTitle })
              .then(st => { if (P.active && P.cacheSourceUrl === (hit2.url || mediaURL)) { updateCacheUI(st); startSharedCachePoll(P.cacheSourceUrl); } })
              .catch(() => {});
          }
          toast(isReady ? '已自动读取本地缓存播放' : `已接续上次缓存 (${hit2.progress || 0}%)，播放与下载共用本地文件`, 2400);
          return;
        }
      } catch (_) {}
    }
  }
  // 在线 m3u8 启用「单源共享分片缓存」：先建立共享分片会话，播放器与后台预取读写同一套本地分片
  if (!P.live && API.cacheStart && (/\.m3u8(?:$|\?)/i.test(mediaURL) || mediaURL.toLowerCase().includes('m3u8'))) {
    setPlayerStatus('正在建立共享分片缓存…');
    try {
      const st = await API.cacheStart({ url: mediaURL, referer: P.referer || originOf(mediaURL), title: cacheTitle });
      if (!P.active || myPlayToken !== P.playToken) return;
      if (st && st.ok && st.streamUrl) {
        P.switching = false;
        const isReady = st.status === 'ready';
        P.playingLocalCache = isReady;
        P.playingSharedCache = true;
        P.cacheSourceUrl = mediaURL;
        P.cachedRanges = Array.isArray(st.cachedRanges) ? st.cachedRanges : [];
        updateCacheUI(st);
        if (!isReady) startSharedCachePoll(mediaURL);
        setPlayerStatus('正在缓冲…');
        loadMedia(st.streamUrl, startAt || 0, { ...line, isM3u8: true, isLocalCache: isReady, isSharedCache: true });
        return;
      }
    } catch (_) {}
  }
  P.switching = false;
  P.playingSharedCache = false;
  setPlayerStatus('正在缓冲…');
  loadMedia(mediaURL, startAt || 0, line);
}

function attachSubtitlesToVideo(v, subs) {
  v.querySelectorAll('track').forEach(t => t.remove());
  const subBtn = $('#player-sub-btn');
  P.subtitles = Array.isArray(subs) ? subs : [];
  P.subActiveIndex = 0;
  if (!P.subtitles.length) {
    if (subBtn) subBtn.classList.add('hidden');
    return;
  }
  P.subtitles.forEach((s, idx) => {
    if (!s || !s.url) return;
    const track = document.createElement('track');
    track.kind = 'subtitles';
    track.label = s.label || '中文字幕';
    track.srclang = s.lang || 'zh';
    track.src = s.url;
    if (idx === 0) track.default = true;
    v.appendChild(track);
  });
  setTimeout(() => {
    if (v.textTracks && v.textTracks.length) {
      for (let i = 0; i < v.textTracks.length; i++) {
        v.textTracks[i].mode = i === 0 ? 'showing' : 'disabled';
      }
    }
  }, 50);
  if (subBtn) {
    subBtn.classList.remove('hidden');
    subBtn.textContent = '字幕开';
  }
}

function loadMedia(url, startAt, line) {
  destroyHls();
  stopWatchdog();
  P.mediaErrorRetries = 0;
  const isSharedCache = !!(line && line.isSharedCache) || url.includes('/hls-cache/');
  const isLocalCache = !!(line && line.isLocalCache) || url.includes('/local-cache/');
  P.playingLocalCache = isLocalCache;
  P.playingSharedCache = isSharedCache;
  if (!isSharedCache) {
    P.cacheProgress = isLocalCache ? 100 : 0;
    P.cacheStatus = isLocalCache ? 'ready' : 'idle';
    P.cachedRanges = isLocalCache ? [[0, 100]] : [];
  }
  if (!isLocalCache && !isSharedCache) P.cacheSourceUrl = url;
  P.currentUrl = url;
  if (!isLocalCache && !isSharedCache) startMediaCache(url);
  renderSeekVisuals();
  const v = $('#video');
  attachSubtitlesToVideo(v, line && line.subtitles);
  // 切线/切集恢复：load 会把倍速重置，先记下来，就绪后还原
  const resumeRate = startAt > 0 && v.playbackRate ? v.playbackRate : 0;
  const isP2p = !!(line && line.isP2P) || url.includes('/p2p/');
  if (isP2p && (!line || !line.subtitles || !line.subtitles.length) && API.subtitleSearch) {
    API.subtitleSearch({ title: P.title || '', fileName: (line && line.fileName) || '' })
      .then(sr => {
        if (P.active && P.currentUrl === url && sr && sr.ok && Array.isArray(sr.items) && sr.items.length) {
          attachSubtitlesToVideo(v, sr.items);
          toast('已自动匹配中文字幕', 2500);
        }
      })
      .catch(() => {});
  }
  const proxied = (isP2p || isLocalCache || isSharedCache || isLocalProxyStreamUrl(url)) ? url : proxyUrl(url, P.referer || originOf(url));
  const isM3U8 = !isP2p && (!!(line && line.isM3u8) || /\.m3u8(?:$|\?)/i.test(url) || url.toLowerCase().includes('m3u8'));

  if (P.startFuse) { clearTimeout(P.startFuse); P.startFuse = null; }
  // 启动熔断：多线路时 5.5s；单线路 10s；P2P 磁力边下边播需要冷启动寻种与首片缓冲，放宽到 45s
  {
    const fuseLine = P.lineIndex;
    const multi = P.lines && P.lines.length > 1;
    const fuseMs = isP2p ? 45000 : (P.live ? (multi ? 3500 : 7000) : (multi ? 5500 : 10000));
    P.startFuse = setTimeout(() => {
      P.startFuse = null;
      if (P.active && !P.switching && P.lineIndex === fuseLine && !P.playbackStarted) autoSwitchLine('线路无响应');
    }, fuseMs);
  }
  P.playbackStarted = false;

  // 线路级对冲：起播时顺手预热下一条候选线路的播放列表，代理会同时预取它的前几个分片，熔断换线时直接命中缓存
  try {
    if (P.lines && P.lines.length > 1 && isM3U8) {
      const nextIdx = P.lines.findIndex((l, i) => i !== P.lineIndex && !P.failed.has(i));
      const nl = nextIdx >= 0 ? P.lines[nextIdx] : null;
      const nep = nl && nl.episodes && (nl.episodes[P.epIndex] || nl.episodes[0]);
      if (nep && nep.url && /m3u8/i.test(nep.url)) {
        const warm = proxyUrl(nep.url, nl.referer || originOf(nep.url));
        if (warm) setTimeout(() => { fetch(warm).then(r => r.text()).catch(() => {}); }, 800);
      }
    }
  } catch (_) {}

  const onReady = () => {
    P.playbackStarted = true;
    if (P.startFuse) { clearTimeout(P.startFuse); P.startFuse = null; }
    setPlayerStatus(null);
    $('#player-status').classList.add('hidden');
    if (startAt > 0) {
      try { if (Math.abs(v.currentTime - startAt) > 1) v.currentTime = startAt; } catch (_) {}
    }
    if (resumeRate) { try { v.playbackRate = resumeRate; } catch (_) {} }
    v.play().catch(() => {});
    if (!P.live) loadDanmaku();
    startWatchdog();
    saveHistoryNow(true);
    armControlsHide();
  };

  const isLinuxDesktop = /Linux/i.test(navigator.userAgent || '') && !/Android/i.test(navigator.userAgent || '');
  let nativeHlsTried = false;
  const tryNativeHlsFallback = reason => {
    if (nativeHlsTried || !isM3U8 || !v.canPlayType('application/vnd.apple.mpegurl')) {
      autoSwitchLine(reason);
      return;
    }
    nativeHlsTried = true;
    destroyHls();
    v.src = proxied;
    v.addEventListener('loadedmetadata', onReady, { once: true });
    v.addEventListener('error', () => {
      if (P.active && !P.switching) autoSwitchLine(reason);
    }, { once: true });
  };

  if (isM3U8 && window.Hls && Hls.isSupported()) {
    const hls = new Hls({
      enableWorker: !isLinuxDesktop,
      lowLatencyMode: false,
      maxBufferLength: 30,
      backBufferLength: 30,
      startFragPrefetch: true,
      startPosition: startAt > 0 ? startAt : -1,
      fragLoadingTimeOut: 8000,
      fragLoadingMaxRetry: 2,
      manifestLoadingTimeOut: 4000,
      manifestLoadingMaxRetry: 1,
      levelLoadingTimeOut: 4000,
      levelLoadingMaxRetry: 1
    });
    P.hls = hls;
    hls.on(Hls.Events.MANIFEST_PARSED, onReady);
    v.addEventListener('canplay', onReady, { once: true });
    v.addEventListener('playing', onReady, { once: true });
    const MEDIA_ERROR_MAX_RETRY = 3;
    hls.on(Hls.Events.ERROR, (_evt, data) => {
      if (!data || !data.fatal) return;
      if (data.type === Hls.ErrorTypes.MEDIA_ERROR) {
        P.mediaErrorRetries = (P.mediaErrorRetries || 0) + 1;
        // 上限内才重试，且加递增退避：避免在 Linux WebKitGTK 等硬解/MSE 能力弱的平台上
        // 高频 ERROR→recoverMediaError 的同步死循环把主线程打满，表现为“播放卡死”
        if (P.mediaErrorRetries <= MEDIA_ERROR_MAX_RETRY) {
          const delay = Math.min(1500, 200 * P.mediaErrorRetries);
          setTimeout(() => { try { hls.recoverMediaError(); } catch (_) {} }, delay);
          return;
        }
        tryNativeHlsFallback('媒体解码连续失败');
        return;
      }
      tryNativeHlsFallback('播放出错');
    });
    hls.loadSource(proxied);
    hls.attachMedia(v);
  } else if (isM3U8 && v.canPlayType('application/vnd.apple.mpegurl')) {
    v.src = proxied;
    v.addEventListener('loadedmetadata', onReady, { once: true });
    v.addEventListener('canplay', onReady, { once: true });
    v.addEventListener('playing', onReady, { once: true });
  } else {
    v.src = proxied;
    v.addEventListener('loadedmetadata', onReady, { once: true });
    v.addEventListener('canplay', onReady, { once: true });
    v.addEventListener('playing', onReady, { once: true });
  }

  v.addEventListener('error', () => {
    if (!P.active || P.switching) return;
    if (P.hls && isM3U8 && !nativeHlsTried && v.canPlayType('application/vnd.apple.mpegurl')) {
      tryNativeHlsFallback('播放源无法连接');
      return;
    }
    autoSwitchLine('播放源无法连接');
  }, { once: true });
}

function startWatchdog() {
  stopWatchdog();
  let lastTime = -1;
  let stale = 0;
  P.watchdog = setInterval(() => {
    if (!P.active || P.switching) return;
    const v = $('#video');
    if (v.paused || v.ended) { stale = 0; return; }
    if (v.readyState >= 2 && !$('#player-status').classList.contains('hidden')) {
      P.playbackStarted = true;
      setPlayerStatus(null);
    }
    if (v.currentTime === lastTime) stale++;
    else { stale = 0; lastTime = v.currentTime; }
    // P2P 磁力边下边播缓冲波动较大，不强制切回普通在线线路
    if (stale >= 6 && P.lines.length > 1 && !P.playingLocalCache && !P.p2pStreamId) {
      stale = 0;
      autoSwitchLine('播放卡住');
    }
    saveHistoryThrottled();
    reportPlaying(false);
  }, 1000);
}

// Linux 缺 GStreamer 插件时 WebKitGTK 播放管线起不来：启动时 Rust 侧检测到就推事件，这里记住并提示
function onGstMissing(data) {
  if (!data || !Array.isArray(data.missing) || !data.missing.length) return;
  S.gstMissing = data;
  const names = data.missing.map(m => m.element).join('、');
  toast('系统缺少 GStreamer 插件（' + names + '），视频可能无法播放，安装后需重启应用', 8000);
  console.warn('[gst:missing]', data.hint);
}

// 起播失败提示里追加的 GStreamer 诊断线索（仅 Linux 自检命中时非空）
function gstStallHint() {
  const g = S.gstMissing;
  if (!g || !Array.isArray(g.missing) || !g.missing.length) return '';
  return '。系统缺少 GStreamer 插件（' + g.missing.map(m => m.element).join('、') + '），请先安装 gst-plugins-good/bad/libav 后重启应用';
}

function matchEpisodeIndex(nextLine) {
  const currentEpName = P.lines[P.lineIndex] && P.lines[P.lineIndex].episodes[P.epIndex]
    ? P.lines[P.lineIndex].episodes[P.epIndex].name : '';
  let targetIndex = currentEpName ? nextLine.episodes.findIndex(e => e.name === currentEpName) : -1;
  if (targetIndex < 0 && currentEpName) {
    const num = (String(currentEpName).match(/[0-9]{1,4}/) || [])[0];
    if (num) {
      targetIndex = nextLine.episodes.findIndex(e => (String(e.name).match(/[0-9]{1,4}/) || [])[0] === num);
    }
  }
  if (targetIndex < 0) targetIndex = Math.min(P.epIndex, Math.max(0, nextLine.episodes.length - 1));
  return targetIndex;
}

async function autoSwitchLine(reason) {
  if (!P.active || P.switching) return;
  if (!P.lines || P.lines.length <= 1) {
    if (P.live) {
      setPlayerStatus('该频道暂无可用直播源，请刷新直播源或换台', false);
      toast('该频道暂无可用直播源，请刷新直播源或换台', 5000);
      return;
    }
    tryAutoMagnetPlay(P.title).then(async ok => {
      if (!ok) ok = await tryAutoPanFallback(P.title);
      if (!ok) {
        setPlayerStatus('无法播放：' + reason + gstStallHint(), false);
        toast('无法播放：' + reason + gstStallHint(), 6000);
      }
    });
    return;
  }
  P.failed.add(P.lineIndex);
  let candidates = P.lines.map((l, i) => ({ l, i })).filter(x => !P.failed.has(x.i)).sort((a, b) => ((a.l.speedMs > 0 ? a.l.speedMs : 999999) - (b.l.speedMs > 0 ? b.l.speedMs : 999999)));
  if (!candidates.length) {
    P.failed.clear();
    if (P.live) {
      setPlayerStatus('该频道所有直播源均不可用，请刷新直播源或换台', false);
      toast('该频道所有直播源均不可用，请刷新直播源或换台', 5000);
      return;
    }
    tryAutoMagnetPlay(P.title).then(async ok => {
      if (!ok) ok = await tryAutoPanFallback(P.title);
      if (!ok) {
        setPlayerStatus('所有线路都无法播放' + gstStallHint(), false);
        toast('所有线路都无法播放' + gstStallHint(), 6000);
      }
    });
    return;
  }

  // 自动并发探测候选直连线路，过滤死链并优先切到延迟最低的可用线路
  P.switching = true;
  if (API.probeLines && candidates.length > 1 && !(P.live && candidates[0].l.speedMs > 0)) {
    setPlayerStatus('当前线路异常，正在自动检测可用线路…');
    try {
      const probeBatch = [];
      for (const c of candidates.slice(0, 12)) {
        const epIdx = matchEpisodeIndex(c.l);
        const ep = c.l.episodes && c.l.episodes[epIdx];
        if (ep && ep.url && isPlayableUrl(ep.url)) {
          probeBatch.push({ index: c.i, url: ep.url, referer: c.l.referer || '' });
        }
      }
      if (probeBatch.length) {
        const pr = await API.probeLines(probeBatch);
        if (!P.active) { P.switching = false; return; }
        if (pr && pr.ok && Array.isArray(pr.results)) {
          for (const res of pr.results) {
            if (!res.playable) P.failed.add(res.index);
          }
          const best = pr.results.find(res => res.playable);
          if (best) {
            const picked = candidates.find(c => c.i === best.index);
            if (picked) {
              switchToCandidate(picked, reason);
              return;
            }
          }
          candidates = P.lines.map((l, i) => ({ l, i })).filter(x => !P.failed.has(x.i));
          if (!candidates.length) {
            P.switching = false;
            P.failed.clear();
            if (P.live) {
              setPlayerStatus('该频道所有直播源检测均不可用', false);
              toast('该频道所有直播源检测均不可用，请换台或刷新直播源', 5000);
              return;
            }
            let ok = await tryAutoMagnetPlay(P.title);
            if (!ok) ok = await tryAutoPanFallback(P.title);
            if (!ok) {
              setPlayerStatus('所有线路检测均不可播' + gstStallHint(), false);
              toast('所有线路检测均不可播' + gstStallHint(), 6000);
            }
            return;
          }
        }
      }
    } catch (_) {}
  }
  switchToCandidate(candidates[0], reason);
}

/** 切到指定候选线路，按集名/集号保持同一集与播放进度 */
function switchToCandidate(next, reason) {
  const targetIndex = matchEpisodeIndex(next.l);
  const position = $('#video').currentTime || 0;
  P.switching = true;
  setPlayerStatus('线路异常，正在切换线路…');
  toast('正在切换线路：' + (next.l.sourceName || '线路 ' + (next.i + 1)));
  setTimeout(async () => {
    try {
      await playEpisode(next.l, targetIndex, position);
    } finally {
      P.switching = false;
    }
  }, 80);
}

// ---------------------------------------------------------------- 卡顿自动换线路

const STUTTER_BURST_WINDOW_MS = 10000;
const STUTTER_BURST_COUNT = 2;
const STUTTER_TOTAL_WINDOW_MS = 90000;
const STUTTER_TOTAL_COUNT = 3;
const STUTTER_TOTAL_BUFFER_MS = 8000;
const STUTTER_BUFFER_RATIO = 0.35;
const STUTTER_SWITCH_COOLDOWN_MS = 30000;
const STUTTER_LINE_AVOID_MS = 60000;
const MAX_STUTTER_SWITCHES = 20;
const SEEK_WINDOW_MS = 10000;
const READY_GRACE_MS = 5000;
const NEAR_END_MS = 3000;

function resetStutterWatch() {
  P.stallEpisodes = [];
  P.bufferStartedAt = 0;
  P.playbackReady = false;
  P.sessionReadyAt = 0;
  P.lastSeekAt = 0;
  P.lastStutterSwitchAt = 0;
  P.stutterSwitchCount = 0;
  P.stutterGaveUp = false;
  P.stutteredAt = {};
}

/** 同一集切换线路：只重置本线路的抖动统计，保留冷却与切换次数 */
function beginLineWatch() {
  P.stallEpisodes = [];
  P.bufferStartedAt = 0;
  P.playbackReady = false;
  P.sessionReadyAt = 0;
  P.lastSeekAt = 0;
}

function isSeekWindowActive() {
  return P.lastSeekAt > 0 && Date.now() - P.lastSeekAt <= SEEK_WINDOW_MS;
}

function isNearPlaybackEnd() {
  const v = $('#video');
  const d = Number(v.duration) || 0;
  return d > 0 && v.currentTime > 0 && d - v.currentTime <= NEAR_END_MS / 1000;
}

/** 播放器进入/离开缓冲：只在真正播放过之后统计，起播阶段不参与抖动换线 */
function handleBufferState(waiting) {
  if (!P.active || P.live) return;
  const v = $('#video');
  if (waiting) {
    // 暂停、快进快退、片尾阶段的缓冲不算卡顿
    if (!P.playbackReady || v.paused || v.ended) return;
    if (isSeekWindowActive() || isNearPlaybackEnd()) return;
    P.bufferStartedAt = Date.now();
    // 10 秒内第二次缓冲：立即换线
    const now = Date.now();
    const recent = P.stallEpisodes.filter(e => now - e.end <= STUTTER_BURST_WINDOW_MS).length;
    if (recent + 1 >= STUTTER_BURST_COUNT) {
      requestStutterSwitch();
    }
  } else {
    if (P.bufferStartedAt) {
      const now = Date.now();
      if (now - P.bufferStartedAt >= 300) {
        P.stallEpisodes.push({ start: P.bufferStartedAt, end: now });
      }
      P.bufferStartedAt = 0;
      checkStutterRules();
    }
    if (!P.playbackReady) {
      P.playbackReady = true;
      P.sessionReadyAt = Date.now();
    }
  }
}

/** 90 秒内卡 3 次且累计缓冲 8 秒（或缓冲占比 35%）即换线 */
function checkStutterRules() {
  if (!P.active || P.live || P.stutterGaveUp || !P.playbackReady) return;
  if (isSeekWindowActive() || isNearPlaybackEnd()) return;
  const now = Date.now();
  if (P.sessionReadyAt && now - P.sessionReadyAt < READY_GRACE_MS) return;
  P.stallEpisodes = P.stallEpisodes.filter(e => now - e.end <= STUTTER_TOTAL_WINDOW_MS);
  const from = Math.max(P.sessionReadyAt || 0, now - STUTTER_TOTAL_WINDOW_MS);
  const recent = P.stallEpisodes.filter(e => e.start >= from);
  if (recent.length < STUTTER_TOTAL_COUNT) return;
  const total = recent.reduce((s, e) => s + Math.max(0, e.end - e.start), 0);
  const elapsed = Math.max(1000, now - from);
  const frequent = total >= STUTTER_TOTAL_BUFFER_MS;
  const heavy = total / elapsed >= STUTTER_BUFFER_RATIO;
  if (!frequent && !heavy) return;
  requestStutterSwitch();
}

/** 抖动换线：避开刚卡过的线路，30 秒内不再连续切换，全池都试过才判定片源问题 */
function requestStutterSwitch() {
  if (!P.active || P.live || P.switching || P.stutterGaveUp || P.playingLocalCache) return;
  if (!P.playbackReady || isSeekWindowActive() || isNearPlaybackEnd()) return;
  const now = Date.now();
  if (P.sessionReadyAt && now - P.sessionReadyAt < READY_GRACE_MS) return;
  if (now - P.lastStutterSwitchAt < STUTTER_SWITCH_COOLDOWN_MS) return;
  P.lastStutterSwitchAt = now;
  P.stallEpisodes = [];

  const line = P.lines[P.lineIndex];
  const skip = (l, i) => i === P.lineIndex || P.failed.has(i)
    || (P.stutteredAt[i] && now - P.stutteredAt[i] < STUTTER_LINE_AVOID_MS);
  const candidates = P.lines.map((l, i) => ({ l, i })).filter(x => !skip(x.l, x.i));
  if (P.stutterSwitchCount < MAX_STUTTER_SWITCHES && candidates.length) {
    P.stutterSwitchCount++;
    P.stutteredAt[P.lineIndex] = now;
    switchToCandidate(candidates[0], '线路卡顿');
    return;
  }
  // 整个线路池都卡过：停止自动切换，用会自动消失的轻提示，避免全屏遮罩一直盖住画面
  P.stutterGaveUp = true;
  setPlayerStatus(null);
  toast('当前片源普遍卡顿，可手动换线路');
}

// ---------------------------------------------------------------- 播放记录

function historyIdFor(name) {
  return normalizeTitle(name) || String(name || '');
}

/** 收藏身份：归一化片名，保证同一部剧不同站点/线路只算一个 */
function favoriteKeyOf(name) {
  return normalizeTitle(name) || String(name || '');
}

/** 同一部片只保留最新收藏（按收藏时间） */
function dedupeFavorites(list) {
  const map = new Map();
  for (const f of list || []) {
    if (!f) continue;
    const key = favoriteKeyOf(f.name) || f.id || '';
    if (!key) continue;
    const prev = map.get(key);
    if (!prev || (Number(f.updatedAt) || 0) > (Number(prev.updatedAt) || 0)) map.set(key, f);
  }
  return Array.from(map.values()).sort((a, b) => (Number(b.updatedAt) || 0) - (Number(a.updatedAt) || 0));
}

/** 该片在播放记录中的最新一条（跨站点按归一化片名匹配） */
function latestHistoryForFavorite(item) {
  const key = favoriteKeyOf(item && item.name);
  if (!key) return null;
  let best = null;
  for (const h of S.history) {
    if (!h) continue;
    const hk = historyIdFor(h.name || (h.video && h.video.name));
    if (hk !== key) continue;
    if (!best || (Number(h.updatedAt) || 0) > (Number(best.updatedAt) || 0)) best = h;
  }
  return best;
}

function favoriteProgressText(record) {
  const ep = record.epName || (Number(record.epIndex) >= 0 ? '第' + (Number(record.epIndex) + 1) + '集' : '');
  const pos = Number(record.position) || 0;
  if (pos > 0) return '看到 ' + fmtTime(pos) + (ep ? ' · ' + ep : '');
  return ep;
}

/** 按历史记录的线路/集数挑起始播放位置 */
function pickLineForRecord(record) {
  return lines => {
    let li = -1;
    if (record.lineFlag) li = lines.findIndex(l => l.flag === record.lineFlag);
    if (li < 0 && record.lineName) li = lines.findIndex(l => l.sourceName === record.lineName);
    if (li < 0) li = 0;
    const line = lines[li];
    let ei = -1;
    if (record.epName) ei = line.episodes.findIndex(ep => ep.name === record.epName);
    if (ei < 0) ei = Math.max(0, Math.min(Number(record.epIndex) || 0, Math.max(0, line.episodes.length - 1)));
    return { line, lineIndex: li, epIndex: ei };
  };
}

function saveHistoryNow(force) {
  if (!P.active || P.live) return;
  const v = $('#video');
  if (!P.video || !P.currentRaw) return;
  const line = P.lines[P.lineIndex];
  const ep = line && line.episodes[P.epIndex];
  const position = Number(v.currentTime) || 0;
  const duration = Number(v.duration) || 0;
  if (!position || (duration && position / duration > 0.97)) {
    if (!force) return;
  }
  const id = historyIdFor(P.title);
  const entry = {
    id,
    name: P.title,
    pic: (P.video && P.video.pic) || '',
    year: (P.video && P.video.year) || '',
    typeName: (P.video && P.video.typeName) || '',
    video: P.video ? {
      name: P.video.name, vodId: P.video.vodId, pic: P.video.pic, year: P.video.year,
      area: P.video.area, typeName: P.video.typeName, remarks: P.video.remarks,
      content: P.video.content, siteKey: P.video.siteKey, siteName: P.video.siteName,
      playFrom: P.video.playFrom || '', playUrl: P.video.playUrl || ''
    } : null,
    lineId: line ? line.id : '',
    lineName: line ? line.sourceName : '',
    lineFlag: line ? (line.flag || '') : '',
    epIndex: P.epIndex,
    epName: ep ? ep.name : '',
    epUrl: ep ? ep.url : P.currentRaw,
    position: Math.floor(position),
    duration: Math.floor(duration),
    updatedAt: Date.now()
  };
  S.history = S.history.filter(h => h.id !== id);
  S.history.unshift(entry);
  if (S.history.length > 1000) S.history.length = 1000;
  API.setState({ history: S.history });
  P.lastSave = Date.now();
}

function saveHistoryThrottled() {
  if (Date.now() - P.lastSave < 5000) return;
  saveHistoryNow(false);
  renderContinue();
}

async function hydrateHistoryFullLines(h, fullVideo, hydrateTok) {
  if (!API.aggregate || !fullVideo || !fullVideo.name) return;
  try {
    const r = await API.aggregate({ video: fullVideo, sources: fullVideo.sources || null, token: 0 });
    if (!P.active || P.live || P.historyHydrateToken !== hydrateTok) return;
    if (!r || !r.ok || !Array.isArray(r.lines) || !r.lines.length) return;
    if (r.video && typeof r.video === 'object') {
      P.video = { ...fullVideo, ...r.video };
    }
    const wantLineId = h.lineId || '';
    const wantLineName = h.lineName || '';
    const wantEpUrl = h.epUrl || '';
    const wantEpName = h.epName || '';

    let matchedLineIdx = -1;
    let matchedEpIdx = -1;

    // 1. 优先匹配原线路（id / 名称）且包含当前集
    if (wantLineId || wantLineName) {
      const idx = r.lines.findIndex(l => (wantLineId && l.id === wantLineId) || (wantLineName && l.sourceName === wantLineName));
      if (idx >= 0) {
        matchedLineIdx = idx;
        const eps = r.lines[idx].episodes || [];
        matchedEpIdx = eps.findIndex(e => (wantEpUrl && e.url === wantEpUrl) || (wantEpName && e.name === wantEpName));
      }
    }
    // 2. 退回按当前集 URL 或集名在所有线路中匹配
    if (matchedLineIdx < 0) {
      for (let i = 0; i < r.lines.length; i++) {
        const eps = r.lines[i].episodes || [];
        const ei = eps.findIndex(e => (wantEpUrl && e.url === wantEpUrl) || (wantEpName && e.name === wantEpName));
        if (ei >= 0) {
          matchedLineIdx = i;
          matchedEpIdx = ei;
          break;
        }
      }
    }
    if (matchedLineIdx < 0) matchedLineIdx = bestLineIndex(r.lines);
    const chosenLine = r.lines[matchedLineIdx];
    if (matchedEpIdx < 0 && chosenLine && Array.isArray(chosenLine.episodes)) {
      const wantNum = (String(wantEpName).match(/\d+/) || [])[0];
      if (wantNum) {
        matchedEpIdx = chosenLine.episodes.findIndex(e => ((String(e.name || '').match(/\d+/) || [])[0]) === wantNum);
      }
      if (matchedEpIdx < 0) matchedEpIdx = 0;
    }

    // 静默替换为完整线路与全集，不打断当前播放
    P.lines = r.lines;
    P.lineIndex = matchedLineIdx;
    P.epIndex = Math.max(0, matchedEpIdx);
    if (chosenLine) {
      $('#player-line-name').textContent = chosenLine.flag || chosenLine.sourceName || '默认线路';
    }
    renderLineDrawer();
    renderEpisodeDrawer(chosenLine);
  } catch (_) {}
}

function resumeHistory(h) {
  if (!h) return;
  const fullVideo = {
    ...(h.video || {}),
    name: h.name || (h.video && h.video.name) || '',
    pic: h.pic || (h.video && h.video.pic) || ''
  };
  // 云端同步来的记录没有具体播放地址，按站点/线路/集数即时重新解析
  if (!h.epUrl) {
    if (!fullVideo.siteKey && !fullVideo.name) {
      toast('记录不完整，请重新选择剧集');
      return;
    }
    const pick = pickLineForRecord(h);
    beginStreamingPlay(fullVideo, fullVideo.sources || null, { pick, startAt: Number(h.position) || 0 });
    return;
  }
  const line = {
    id: h.lineId || 'history',
    sourceName: h.lineName || '历史线路',
    flag: '历史',
    episodes: [{ name: h.epName || '正片', url: h.epUrl }],
    speedMs: 0,
    referer: ''
  };
  P.video = fullVideo;
  P.lines = [line];
  P.lineIndex = 0;
  const hydrateTok = (P.historyHydrateToken = (P.historyHydrateToken || 0) + 1);
  playEpisode(line, 0, h.position || 0);
  // 后台静默补齐全部线路与全集选集，不阻塞首帧续播
  hydrateHistoryFullLines(h, fullVideo, hydrateTok);
}

/** 收藏卡片播放：带历史记录时从上次线路/集数与进度继续 */
function playFavorite(item, record) {
  if (!record) return quickPlay(item, item.sources || null);
  return beginStreamingPlay(item, item.sources || null, {
    pick: pickLineForRecord(record),
    startAt: Math.max(0, Number(record.position) || 0)
  });
}

// ---------------------------------------------------------------- 弹幕

function stopDanmaku() {
  P.danmaku = [];
  P.danmakuSpawned = 0;
  P.danmakuItems = [];
  P.lastDanmakuTime = 0;
  if (P.danmakuRAF) { cancelAnimationFrame(P.danmakuRAF); P.danmakuRAF = null; }
  if (P.danmakuResizeHandler) {
    window.removeEventListener('resize', P.danmakuResizeHandler);
    P.danmakuResizeHandler = null;
  }
  const c = $('#danmaku-canvas');
  const ctx = c.getContext('2d');
  ctx.clearRect(0, 0, c.width, c.height);
}

async function loadDanmaku() {
  stopDanmaku();
  if (!S.prefs.danmakuEnabled) return;
  const line = P.lines[P.lineIndex];
  const ep = line && line.episodes[P.epIndex];
  if (!ep || !P.title) return;
  const r = await API.fetchDanmaku({ title: P.title, episode: ep.name });
  if (!P.active) return;
  if (!r.ok || !r.comments || !r.comments.length) return;
  P.danmaku = r.comments;
  P.danmakuSpawned = 0;
  P.danmakuItems = [];
  startDanmakuLoop();
  toast('已加载 ' + r.comments.length + ' 条弹幕');
}

function startDanmakuLoop() {
  const canvas = $('#danmaku-canvas');
  const ctx = canvas.getContext('2d');
  const size = Number(S.prefs.danmakuSize) || 20;
  const opacity = Number(S.prefs.danmakuOpacity) || 0.9;
  let last = performance.now();

  const resize = () => {
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.floor(canvas.clientWidth * dpr);
    canvas.height = Math.floor(canvas.clientHeight * dpr);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  };
  resize();
  P.danmakuResizeHandler = resize;
  window.addEventListener('resize', resize);

  const lanes = 13;
  const laneHeight = Math.max(size + 10, Math.floor((window.innerHeight - 150) / lanes));
  const speed = 90;

  const tick = now => {
    if (!P.active) return;
    const dt = Math.min(0.05, (now - last) / 1000);
    last = now;
    const v = $('#video');
    ctx.clearRect(0, 0, canvas.clientWidth, canvas.clientHeight);
    if (!P.danmakuOn || !S.prefs.danmakuEnabled) {
      P.danmakuRAF = requestAnimationFrame(tick);
      return;
    }
    const t = v.currentTime || 0;
    while (P.danmakuSpawned < P.danmaku.length && P.danmaku[P.danmakuSpawned].time <= t) {
      const d = P.danmaku[P.danmakuSpawned];
      if (d.time > t - 1.2) {
        P.danmakuItems.push({
          text: d.text,
          color: d.color || '#ffffff',
          lane: d.lane % lanes,
          x: canvas.clientWidth + 10,
          w: 0
        });
      }
      P.danmakuSpawned++;
    }
    if (t < (P.lastDanmakuTime || 0)) {
      P.danmakuSpawned = 0;
      P.danmakuItems = [];
    }
    P.lastDanmakuTime = t;

    ctx.font = size + 'px "Microsoft YaHei", sans-serif';
    ctx.globalAlpha = opacity;
    ctx.textBaseline = 'top';
    for (const item of P.danmakuItems) {
      if (!item.w) item.w = ctx.measureText(item.text).width;
      item.x -= speed * dt;
      const y = 70 + item.lane * laneHeight;
      ctx.lineWidth = 2;
      ctx.strokeStyle = 'rgba(0,0,0,0.45)';
      ctx.strokeText(item.text, item.x, y);
      ctx.fillStyle = item.color;
      ctx.fillText(item.text, item.x, y);
    }
    P.danmakuItems = P.danmakuItems.filter(i => i.x + i.w > -20);
    P.danmakuRAF = requestAnimationFrame(tick);
  };
  P.danmakuRAF = requestAnimationFrame(tick);
}

// ---------------------------------------------------------------- 播放器控件

function renderLineDrawer() {
  const box = $('#line-list');
  box.innerHTML = '';
  P.lines.forEach((line, i) => {
    const b = document.createElement('button');
    b.className = 'line-item' + (i === P.lineIndex ? ' active' : '');
    const speed = (line.speedMs && line.speedMs < 9999) ? Math.round(line.speedMs) + 'ms' : (P.failed && P.failed.has(i) ? '不可用' : '');
    b.innerHTML = `<b>${escapeHtml(line.sourceName || '线路')}</b><span>${escapeHtml(line.flag || '')} ${speed}</span>`;
    b.addEventListener('click', () => {
      $('#line-drawer').classList.add('hidden');
      const epName = P.lines[P.lineIndex]?.episodes[P.epIndex]?.name || '';
      // 先按集名精确匹配；失败再按集号匹配（不同源「第01集 / 01 / EP01」写法不一）
      let target = epName ? line.episodes.findIndex(e => e.name === epName) : -1;
      if (target < 0 && epName) {
        const num = (String(epName).match(/[0-9]{1,4}/) || [])[0];
        if (num) target = line.episodes.findIndex(e => (String(e.name).match(/[0-9]{1,4}/) || [])[0] === num);
      }
      if (target < 0) target = Math.min(P.epIndex, line.episodes.length - 1);
      const position = $('#video').currentTime || 0;
      P.failed.clear();
      // 手动换线路：重置自动换线放弃状态与计数
      P.stutterGaveUp = false;
      P.stutterSwitchCount = 0;
      P.lastStutterSwitchAt = 0;
      P.stutteredAt = {};
      playEpisode(line, target, position);
    });
    box.appendChild(b);
  });
}

function renderEpisodeDrawer(line) {
  const box = $('#ep-list');
  box.innerHTML = '';
  if (!line) return;
  line.episodes.forEach((ep, i) => {
    const b = document.createElement('button');
    b.className = 'ep' + (i === P.epIndex ? ' active' : '');
    b.textContent = ep.name;
    b.title = ep.name;
    b.addEventListener('click', () => {
      $('#ep-drawer').classList.add('hidden');
      P.failed.clear();
      playEpisode(line, i, 0);
    });
    box.appendChild(b);
  });
}

function armControlsHide() {
  const pl = $('#player');
  pl.classList.remove('idle');
  clearTimeout(P.hideTimer);
  P.hideTimer = setTimeout(() => {
    if (P.active && !$('#video').paused) pl.classList.add('idle');
  }, 3000);
}

function bindPlayerControls() {
  const pl = $('#player');
  const v = $('#video');
  pl.addEventListener('mousemove', armControlsHide);
  pl.addEventListener('click', e => {
    if (e.target.closest('.player-controls') || e.target.closest('.player-top') || e.target.closest('.drawer')) return;
    if ($('#video').paused) v.play().catch(() => {}); else v.pause();
  });

  $('#btn-play').addEventListener('click', () => {
    if (v.paused) v.play().catch(() => {}); else v.pause();
  });
  v.addEventListener('play', () => { $('#btn-play').textContent = '❚❚'; armControlsHide(); });
  v.addEventListener('pause', () => { $('#btn-play').textContent = '▶'; pl.classList.remove('idle'); });
  // 卡顿统计：waiting/playing 成对统计缓冲时长，seeking 标记快进快退窗口
  v.addEventListener('waiting', () => handleBufferState(true));
  v.addEventListener('playing', () => { P.playbackStarted = true; setPlayerStatus(null); handleBufferState(false); });
  v.addEventListener('seeking', () => { P.lastSeekAt = Date.now(); });
  v.addEventListener('seeked', () => { P.lastSeekAt = Date.now(); });
  v.addEventListener('timeupdate', () => {
    const d = Number(v.duration) || 0;
    $('#time-current').textContent = fmtTime(v.currentTime);
    $('#time-total').textContent = fmtTime(d);
    if (d > 0) $('#seek').value = String(Math.round((v.currentTime / d) * 1000));
    renderSeekVisuals();
  });
  $('#seek').addEventListener('input', () => {
    const d = Number(v.duration) || 0;
    if (d) v.currentTime = (Number($('#seek').value) / 1000) * d;
    renderSeekVisuals();
  });
  const seekWrap = $('#seek-wrap');
  const seekTip = $('#seek-tooltip');
  if (seekWrap && seekTip) {
    seekWrap.addEventListener('pointermove', e => {
      const d = Number(v.duration) || 0;
      if (!d) { seekTip.classList.add('hidden'); return; }
      const rect = seekWrap.getBoundingClientRect();
      const ratio = Math.max(0, Math.min(1, (e.clientX - rect.left) / Math.max(1, rect.width)));
      const sec = ratio * d;
      let inBuf = false;
      if (v.buffered && v.buffered.length) {
        for (let i = 0; i < v.buffered.length; i++) {
          if (sec >= v.buffered.start(i) && sec <= v.buffered.end(i)) { inBuf = true; break; }
        }
      }
      const pctPos = ratio * 100;
      const ranges = Array.isArray(P.cachedRanges) && P.cachedRanges.length
        ? P.cachedRanges
        : ((P.playingLocalCache || P.cacheStatus === 'ready') ? [[0, 100]] : (P.cacheProgress > 0 ? [[0, P.cacheProgress]] : []));
      const inCache = ranges.some(r => pctPos >= Number(r[0]) && pctPos <= Number(r[1]));
      const tag = inBuf ? '已缓冲' : (inCache ? '已离线缓存' : '未缓冲');
      seekTip.textContent = `${fmtTime(sec)} · ${tag}`;
      seekTip.style.left = `${(ratio * 100).toFixed(2)}%`;
      seekTip.classList.remove('hidden');
    });
    seekWrap.addEventListener('pointerleave', () => seekTip.classList.add('hidden'));
  }
  $('#btn-mute').addEventListener('click', () => {
    v.muted = !v.muted;
    $('#btn-mute').textContent = v.muted ? '静' : '音';
  });
  $('#volume').addEventListener('input', () => {
    v.volume = Number($('#volume').value);
    v.muted = v.volume === 0;
    $('#btn-mute').textContent = v.muted ? '静' : '音';
  });
  $('#btn-fullscreen').addEventListener('click', async () => {
    if (document.fullscreenElement) await document.exitFullscreen().catch(() => {});
    else await pl.requestFullscreen().catch(() => {});
  });
  $('#btn-prev').addEventListener('click', () => {
    if (P.epIndex > 0) { P.failed.clear(); playEpisode(P.lines[P.lineIndex], P.epIndex - 1, 0); }
    else toast('已经是第一集');
  });
  $('#btn-back30').addEventListener('click', () => {
    v.currentTime = Math.max(0, v.currentTime - 30);
    armControlsHide();
  });
  $('#btn-fwd30').addEventListener('click', () => {
    const d = Number(v.duration) || 0;
    v.currentTime = d ? Math.min(Math.max(0, d - 1), v.currentTime + 30) : v.currentTime + 30;
    armControlsHide();
  });
  $('#btn-next').addEventListener('click', () => {
    const line = P.lines[P.lineIndex];
    if (line && P.epIndex < line.episodes.length - 1) { P.failed.clear(); playEpisode(line, P.epIndex + 1, 0); }
    else toast('已经是最后一集');
  });
  $('#player-back').addEventListener('click', hidePlayer);
  const titleBtn = $('#player-title-btn');
  if (titleBtn) {
    titleBtn.addEventListener('click', () => {
      if (!P.active || P.live) return;
      const curName = String((P.video && P.video.name) || P.title || '').trim();
      if (!curName) return;
      const targetVideo = P.video && P.video.name ? { ...P.video } : { name: curName, pic: '' };
      const targetSources = targetVideo.sources || null;
      hidePlayer();
      openDetail(targetVideo, targetSources);
    });
  }
  $('#player-lines-btn').addEventListener('click', () => {
    $('#line-drawer').classList.toggle('hidden');
    $('#ep-drawer').classList.add('hidden');
    $('#cache-drawer').classList.add('hidden');
    const md = $('#magnet-drawer');
    if (md) md.classList.add('hidden');
  });
  const pmBtn = $('#player-magnet-btn');
  if (pmBtn) pmBtn.addEventListener('click', () => {
    const md = $('#magnet-drawer');
    if (!md) return;
    const willOpen = md.classList.contains('hidden');
    md.classList.toggle('hidden');
    $('#line-drawer').classList.add('hidden');
    $('#ep-drawer').classList.add('hidden');
    $('#cache-drawer').classList.add('hidden');
    if (willOpen) {
      const inp = $('#player-magnet-input');
      if (inp && !inp.value.trim()) inp.value = P.title || '';
      if (P.magnets && P.magnets.length) renderPlayerMagnetList(P.magnets);
      else if (inp && inp.value.trim()) searchPlayerMagnets(inp.value.trim());
    }
  });
  const pmSearchBtn = $('#player-magnet-search-btn');
  if (pmSearchBtn) pmSearchBtn.addEventListener('click', () => {
    const inp = $('#player-magnet-input');
    if (inp && inp.value.trim()) searchPlayerMagnets(inp.value.trim());
  });
  const pmInput = $('#player-magnet-input');
  if (pmInput) pmInput.addEventListener('keydown', e => {
    if (e.key === 'Enter' && pmInput.value.trim()) searchPlayerMagnets(pmInput.value.trim());
  });
  $('#player-eps-btn').addEventListener('click', () => {
    $('#ep-drawer').classList.toggle('hidden');
    $('#line-drawer').classList.add('hidden');
    $('#cache-drawer').classList.add('hidden');
    const md = $('#magnet-drawer');
    if (md) md.classList.add('hidden');
    renderEpisodeDrawer(P.lines[P.lineIndex]);
  });
  $('#player-cache-btn').addEventListener('click', () => {
    const cd = $('#cache-drawer');
    cd.classList.toggle('hidden');
    $('#line-drawer').classList.add('hidden');
    $('#ep-drawer').classList.add('hidden');
    if (!cd.classList.contains('hidden')) {
      const targetUrl = P.cacheSourceUrl || P.currentUrl || '';
      const displayUrl = P.p2pStreamId ? (P.currentRaw || targetUrl) : targetUrl;
      const inp = $('#cache-url-input');
      if (inp) inp.value = displayUrl;
      if (P.p2pStreamId && API.magnetStatus) {
        API.magnetStatus({ streamId: P.p2pStreamId }).then(updateCacheUI).catch(() => {});
      } else if (targetUrl && API.cacheStatus) {
        API.cacheStatus({ url: targetUrl }).then(updateCacheUI).catch(() => {});
      }
    }
  });
  $('#cache-save-btn').addEventListener('click', async () => {
    const targetUrl = P.cacheSourceUrl || P.currentUrl;
    if (!targetUrl || !API.cacheSave) return;
    const btn = $('#cache-save-btn');
    btn.disabled = true;
    try {
      const r = await API.cacheSave({ url: targetUrl, title: currentCacheTitle() });
      if (r && r.ok) toast('已保存到：' + r.path, 3500);
      else if (r && !r.canceled) toast(r.error || '保存失败');
    } catch (e) {
      toast('保存失败：' + (e.message || e));
    } finally {
      btn.disabled = false;
    }
  });
  $('#cache-retry-btn').addEventListener('click', () => {
    const targetUrl = P.cacheSourceUrl || P.currentUrl;
    if (targetUrl) startMediaCache(targetUrl);
  });
  $('#cache-copy-btn').addEventListener('click', async () => {
    const inp = $('#cache-url-input');
    const txt = (inp && inp.value) || P.cacheSourceUrl || P.currentRaw || P.currentUrl || '';
    if (!txt) { toast('暂无可复制的下载地址'); return; }
    const ok = await copyText(txt, '已复制下载地址');
    if (!ok) toast('复制失败，请手动选中输入框复制');
  });
  const cacheUrlInp = $('#cache-url-input');
  if (cacheUrlInp) {
    cacheUrlInp.addEventListener('click', async () => {
      const txt = cacheUrlInp.value || P.currentUrl || P.currentRaw || '';
      if (txt) await copyText(txt, P.p2pStreamId ? '已复制磁力链接' : '已复制下载地址');
    });
  }
  $('#player-danmaku-btn').addEventListener('click', () => {
    P.danmakuOn = !P.danmakuOn;
    $('#player-danmaku-btn').textContent = P.danmakuOn ? '弹幕' : '弹幕关';
    toast(P.danmakuOn ? '弹幕已开启' : '弹幕已关闭');
  });
  const subBtn = $('#player-sub-btn');
  if (subBtn) {
    subBtn.addEventListener('click', () => {
      const tracks = v.textTracks;
      if (!tracks || !tracks.length) { toast('暂无可用字幕'); return; }
      const cur = tracks[0].mode === 'showing';
      for (let i = 0; i < tracks.length; i++) {
        tracks[i].mode = cur ? 'disabled' : (i === 0 ? 'showing' : 'disabled');
      }
      subBtn.textContent = cur ? '字幕关' : '字幕开';
      toast(cur ? '已关闭字幕' : '已开启中文字幕');
    });
  }
  document.querySelectorAll('[data-close]').forEach(b => {
    b.addEventListener('click', () => $('#' + b.dataset.close).classList.add('hidden'));
  });
  v.addEventListener('ended', () => {
    saveHistoryNow(true);
    const line = P.lines[P.lineIndex];
    if (line && P.epIndex < line.episodes.length - 1) {
      P.failed.clear();
      playEpisode(line, P.epIndex + 1, 0);
    }
  });
  v.addEventListener('loadedmetadata', () => {
    $('#time-total').textContent = fmtTime(v.duration);
    renderSeekVisuals();
  });
  v.addEventListener('progress', () => {
    renderSeekVisuals();
  });
  document.addEventListener('keydown', e => {
    if (!P.active) return;
    if (e.target && (e.target.tagName === 'INPUT' || e.target.tagName === 'TEXTAREA')) return;
    if (e.code === 'Space') { e.preventDefault(); if (v.paused) v.play().catch(() => {}); else v.pause(); }
    else if (e.code === 'ArrowLeft') { v.currentTime = Math.max(0, v.currentTime - 10); armControlsHide(); }
    else if (e.code === 'ArrowRight') { v.currentTime = Math.min(v.duration || Infinity, v.currentTime + 10); armControlsHide(); }
    else if (e.key === 'f' || e.key === 'F') $('#btn-fullscreen').click();
    else if (e.key === 'Escape') {
      if (!$('#line-drawer').classList.contains('hidden')) $('#line-drawer').classList.add('hidden');
      else if (!$('#ep-drawer').classList.contains('hidden')) $('#ep-drawer').classList.add('hidden');
      else hidePlayer();
    }
  });
}

// ---------------------------------------------------------------- 直播

async function loadLive(force) {
  const loading = $('#live-loading');
  loading.classList.remove('hidden');
  $('#live-body').classList.add('hidden');
  loading.innerHTML = '<div class="spinner"></div><p>正在加载直播源…</p>';
  const r = await API.loadLive(force);
  if (!r.ok) {
    loading.innerHTML = `<div class="empty"><div class="empty-icon">!</div><p>${escapeHtml(r.error || '直播源加载失败')}</p><button class="btn ghost" id="live-retry">重试</button></div>`;
    const retry = $('#live-retry');
    if (retry) retry.addEventListener('click', () => loadLive(true));
    return;
  }
  S.live.groups = r.groups || [];
  S.live.group = S.live.groups[0]?.id || '';
  loading.classList.add('hidden');
  $('#live-body').classList.remove('hidden');
  $('#live-sub').textContent = S.live.groups.length + ' 个分组 · ' + S.live.groups.reduce((n, g) => n + g.items.length, 0) + ' 个频道';
  renderLiveGroups();
  renderLiveChannels();
  probeCurrentLiveGroup(false);
}

function renderLiveGroups() {
  const box = $('#live-group-list');
  box.innerHTML = '';
  S.live.groups.forEach(g => {
    const b = document.createElement('button');
    b.className = 'live-group' + (g.id === S.live.group ? ' active' : '');
    b.innerHTML = `<span style="color:inherit">${escapeHtml(g.title)}</span><span>${g.items.length}</span>`;
    b.addEventListener('click', () => {
      S.live.group = g.id;
      renderLiveGroups();
      renderLiveChannels();
      probeCurrentLiveGroup(false);
    });
    box.appendChild(b);
  });
}

function renderLiveChannels() {
  const group = S.live.groups.find(g => g.id === S.live.group);
  const box = $('#live-grid');
  box.innerHTML = '';
  if (!group) return;
  const filter = S.live.filter.trim().toLowerCase();
  const items = group.items
    .filter(c => !filter || c.title.toLowerCase().includes(filter))
    .slice()
    .sort((a, b) => {
      const ha = S.live.health[a.title];
      const hb = S.live.health[b.title];
      const ra = ha ? (ha.playable ? 0 : 2) : 1;
      const rb = hb ? (hb.playable ? 0 : 2) : 1;
      if (ra !== rb) return ra - rb;
      if (ra === 0 && ha.ms !== hb.ms) return (ha.ms || 9999) - (hb.ms || 9999);
      return 0;
    });
  if (!items.length) {
    box.innerHTML = '<div class="empty" style="grid-column:1/-1"><p>没有匹配的频道</p></div>';
    return;
  }
  for (const c of items) {
    const h = S.live.health[c.title];
    const div = document.createElement('div');
    div.className = 'channel' + (h && !h.playable ? ' dead' : '');
    let statusHtml = `${c.links.length} 条线路`;
    if (h) {
      statusHtml = h.playable
        ? `<span class="live-badge ok">可播 · ${Math.round(h.ms)}ms</span> · ${c.links.length}条`
        : `<span class="live-badge dead">不可用</span> · ${c.links.length}条`;
    }
    div.innerHTML = `<div class="ico">直播</div><div><strong>${escapeHtml(c.title)}</strong><span>${statusHtml}</span></div>`;
    div.addEventListener('click', () => playChannel(c));
    box.appendChild(div);
  }
}

let liveProbeListenerBound = false;
async function probeCurrentLiveGroup(force = false) {
  const group = S.live.groups.find(g => g.id === S.live.group);
  if (!group || !group.items || !group.items.length || !API.probeLiveChannels) return;
  if (!liveProbeListenerBound && window.__TAURI__?.event?.listen) {
    liveProbeListenerBound = true;
    window.__TAURI__.event.listen('live:probe-progress', ev => {
      const d = ev && ev.payload;
      if (!d || !d.title) return;
      S.live.health[d.title] = { playable: !!d.playable, ms: d.ms || 9999, bestIndex: d.bestIndex || 0, isM3u8: !!d.isM3u8 };
      if (d.probeId === S.live.probeToken) {
        renderLiveChannels();
      }
    });
  }
  const todo = force ? group.items : group.items.filter(c => !S.live.health[c.title]);
  if (!todo.length) {
    renderLiveChannels();
    return;
  }
  const token = ++S.live.probeToken;
  S.live.probing = true;
  const btn = $('#live-probe-btn');
  if (btn) { btn.disabled = true; btn.textContent = '检测中…'; }
  try {
    const r = await API.probeLiveChannels(todo.map(c => ({ title: c.title, links: c.links })), token);
    if (r && r.ok && Array.isArray(r.results)) {
      for (const d of r.results) {
        S.live.health[d.title] = { playable: !!d.playable, ms: d.ms || 9999, bestIndex: d.bestIndex || 0, isM3u8: !!d.isM3u8 };
      }
      if (token === S.live.probeToken) {
        const okCount = group.items.filter(c => S.live.health[c.title]?.playable).length;
        renderLiveChannels();
        if (force) toast(`检测完成：${okCount} / ${group.items.length} 个频道可播`);
      }
    }
  } finally {
    if (token === S.live.probeToken) S.live.probing = false;
    if (btn) { btn.disabled = false; btn.textContent = '自动检测可用性'; }
  }
}

async function playChannel(channel) {
  if (!channel || !channel.links || !channel.links.length) return;
  P.lines = channel.links.map((u, i) => ({
    id: 'live-' + channel.title + '-' + i,
    sourceName: '直播线路 ' + (i + 1),
    flag: channel.title,
    episodes: [{ name: '线路 ' + (i + 1), url: u }],
    speedMs: 0,
    referer: ''
  }));
  P.video = { name: channel.title, pic: '' };
  P.failed = new Set();
  P.switching = false;
  P.lineIndex = 0;
  P.epIndex = 0;
  P.live = true;
  showPlayer();
  P.title = channel.title;
  P.currentRaw = channel.links[0];
  $('#player-title-text').textContent = channel.title;
  $('#player-sub').textContent = '电视直播';
  $('#player-line-name').textContent = channel.links.length + ' 条线路';
  renderLineDrawer();
  renderEpisodeDrawer(P.lines[0]);

  if (API.probeLines && channel.links.length >= 1) {
    setPlayerStatus('正在测速筛选可用直播源…');
    try {
      const batch = channel.links.slice(0, 16).map((u, i) => ({ index: i, url: u, referer: '' }));
      const pr = await API.probeLines(batch);
      if (!P.active || !P.live || P.title !== channel.title) return;
      if (pr && pr.ok && Array.isArray(pr.results) && pr.results.length) {
        const resMap = new Map(pr.results.map(r => [r.index, r]));
        const okLines = [];
        const deadLines = [];
        P.lines.forEach((line, idx) => {
          const r = resMap.get(idx);
          if (r && r.playable) {
            okLines.push({ ...line, speedMs: r.ms || 1, isM3u8: !!r.isM3u8 });
          } else {
            deadLines.push({ ...line, speedMs: r ? r.ms : 9999 });
          }
        });
        okLines.sort((a, b) => (a.speedMs || 9999) - (b.speedMs || 9999));
        if (!okLines.length) {
          setPlayerStatus('当前频道暂无可用直播源，请换台或刷新直播源', false);
          toast('当前频道暂无可用直播源，请换台或刷新直播源', 5000);
          return;
        }
        P.lines = okLines.concat(deadLines);
        P.failed = new Set();
        for (let i = okLines.length; i < P.lines.length; i++) P.failed.add(i);
        P.lineIndex = 0;
        P.currentRaw = P.lines[0].episodes[0].url;
        $('#player-line-name').textContent = okLines.length + ' 条可用 / 共 ' + P.lines.length + ' 条';
        renderLineDrawer();
        renderEpisodeDrawer(P.lines[0]);
      }
    } catch (_) {}
  }

  setPlayerStatus('正在连接直播源…');
  loadMedia(P.lines[0].episodes[0].url, 0, P.lines[0]);
}

// ---------------------------------------------------------------- 片库

// 收藏页 Keep-Alive：数据与标签都没变时切入不重建
let libSig = null;
function libSignature() {
  return [S.favorites, S.favorites && S.favorites.length, S.favorites && S.favorites[0], S.history, S.history && S.history.length, S.history && S.history[0], S.libTab];
}
function libStale() {
  if (!libSig) return true;
  const now = libSignature();
  return now.some((v, i) => v !== libSig[i]);
}

function renderLibrary() {
  libSig = libSignature();
  const grid = $('#library-grid');
  grid.innerHTML = '';
  const favorites = dedupeFavorites(S.favorites);
  const history = dedupeHistory(S.history);
  const list = S.libTab === 'favorites' ? favorites : history;
  $('#library-sub').textContent = (S.libTab === 'favorites' ? favorites.length + ' 部收藏' : history.length + ' 条记录');
  const clearBtn = $('#library-clear');
  if (clearBtn) {
    clearBtn.textContent = S.libTab === 'favorites' ? '清空收藏' : '清空记录';
    clearBtn.classList.toggle('hidden', !list.length);
  }
  if (!list.length) {
    $('#library-empty').classList.remove('hidden');
    $('#library-empty').querySelector('p').textContent =
      S.libTab === 'favorites' ? '还没有收藏，去详情页点个收藏吧' : '还没有观看记录';
    return;
  }
  $('#library-empty').classList.add('hidden');
  for (const item of list) {
    if (S.libTab === 'favorites') {
      const record = latestHistoryForFavorite(item);
      const baseSub = [item.year, item.typeName].filter(Boolean).join(' · ');
      grid.appendChild(makeCard(item, {
        onClick: () => openDetail(item, item.sources || null),
        onPlay: () => playFavorite(item, record),
        play: true,
        onCast: () => openDeviceDialog(cardCastTarget(item, record)),
        sub: record ? (favoriteProgressText(record) || baseSub) : (item.remarks || baseSub),
        onRemove: () => {
          const key = favoriteKeyOf(item.name);
          S.favorites = S.favorites.filter(f => favoriteKeyOf(f.name) !== key);
          API.setState({ favorites: S.favorites });
          renderLibrary();
        }
      }));
    } else {
      const pct = item.duration ? (item.position / item.duration) * 100 : 0;
      grid.appendChild(makeCard(item, {
        onClick: () => resumeHistory(item),
        onCast: () => openDeviceDialog(cardCastTarget(item.video || { name: item.name, pic: item.pic }, item)),
        sub: item.epName || '',
        badge: fmtTime(item.position),
        progress: pct,
        play: true,
        onRemove: () => {
          S.history = S.history.filter(h => h.id !== item.id);
          API.setState({ history: S.history });
          renderLibrary();
          renderContinue();
        }
      }));
    }
  }
}

// ---------------------------------------------------------------- 账号与跨端投屏

const DEVICE_TYPE_LABELS = { mac: 'Mac', tv: 'TV', phone: '手机', win: 'Windows' };
let syncInfo = { id: '', name: '', type: 'win', username: '', loggedIn: false };

function deviceTypeLabel(type) {
  return DEVICE_TYPE_LABELS[type] || type || '设备';
}

async function refreshSyncUI() {
  // 服务器账号同步已移除
}

// 其它端的播放记录由主进程拉取后推过来，直接覆盖本地「继续观看」
function applySyncedHistory(list) {
  if (!Array.isArray(list)) return;
  S.history = list;
  renderContinue();
}

function applySyncedFavorites(list) {
  if (!Array.isArray(list)) return;
  S.favorites = dedupeFavorites(list);
  if (S.page === 'library') renderLibrary();
}

function onSyncUpdated(data) {
  if (!data) return;
  if (Array.isArray(data.favorites)) applySyncedFavorites(data.favorites);
  if (Array.isArray(data.history)) applySyncedHistory(data.history);
  if (data.status) {
    const el = $('#sync-status');
    if (el) el.textContent = data.status;
  }
}

async function pullHistory(silent) {
  try {
    const r = await API.syncPull();
    if (!r || !r.ok) return;
    applySyncedHistory(r.history);
    if (Array.isArray(r.favorites)) applySyncedFavorites(r.favorites);
    if (r.merged) {
      const el = $('#sync-status');
      if (el) el.textContent = '已同步 ' + r.merged + ' 条播放记录';
      if (!silent && !P.active) toast('已同步 ' + r.merged + ' 条播放记录');
    }
  } catch (_) {}
}

async function doSyncAuth(kind) {
  const username = $('#sync-username').value.trim();
  const password = $('#sync-password').value;
  if (!username || !password) { toast('请输入用户名和密码'); return; }
  $('#sync-status').textContent = kind === 'register' ? '正在注册…' : '正在登录…';
  const r = kind === 'register'
    ? await API.syncRegister({ username, password })
    : await API.syncLogin({ username, password });
  if (!r.ok) {
    $('#sync-status').textContent = r.error || '登录失败';
    toast(r.error || '登录失败');
    return;
  }
  $('#sync-password').value = '';
  $('#sync-status').textContent = '已登录，正在同步播放记录…';
  await refreshSyncUI();
  await pullHistory(false);
}

async function doSyncLogout() {
  await API.syncLogout();
  // 退出账号时清空本机播放记录与收藏，其它设置保留
  S.history = [];
  S.favorites = [];
  renderContinue();
  renderLibrary();
  $('#sync-status').textContent = '已退出登录';
  await refreshSyncUI();
}

let castTarget = null;

/** 从卡片/搜索结果构造投屏目标（接收端按 siteKey + vodId 自己解析线路） */
function cardCastTarget(item, record) {
  const v = item && Array.isArray(item.sources)
    ? (item.sources.find(s => s && s.vodId) || item.sources[0] || {})
    : (item || {});
  const rec = record || S.history.find(h => h.id === historyIdFor(v.name || (item && item.name)));
  const hv = (rec && rec.video) || {};
  return {
    name: v.name || (item && item.name) || (rec && rec.name) || '',
    pic: v.pic || (rec && rec.pic) || '',
    siteKey: v.siteKey || hv.siteKey || '',
    siteName: v.siteName || hv.siteName || '',
    vodId: v.vodId || hv.vodId || '',
    flag: (rec && (rec.lineFlag || rec.flag)) || '',
    episodeRemarks: (rec && rec.epName) || '',
    episodeIndex: rec ? (rec.epIndex || 0) : 0,
    // 本地历史 position 是秒，云端/下发协议用毫秒
    position: rec ? Math.floor((rec.position || 0) * 1000) : 0
  };
}

/** 详情页投屏：沿用当前线路、当前集与历史进度 */
function detailCastTarget() {
  const d = S.detail;
  if (!d || !d.lines.length) { toast('线路还在聚合中'); return null; }
  const line = d.lines[d.lineIndex];
  const ep = line && line.episodes[d.epIndex];
  if (!line || !ep) { toast('请先选择要播放的剧集'); return null; }
  const v = d.video || {};
  const hist = S.history.find(h => h.id === historyIdFor(v.name));
  return {
    name: v.name || '',
    pic: v.pic || '',
    siteKey: v.siteKey || '',
    siteName: v.siteName || line.sourceName || '',
    vodId: v.vodId || '',
    flag: line.flag || '',
    episodeRemarks: ep.name || '',
    episodeIndex: d.epIndex,
    position: Math.floor((hist && hist.position ? hist.position : 0) * 1000)
  };
}

function closeDeviceDialog() {
  $('#device-dialog').classList.add('hidden');
  castTarget = null;
}

async function openDeviceDialog(target) {
  // 不传参数时按详情页当前线路/集投屏；卡片投屏直接传入目标
  castTarget = target || detailCastTarget();
  if (!castTarget || !castTarget.name) return;
  const info = await API.deviceInfo().catch(() => null);
  if (info && !info.loggedIn) { castTarget = null; toast('请先在设置中登录同一账号'); return; }
  $('#device-list').innerHTML = '<div class="muted small">正在获取在线设备…</div>';
  $('#device-dialog').classList.remove('hidden');
  const r = await API.devicesList();
  if (!r.ok) {
    $('#device-list').innerHTML = `<div class="muted small">${escapeHtml(r.error || '获取设备失败')}</div>`;
    return;
  }
  const others = (r.devices || []).filter(dev => dev.id !== (info && info.id));
  if (!others.length) {
    $('#device-list').innerHTML = '<div class="muted small">没有其它在线设备。请确认其它端已登录同一账号并保持开启。</div>';
    return;
  }
  const box = $('#device-list');
  box.innerHTML = '';
  for (const dev of others) {
    const row = document.createElement('button');
    row.className = 'device-row';
    const playing = dev.playing && dev.playing.name
      ? '正在播放：' + dev.playing.name + (dev.playing.episode ? ' · ' + dev.playing.episode : '')
      : '空闲';
    row.innerHTML = `<span class="device-type">${escapeHtml(deviceTypeLabel(dev.type))}</span>
      <span class="device-main"><strong>${escapeHtml(dev.name || '未命名设备')}</strong><span>${escapeHtml(playing)}</span></span>`;
    row.addEventListener('click', () => sendToDevice(dev));
    box.appendChild(row);
  }
}

async function sendToDevice(dev) {
  const payload = castTarget;
  if (!payload || !payload.name) { toast('请先选择要播放的影片'); return; }
  closeDeviceDialog();
  const r = await API.remotePlay({ target: dev.id, payload });
  toast(r.ok ? ('已发送到 ' + (dev.name || '设备')) : (r.error || '发送失败'));
}

async function playRemotePayload(payload) {
  const p = payload || {};
  if (!p.name && !p.vodId) throw new Error('播放指令缺少影片信息');
  let video = {
    name: p.name || '', pic: p.pic || '', siteKey: p.siteKey || '',
    siteName: p.siteName || '', vodId: p.vodId || ''
  };
  let sources = null;
  if (!video.siteKey || !S.sites.some(s => s.key === video.siteKey)) {
    const r = await API.searchAll(p.name);
    const items = (r && r.items) || [];
    if (!items.length) throw new Error('本机没有找到该影片');
    // 必须同一部：先严格同名（季数一致），其次唯一一个模糊同名候选；绝不拿 items[0] 顶替
    let exact = items.find(it => normalizeTitle(it.name, true) === normalizeTitle(p.name, true));
    if (!exact) {
      const fuzzy = items.filter(it => sameFilmName(it.name, p.name));
      exact = fuzzy.length === 1 ? fuzzy[0] : null;
    }
    if (!exact) throw new Error('本机没有找到同名影片，已阻止播放其它作品');
    video = { ...video, ...exact, name: exact.name || video.name };
    sources = exact.sources || null;
  }
  // 和 mac 端一致：跳过详情页，优先播对方用的那条源线路；坏源在聚合池里自动切
  const pick = lines => {
    let li = -1;
    if (p.flag) li = lines.findIndex(l => l.flag === p.flag && (!p.siteName || l.sourceName === p.siteName));
    if (li < 0 && p.flag) li = lines.findIndex(l => l.flag === p.flag);
    if (li < 0) li = 0;
    const line = lines[li];
    let ei = -1;
    if (p.episodeRemarks) ei = line.episodes.findIndex(ep => ep.name === p.episodeRemarks);
    if (ei < 0) ei = Math.max(0, Math.min(Number(p.episodeIndex) || 0, Math.max(0, line.episodes.length - 1)));
    return { line, lineIndex: li, epIndex: ei };
  };
  const ok = await beginStreamingPlay(video, sources, {
    pick,
    startAt: Math.floor((Number(p.position) || 0) / 1000)
  });
  if (!ok) throw new Error('本机没有可用线路');
  toast('已接收来自其它设备的播放');
}

const remoteHandled = new Set();

async function handleRemoteCommand(cmd) {
  if (!cmd || !cmd.payload || !cmd.id) return;
  // 同一条投屏指令只执行一次；并立刻 ack，避免服务端在起播前每 2 秒重复下发造成反复重播
  if (remoteHandled.has(cmd.id)) return;
  remoteHandled.add(cmd.id);
  if (remoteHandled.size > 500) {
    const first = remoteHandled.values().next().value;
    remoteHandled.delete(first);
  }
  API.ackRemote(cmd.id);
  try {
    await playRemotePayload(cmd.payload);
  } catch (e) {
    toast('远程播放失败：' + e.message, 3500);
  }
}

let lastPlayingReport = 0;
function reportPlaying(force) {
  if (!API.reportPlaying) return;
  const now = Date.now();
  if (!force && now - lastPlayingReport < 4000) return;
  lastPlayingReport = now;
  if (!P.active || P.live || !P.video) { API.reportPlaying(null); return; }
  const line = P.lines[P.lineIndex];
  const ep = line && line.episodes[P.epIndex];
  API.reportPlaying({
    name: P.title || P.video.name || '',
    episode: ep ? ep.name : '',
    position: Math.floor((Number(($('#video') || {}).currentTime) || 0) * 1000)
  });
}

// ---------------------------------------------------------------- 设置

function renderMirrorList() {
  const box = $('#mirror-list');
  if (!box) return;
  box.innerHTML = '';
  const locked = !!S.prefs.exactConfigURL;
  const autoActive = !S.prefs.useCustomConfig && !locked;
  // 顶部预设项：自动——不锁定任何源，启动时自动遍历找第一个可用的
  const autoBtn = document.createElement('button');
  autoBtn.className = 'mirror-item' + (autoActive ? ' active' : '');
  autoBtn.innerHTML = `
    <span class="dot">${autoActive ? '●' : '○'}</span>
    <span class="mirror-label">自动</span>
    <span class="mirror-url">自动选择可用源，稳定可靠</span>
  `;
  autoBtn.addEventListener('click', () => switchMirror({ auto: true, label: '自动' }));
  box.appendChild(autoBtn);
  for (const m of S.mirrors) {
    // 仅在用户手动锁定某源时高亮具体镜像；自动模式下不高亮具体项
    const isActive = !S.prefs.useCustomConfig && locked && S.prefs.exactConfigURL === m.url;
    const btn = document.createElement('button');
    btn.className = 'mirror-item' + (isActive ? ' active' : '');
    btn.innerHTML = `
      <span class="dot">${isActive ? '●' : '○'}</span>
      <span class="mirror-label">${escapeHtml(m.label)}</span>
      <span class="mirror-url">${m.fallback ? '仅手动启用 · ' : ''}${escapeHtml(String(m.url || '').replace(/^https:\/\//, '').slice(0, 46))}</span>
    `;
    btn.addEventListener('click', () => switchMirror(m));
    box.appendChild(btn);
  }
}

async function switchMirror(m) {
  if (!m) return;
  const isAuto = !!m.auto;
  if (isAuto) {
    if (!S.prefs.useCustomConfig && !S.prefs.exactConfigURL) {
      toast('当前已是自动模式');
      return;
    }
  } else if (!S.prefs.useCustomConfig && S.prefs.exactConfigURL === m.url) {
    toast('当前已是该配置源');
    return;
  }
  S.prefs.useCustomConfig = false;
  toast('正在切换配置源…');
  const r = isAuto
    ? await API.loadConfig({ auto: true })
    : await API.loadConfig({ exactUrl: m.url, force: true });
  if (!r || !r.ok) {
    toast('切换失败：' + ((r && r.error) || '未知错误'));
    return;
  }
  // 同步本地选择状态，保证列表高亮正确（main 端已持久化）
  if (isAuto) {
    S.prefs.exactConfigURL = '';
  } else {
    S.prefs.exactConfigURL = m.url;
    // 兜底源不在自动轮换列表里，不写入镜像索引，避免自动模式从末尾越界
    if (!m.fallback) S.prefs.mirrorIndex = m.index;
  }
  if (r.warning) toast(r.warning);
  await refreshConfig(false);
  renderMirrorList();
  S.latestSiteKey = '';
  clearAggregateCategoryCache();
  loadHome();
  toast(isAuto ? '已切换到自动模式' : ('已切换到「' + (m.label || '配置源') + '」'));
}

function syncSettingsUI() {
  const selectedHomeMode = homeMode();
  document.querySelectorAll('input[name="home-mode"]').forEach(r => { r.checked = r.value === selectedHomeMode; });
  const mode = S.prefs.useCustomConfig ? 'custom' : 'mirror';
  document.querySelectorAll('input[name="config-mode"]').forEach(r => { r.checked = r.value === mode; });
  if ($('#custom-config-row')) $('#custom-config-row').style.opacity = S.prefs.useCustomConfig ? '1' : '0.6';
  if ($('#custom-config-url')) $('#custom-config-url').value = S.prefs.customConfigURL || '';
  const mirrorBox = $('#mirror-box');
  if (mirrorBox) mirrorBox.classList.toggle('hidden', !!S.prefs.useCustomConfig);
  if ($('#mirror-list')) renderMirrorList();
  syncOntopUI();
  const thrVal = String(S.prefs.cacheConcurrency || 8);
  if ($('#set-cache-threads')) $('#set-cache-threads').value = thrVal;
  if ($('#player-cache-threads')) $('#player-cache-threads').value = thrVal;
  $('#set-danmaku').checked = S.prefs.danmakuEnabled !== false;
  $('#set-danmaku-size').value = String(S.prefs.danmakuSize || 20);
  $('#set-danmaku-opacity').value = String(S.prefs.danmakuOpacity || 0.9);
  if ($('#set-preload-home')) $('#set-preload-home').checked = S.prefs.preloadHome !== false;
  if ($('#set-preload-pan')) $('#set-preload-pan').checked = S.prefs.preloadPan !== false;
  if ($('#set-preload-detail')) $('#set-preload-detail').checked = S.prefs.preloadDetail !== false;
  if ($('#set-preload-actor')) $('#set-preload-actor').checked = S.prefs.preloadActor !== false;
  if ($('#set-preload-covers')) $('#set-preload-covers').checked = S.prefs.preloadCovers !== false;
  if ($('#set-adult-filter')) $('#set-adult-filter').checked = S.prefs.adultFilter === true;
}

function bindPreloadSettings() {
  const map = [
    ['#set-preload-home', 'preloadHome', '首页预加载与封面预聚合'],
    ['#set-preload-pan', 'preloadPan', '网盘聚合预加载'],
    ['#set-preload-detail', 'preloadDetail', '详情页预聚合网盘与剧照'],
    ['#set-preload-actor', 'preloadActor', '演员头像与作品预加载'],
    ['#set-preload-covers', 'preloadCovers', '全局封面并发预缓存']
  ];
  for (const [sel, key, label] of map) {
    const el = $(sel);
    if (!el) continue;
    el.addEventListener('change', async () => {
      await savePrefs({ [key]: el.checked });
      toast(`${el.checked ? '已开启' : '已关闭'}${label}`);
    });
  }
  const adultChk = $('#set-adult-filter');
  if (adultChk) {
    adultChk.addEventListener('change', async () => {
      await savePrefs({ adultFilter: adultChk.checked });
      if (API.sourcesSave) await API.sourcesSave({ action: 'apply_enabled' });
      await refreshConfig(true);
      S.latestSiteKey = '';
      clearAggregateCategoryCache();
      toast(adultChk.checked ? '已开启：隐藏成人站点与特定聚合分类' : '已关闭：已展示成人站点与全部聚合分类');
      loadHome();
    });
  }
  const btn = $('#prewarm-all-covers-btn');
  if (btn) {
    btn.addEventListener('click', async () => {
      const pages = Math.max(1, Math.min(20, parseInt($('#prewarm-pages-input')?.value || '10', 10) || 10));
      const MAX_COVERS = 160;
      const statusEl = $('#prewarm-status-text');
      if ($('#prewarm-pages-input')) $('#prewarm-pages-input').value = String(pages);
      btn.disabled = true;
      if (statusEl) statusEl.textContent = `正在限流预热第 1~${pages} 页与网盘（上限 ${MAX_COVERS} 张）…`;
      toast(`正在后台限流预热前 ${pages} 页与网盘封面…`);
      try {
        const tid = S.aggregateTid || '电影';
        const urlSet = new Set();
        const [qh, pan] = await Promise.all([
          API.aggregateQuickHome ? API.aggregateQuickHome() : Promise.resolve(null),
          API.panList ? API.panList({ provider: 'all' }) : Promise.resolve(null)
        ]);
        for (const it of (qh && qh.list) || []) if (it && it.pic && urlSet.size < MAX_COVERS) urlSet.add(it.pic);
        for (const it of (pan && pan.items) || []) if (it && it.pic && urlSet.size < MAX_COVERS) urlSet.add(it.pic);
        for (let start = 1; start <= pages && urlSet.size < MAX_COVERS; start += 2) {
          const batch = [];
          for (let p = start; p < start + 2 && p <= pages; p++) {
            if (API.aggregateList) batch.push(API.aggregateList({ tid, page: p }).catch(() => null));
          }
          const results = await Promise.all(batch);
          for (const r of results) {
            for (const it of (r && r.list) || []) {
              if (it && it.pic && urlSet.size < MAX_COVERS) urlSet.add(it.pic);
            }
          }
          if (statusEl) statusEl.textContent = `已扫描至第 ${Math.min(start + 1, pages)}/${pages} 页 · 已收集 ${urlSet.size}/${MAX_COVERS} 张封面…`;
        }
        const urls = Array.from(urlSet).slice(0, MAX_COVERS);
        if (urls.length && API.prewarmCovers) await API.prewarmCovers(urls);
        if (statusEl) statusEl.textContent = `已完成预热（${urls.length} 张封面，磁盘上限 128MB 自动清理）`;
        toast(`预热完成：已写入 ${urls.length} 张封面（已限制上限防卡顿与爆盘）`);
      } catch (_) {
        if (statusEl) statusEl.textContent = '预热已触发';
        toast('预热已触发');
      } finally {
        btn.disabled = false;
      }
    });
  }
}

function bindSettings() {
  bindPreloadSettings();
  document.querySelectorAll('input[name="home-mode"]').forEach(r => {
    r.addEventListener('change', async () => {
      if (!r.checked) return;
      await savePrefs({ homeMode: r.value, doubanHome: r.value === 'douban' });
      clearAggregateCategoryCache();
      if (S.searchKeyword) {
        S.searchToken++;
        S.searchKeyword = '';
        S.searchItems = [];
        $('#search-input').value = '';
        $('#search-clear').classList.add('hidden');
        $('#search-section').classList.add('hidden');
        $('#search-empty').classList.add('hidden');
      }
      switchPage('home');
      renderContinue();
      await loadHome();
    });
  });
  document.querySelectorAll('input[name="config-mode"]').forEach(r => {
    r.addEventListener('change', () => {
      const custom = r.value === 'custom';
      savePrefs({ useCustomConfig: custom });
      if ($('#custom-config-row')) $('#custom-config-row').style.opacity = custom ? '1' : '0.6';
      if ($('#mirror-box')) $('#mirror-box').classList.toggle('hidden', custom);
      if ($('#mirror-list')) renderMirrorList();
    });
  });
  if ($('#custom-config-url')) $('#custom-config-url').addEventListener('change', () => {
    savePrefs({ customConfigURL: $('#custom-config-url').value.trim() });
  });
  if ($('#pick-config')) $('#pick-config').addEventListener('click', async () => {
    const p = await API.pickConfigFile();
    if (!p) return;
    if ($('#custom-config-url')) $('#custom-config-url').value = p;
    savePrefs({ useCustomConfig: true, customConfigURL: p });
    syncSettingsUI();
  });
  if ($('#reload-config')) $('#reload-config').addEventListener('click', async () => {
    const url = ($('#custom-config-url')?.value || '').trim();
    savePrefs({ customConfigURL: url });
    const ok = await refreshConfig(true);
    toast(ok ? '配置已重新加载' : '配置加载失败，请检查地址');
    if (ok) { S.latestSiteKey = ''; clearAggregateCategoryCache(); if ($('#mirror-list')) renderMirrorList(); loadHome(); }
  });
  const syncCacheThreads = async val => {
    const n = Math.max(1, Math.min(32, parseInt(val, 10) || 8));
    if ($('#set-cache-threads')) $('#set-cache-threads').value = String(n);
    if ($('#player-cache-threads')) $('#player-cache-threads').value = String(n);
    await savePrefs({ cacheConcurrency: n });
    toast(`已设置边看边缓存并发为 ${n} 线程`);
  };
  if ($('#set-cache-threads')) $('#set-cache-threads').addEventListener('change', e => syncCacheThreads(e.target.value));
  if ($('#player-cache-threads')) $('#player-cache-threads').addEventListener('change', e => syncCacheThreads(e.target.value));
  const miniBtn = $('#player-mini-btn');
  if (miniBtn) miniBtn.addEventListener('click', async () => {
    const isDesktop = !/Android|iPhone|iPad/i.test(navigator.userAgent || '');
    if (isDesktop && API.miniOpen && !$('#player').classList.contains('mini')) {
      const ok = await openExternalMiniPlayer();
      if (ok) return;
    }
    const isMini = !$('#player').classList.contains('mini');
    setMiniPlayer(isMini);
    toast(isMini ? '已切换为独立悬浮小窗，可拖动位置并继续浏览原界面' : '已还原全窗播放');
  });
  const pTop = document.querySelector('#player .player-top');
  if (pTop) {
    let dragging = false, sx = 0, sy = 0, ox = 0, oy = 0;
    pTop.addEventListener('pointerdown', e => {
      const pl = $('#player');
      if (!pl || !pl.classList.contains('mini')) return;
      if (e.target.closest('button, input, select')) return;
      dragging = true;
      const r = pl.getBoundingClientRect();
      sx = e.clientX; sy = e.clientY; ox = r.left; oy = r.top;
      pl.style.right = 'auto'; pl.style.bottom = 'auto';
      pl.style.left = ox + 'px'; pl.style.top = oy + 'px';
      pTop.setPointerCapture(e.pointerId);
    });
    pTop.addEventListener('pointermove', e => {
      if (!dragging) return;
      const pl = $('#player');
      const nx = Math.max(0, Math.min(window.innerWidth - 180, ox + (e.clientX - sx)));
      const ny = Math.max(0, Math.min(window.innerHeight - 100, oy + (e.clientY - sy)));
      pl.style.left = nx + 'px';
      pl.style.top = ny + 'px';
    });
    const endDrag = () => { dragging = false; };
    pTop.addEventListener('pointerup', endDrag);
    pTop.addEventListener('pointercancel', endDrag);
  }
  $('#top-ontop').addEventListener('click', toggleOntop);
  $('#player-ontop').addEventListener('click', toggleOntop);
  $('#set-danmaku').addEventListener('change', () => {
    savePrefs({ danmakuEnabled: $('#set-danmaku').checked });
  });
  $('#set-danmaku-size').addEventListener('change', () => savePrefs({ danmakuSize: Number($('#set-danmaku-size').value) }));
  $('#set-danmaku-opacity').addEventListener('change', () => savePrefs({ danmakuOpacity: Number($('#set-danmaku-opacity').value) }));
  $('#update-check').addEventListener('click', () => checkForUpdate(true));
  $('#update-download').addEventListener('click', downloadAppUpdate);
  $('#update-current').textContent = S.version;
  refreshSyncUI();
  $('#clear-history').addEventListener('click', () => {
    if (!confirm('确定清空全部观看历史？')) return;
    S.history = [];
    API.setState({ history: [] });
    renderContinue();
    renderLibrary();
    toast('观看历史已清空');
  });
  $('#clear-favorites').addEventListener('click', () => {
    if (!confirm('确定清空全部收藏？')) return;
    S.favorites = [];
    API.setState({ favorites: [] });
    renderLibrary();
    toast('收藏已清空');
  });
  bindTvboxSourcesAndPanSettings();
  bindPanPage();
}

let panActiveProvider = 'all';

function renderTvboxSourcesList(r) {
  const listEl = $('#tvbox-sources-list');
  const dirEl = $('#settings-sources-cache-dir');
  const ghEl = $('#set-gh-mirror-accel');
  const idleEl = $('#set-idle-cache');
  if (dirEl && r.cacheDir) dirEl.textContent = r.cacheDir;
  if (ghEl && typeof r.githubMirrorAccel === 'boolean') ghEl.checked = r.githubMirrorAccel;
  if (idleEl && typeof r.idleCacheEnabled === 'boolean') idleEl.checked = r.idleCacheEnabled;
  if (!listEl) return;
  const sources = Array.isArray(r.sources) ? r.sources : [];
  listEl.innerHTML = '';
  const frag = document.createDocumentFragment();
  for (const s of sources) {
    const row = document.createElement('div');
    row.className = 'tvbox-source-row';
    const stCls = s.lastStatus && String(s.lastStatus).includes('不可用') ? 'error'
      : (s.cached || s.lastStatus === '可用' || s.lastStatus === '已缓存' ? 'completed' : '');
    const meta = [
      s.group || '内置源',
      s.siteCount ? `${s.siteCount} 站` : '',
      s.lastLatencyMs ? `${s.lastLatencyMs}ms` : '',
      s.cached ? '已缓存' : ''
    ].filter(Boolean).join(' · ');
    row.innerHTML = `
      <div class="tvbox-source-left">
        <input type="checkbox" class="src-batch-chk" data-id="${escapeHtml(s.id || '')}" title="批量勾选" />
        <div class="tvbox-source-info">
          <div class="tvbox-source-title">
            <span>${escapeHtml(s.name || '未命名源')}</span>
            <span class="status-pill ${stCls}">${escapeHtml(s.lastStatus || '未检测')}</span>
            ${s.cached ? '<span class="status-pill completed">已缓存到本地</span>' : ''}
          </div>
          <div class="tvbox-source-url" title="${escapeHtml(s.url || '')}">${escapeHtml(meta)} · ${escapeHtml(s.url || '')}</div>
        </div>
      </div>
      <div class="tvbox-source-right">
        <input type="checkbox" class="switch src-enable-chk" data-id="${escapeHtml(s.id || '')}" ${s.enabled ? 'checked' : ''} title="启用/禁用此源" />
        ${s.builtin ? '' : `<button type="button" class="btn ghost small-btn src-del-btn" data-id="${escapeHtml(s.id || '')}">删除</button>`}
      </div>`;
    row.querySelector('.src-enable-chk').addEventListener('change', async e => {
      const enabled = e.target.checked;
      const res = await API.sourcesSave({ action: 'toggle', id: s.id, enabled });
      if (res && res.ok) {
        renderTvboxSourcesList(res);
        if (res.merged && res.merged.ok) {
          $('#brand-sub').textContent = res.merged.source || '';
          S.latestSiteKey = '';
          clearAggregateCategoryCache();
          loadHome();
        }
      }
    });
    const delBtn = row.querySelector('.src-del-btn');
    if (delBtn) {
      delBtn.addEventListener('click', async () => {
        const res = await API.sourcesSave({ action: 'delete', id: s.id });
        if (res && res.ok) {
          renderTvboxSourcesList(res);
          toast('已删除源');
        }
      });
    }
    frag.appendChild(row);
  }
  listEl.appendChild(frag);
}

async function refreshTvboxSourcesUI() {
  if (!API.sourcesList) return;
  try {
    const r = await API.sourcesList();
    if (r && r.ok) renderTvboxSourcesList(r);
  } catch (_) {}
}

async function refreshPanCookiesUI() {
  if (!API.panCookiesGet) return;
  try {
    const r = await API.panCookiesGet();
    if (!r || !r.ok || !r.cookies) return;
    document.querySelectorAll('.pan-cookie-input').forEach(inp => {
      const k = inp.dataset.pan;
      if (k && r.cookies[k] !== undefined) inp.value = r.cookies[k] || '';
    });
  } catch (_) {}
}

function bindTvboxSourcesAndPanSettings() {
  const pickFileBtn = $('#pick-source-file');
  if (pickFileBtn) pickFileBtn.addEventListener('click', async () => {
    const p = await API.pickConfigFile();
    if (p && $('#new-source-url')) $('#new-source-url').value = p;
  });
  const pickDirBtn = $('#pick-source-dir');
  if (pickDirBtn) pickDirBtn.addEventListener('click', async () => {
    if (!API.sourcesPickDir) return;
    const p = await API.sourcesPickDir();
    if (p && $('#new-source-url')) $('#new-source-url').value = p;
  });
  const addBtn = $('#add-source-btn');
  if (addBtn) addBtn.addEventListener('click', async () => {
    const url = ($('#new-source-url')?.value || '').trim();
    const name = ($('#new-source-name')?.value || '').trim();
    if (!url) { toast('请输入配置地址或选择本地文件/目录'); return; }
    const r = await API.sourcesSave({ action: 'add', url, name });
    if (r && r.ok) {
      if ($('#new-source-url')) $('#new-source-url').value = '';
      if ($('#new-source-name')) $('#new-source-name').value = '';
      renderTvboxSourcesList(r);
      toast('源已添加并合并生效');
      if (r.merged && r.merged.ok) {
        $('#brand-sub').textContent = r.merged.source || '';
        clearAggregateCategoryCache();
        loadHome();
      }
    } else {
      toast((r && r.error) || '添加失败');
    }
  });
  const copyDirBtn = $('#copy-sources-cache-dir');
  if (copyDirBtn) copyDirBtn.addEventListener('click', () => {
    const dir = $('#settings-sources-cache-dir')?.textContent?.trim();
    if (!dir || dir === '-') return;
    copyText(dir, '已复制本地源缓存目录：' + dir);
  });
  const cacheAllBtn = $('#cache-all-sources-btn');
  if (cacheAllBtn) cacheAllBtn.addEventListener('click', async () => {
    if (!API.sourcesCacheAll) return;
    toast('正在并发缓存全部源到本地…');
    const r = await API.sourcesCacheAll({ onlyEnabled: false });
    if (r && r.ok) {
      renderTvboxSourcesList(r);
      toast(`已缓存 ${r.cachedCount || 0} 个源到本地目录`);
    }
  });
  const ghChk = $('#set-gh-mirror-accel');
  if (ghChk) ghChk.addEventListener('change', async () => {
    if (!API.sourcesSave) return;
    await API.sourcesSave({ action: 'github_mirror_accel', enabled: ghChk.checked });
    toast(ghChk.checked ? '已开启 GitHub 镜像加速' : '已关闭 GitHub 镜像加速');
  });
  const idleChk = $('#set-idle-cache');
  if (idleChk) idleChk.addEventListener('change', async () => {
    if (!API.sourcesSave) return;
    await API.sourcesSave({ action: 'idle_cache', enabled: idleChk.checked });
    toast(idleChk.checked ? '已开启空闲自动缓存源到本地' : '已关闭空闲自动缓存');
  });
  const selAllBtn = $('#src-select-all');
  if (selAllBtn) selAllBtn.addEventListener('click', () => {
    document.querySelectorAll('.src-batch-chk').forEach(c => { c.checked = true; });
  });
  const selNoneBtn = $('#src-select-none');
  if (selNoneBtn) selNoneBtn.addEventListener('click', () => {
    document.querySelectorAll('.src-batch-chk').forEach(c => { c.checked = false; });
  });
  const selUsableBtn = $('#src-select-usable');
  if (selUsableBtn) selUsableBtn.addEventListener('click', () => {
    let count = 0;
    document.querySelectorAll('.tvbox-source-row').forEach(row => {
      const chk = row.querySelector('.src-batch-chk');
      const ok = !!row.querySelector('.status-pill.completed');
      if (chk) {
        chk.checked = ok;
        if (ok) count++;
      }
    });
    if (!count) toast('暂无已检测可用的源，请先点击「批量检测可用性」');
    else toast(`已勾选 ${count} 个经检测可用的源，可点击「批量开启选中」生效`);
  });
  const batchToggle = async enabled => {
    const ids = Array.from(document.querySelectorAll('.src-batch-chk:checked')).map(c => c.dataset.id).filter(Boolean);
    if (!ids.length) { toast('请先勾选要批量操作的源'); return; }
    const r = await API.sourcesSave({ action: 'batch_toggle', ids, enabled });
    if (r && r.ok) {
      renderTvboxSourcesList(r);
      toast(enabled ? `已批量开启 ${ids.length} 个源` : `已批量关闭 ${ids.length} 个源`);
      if (r.merged && r.merged.ok) {
        $('#brand-sub').textContent = r.merged.source || '';
        clearAggregateCategoryCache();
        loadHome();
      }
    }
  };
  const bEnBtn = $('#src-batch-enable');
  if (bEnBtn) bEnBtn.addEventListener('click', () => batchToggle(true));
  const bDisBtn = $('#src-batch-disable');
  if (bDisBtn) bDisBtn.addEventListener('click', () => batchToggle(false));
  const probeBtn = $('#src-probe-all');
  if (probeBtn) probeBtn.addEventListener('click', async () => {
    if (!API.sourcesProbe) return;
    toast('正在并发检测全部 TVBox 源可用性…');
    const r = await API.sourcesProbe({});
    if (r && r.ok) {
      renderTvboxSourcesList(r);
      toast('检测完成，已自动缓存可用源');
    }
  });
  const saveCookiesBtn = $('#save-pan-cookies');
  if (saveCookiesBtn) saveCookiesBtn.addEventListener('click', async () => {
    if (!API.panCookiesSet) return;
    const cookies = {};
    document.querySelectorAll('.pan-cookie-input').forEach(inp => {
      const k = inp.dataset.pan;
      if (k) cookies[k] = (inp.value || '').trim();
    });
    const r = await API.panCookiesSet(cookies);
    if (r && r.ok) toast('网盘 Cookies 已保存到本机');
  });
}

let panLoadToken = 0;

function panProviderLabelOf(id) {
  const hit = PAN_PROVIDERS.find(p => p.id === id);
  return hit ? hit.name : id;
}

let panShareModalState = { token: 0, item: null, data: null };

function closePanShareModal() {
  panShareModalState.token++;
  const m = $('#pan-share-modal');
  if (m) m.classList.add('hidden');
}

async function playPanCloudFile(shareCtx, file, epIndex = 0) {
  if (!API.panPlayShare || !shareCtx || !file) return;
  closePanShareModal();
  showPlayer();
  P.live = false;
  P.p2pTried = true;
  P.p2pStreamId = '';
  P.title = shareCtx.title || file.name || '网盘云播';
  P.currentRaw = shareCtx.shareUrl || '';
  $('#player-title-text').textContent = P.title;
  $('#player-sub').textContent = `${shareCtx.providerLabel || '网盘'}云播 · ${file.name || ''}`;
  $('#player-line-name').textContent = `${shareCtx.providerLabel || '网盘'}云播`;
  setPlayerStatus(`正在解析「${shareCtx.providerLabel || '网盘'}」原画直链…`);

  // 挂载同分享内全部剧集到播放器选集抽屉
  if (Array.isArray(shareCtx.files) && shareCtx.files.length > 0) {
    const panLine = {
      sourceName: `${shareCtx.providerLabel || '网盘'}云播`,
      flag: `${shareCtx.providerLabel || '网盘'}云播`,
      isPanCloud: true,
      episodes: shareCtx.files.map(f => ({
        name: f.name || '视频',
        url: shareCtx.shareUrl || 'pan://cloud',
        isPanCloudFile: true,
        panShareCtx: shareCtx,
        panFile: f
      }))
    };
    const baseLines = (P.lines || []).filter(l => !l.isPanCloud);
    baseLines.push(panLine);
    P.lines = baseLines;
    P.lineIndex = baseLines.length - 1;
    P.epIndex = Math.max(0, epIndex);
    renderLineDrawer();
    renderEpisodeDrawer(panLine);
  }

  try {
    const r = await API.panPlayShare({
      provider: shareCtx.provider,
      pwdId: shareCtx.pwdId,
      stoken: shareCtx.stoken,
      fid: file.fid,
      shareFidToken: file.shareFidToken || '',
      fileName: file.name || 'video.mp4'
    });
    if (!P.active) return;
    if (!r || !r.ok || !r.streamUrl) {
      const msg = (r && r.error) || '网盘直链解析失败';
      setPlayerStatus(msg, false);
      toast(msg, 3500);
      if (r && r.needLogin && API.panOpenLogin && shareCtx.provider) {
        API.panOpenLogin(shareCtx.provider);
      }
      return;
    }
    loadMedia(r.streamUrl, 0, {
      sourceName: `${r.providerLabel || '网盘'}云播`,
      flag: `${r.providerLabel || '网盘'}云播`,
      isLocalCache: true,
      fileName: r.fileName || file.name || ''
    });
    toast(`已开启${r.providerLabel || '网盘'}应用内原画云播`, 2400);
  } catch (e) {
    if (P.active) setPlayerStatus('网盘直链云播异常，请尝试外部打开', false);
  }
}

async function openPanShareModal(it) {
  if (!it || !it.panUrl) return;
  const modal = $('#pan-share-modal');
  if (!modal || !API.panListShare) {
    openPanResource(it, []);
    return;
  }
  const tok = ++panShareModalState.token;
  panShareModalState = { token: tok, item: it, data: null };
  $('#pan-share-title').textContent = it.name || '网盘分享详情';
  $('#pan-share-badges').innerHTML = `<span class="status-pill downloading">${escapeHtml(it.panLabel || '网盘')}</span>`
    + (it.panPwd ? `<span class="status-pill">提取码：${escapeHtml(it.panPwd)}</span>` : '');
  $('#pan-share-status').textContent = '正在解析网盘分享目录与链接有效性…';
  $('#pan-share-files').innerHTML = '<div class="loading-block"><div class="spinner"></div><p>正在获取分享内容…</p></div>';
  $('#pan-share-files-tip').textContent = '';
  const loginBtn = $('#pan-share-login-btn');
  if (loginBtn) loginBtn.classList.add('hidden');
  modal.classList.remove('hidden');

  const copyStr = it.panPwd ? `${it.panUrl} 提取码: ${it.panPwd}` : it.panUrl;
  $('#pan-share-open-btn').onclick = () => {
    copyText(copyStr, `已复制链接${it.panPwd ? '与提取码 ' + it.panPwd : ''}，正在外部打开…`);
    if (API.openExternal) API.openExternal(it.panUrl);
  };
  $('#pan-share-copy-btn').onclick = () => copyText(copyStr, `已复制${it.panLabel || '网盘'}链接${it.panPwd ? '与提取码 ' + it.panPwd : ''}`);
  $('#pan-share-refresh-btn').onclick = () => openPanShareModal(it);

  try {
    const r = await API.panListShare({ url: it.panUrl, pwd: it.panPwd || '' });
    if (tok !== panShareModalState.token) return;
    panShareModalState.data = r;
    const prov = (r && r.provider) || it.panProvider || '';
    const provLabel = (r && r.providerLabel) || it.panLabel || '网盘';
    const hasCookie = !!(r && r.hasCookie);
    const alive = r && r.alive !== false && r.ok !== false;

    const badges = [
      `<span class="status-pill downloading">${escapeHtml(provLabel)}</span>`,
      `<span class="status-pill ${alive ? 'completed' : 'error'}">${alive ? '链接有效' : '疑似失效/需验证'}</span>`,
      `<span class="status-pill ${hasCookie ? 'completed' : ''}">${hasCookie ? '已登录 Cookie' : '未登录'}</span>`
    ];
    if (it.panPwd) badges.push(`<span class="status-pill">提取码：${escapeHtml(it.panPwd)}</span>`);
    $('#pan-share-badges').innerHTML = badges.join('');

    if (loginBtn) {
      loginBtn.classList.toggle('hidden', hasCookie || !prov || prov === 'other');
      loginBtn.onclick = async () => {
        if (!API.panOpenLogin || !prov) return;
        const lr = await API.panOpenLogin(prov);
        if (lr && lr.ok) toast(`已打开「${provLabel}」登录窗，登录成功后将自动刷新本页`, 3200);
      };
    }

    if (!r || !r.ok) {
      $('#pan-share-status').textContent = (r && r.error) || '解析分享目录失败，可尝试外部浏览器打开';
      $('#pan-share-files').innerHTML = '<div class="muted small" style="padding:10px">未能列出分享文件，请点击上方「外部浏览器打开」查看。</div>';
      return;
    }

    if (r.title) $('#pan-share-title').textContent = r.title;
    const files = Array.isArray(r.files) ? r.files : [];
    if (r.canCloudPlay && files.length) {
      $('#pan-share-status').textContent = hasCookie
        ? `已解析 ${files.length} 个视频文件，点击下方「应用内云播」即可直接原画播放`
        : `已解析 ${files.length} 个视频文件；点击上方「一键扫码 / 登录网盘」后即可应用内直链云播`;
      $('#pan-share-files-tip').textContent = `共 ${files.length} 个视频`;
      const shareCtx = {
        provider: prov,
        providerLabel: provLabel,
        pwdId: r.pwdId,
        stoken: r.stoken,
        title: r.title || it.name || '',
        shareUrl: it.panUrl,
        files
      };
      const box = $('#pan-share-files');
      box.innerHTML = '';
      const frag = document.createDocumentFragment();
      files.forEach((f, idx) => {
        const row = document.createElement('div');
        row.className = 'pan-share-file-row';
        const qBadge = f.quality ? `<span class="status-pill downloading">${escapeHtml(f.quality)}</span>` : '';
        row.innerHTML = `
          <div class="pan-share-file-info">
            <div class="pan-share-file-name">${escapeHtml(f.name || '视频文件')}</div>
            <div class="pan-share-file-meta">${qBadge}${f.size ? `<span>${escapeHtml(f.size)}</span>` : ''}</div>
          </div>
          <button type="button" class="btn primary small-btn pan-cloud-play-btn">应用内云播</button>`;
        row.querySelector('.pan-cloud-play-btn').addEventListener('click', () => playPanCloudFile(shareCtx, f, idx));
        frag.appendChild(row);
      });
      box.appendChild(frag);
    } else if (r.canCloudPlay) {
      $('#pan-share-status').textContent = '该分享目录内暂未发现可直接播放的视频文件，可点击外部打开查看';
      $('#pan-share-files').innerHTML = '<div class="muted small" style="padding:10px">目录为空或仅包含压缩包/深层子目录。</div>';
    } else {
      $('#pan-share-status').textContent = `${provLabel}暂不支持应用内直链解析，已为您完成链接测活${r.pageTitle ? '（' + r.pageTitle + '）' : ''}，请点击「外部浏览器打开」观看`;
      $('#pan-share-files').innerHTML = '<div class="muted small" style="padding:10px">提示：目前夸克网盘与 UC 网盘支持应用内原生目录浏览与原画直链云播。</div>';
    }
  } catch (_) {
    if (tok !== panShareModalState.token) return;
    $('#pan-share-status').textContent = '解析异常，可直接点击「外部浏览器打开」';
    $('#pan-share-files').innerHTML = '';
  }
}

function openPanResource(it, configuredCookies) {
  if (!it || !it.panUrl) return;
  if ($('#pan-share-modal') && API.panListShare) {
    openPanShareModal(it);
    return;
  }
  const msg = it.panPwd ? `${it.panUrl} 提取码: ${it.panPwd}` : it.panUrl;
  const logged = Array.isArray(configuredCookies) && it.panProvider && configuredCookies.includes(it.panProvider);
  const tip = `已复制${it.panLabel || '网盘'}链接${it.panPwd ? '与提取码 ' + it.panPwd : ''}，正在打开${logged ? '' : '（未配置Cookie，可在右上角扫码登录）'}`;
  copyText(msg, tip);
  if (API.openExternal) API.openExternal(it.panUrl);
}

async function loadPanPage(keyword, opts = {}) {
  if (!API.panList) return;
  const tok = ++panLoadToken;
  const kw = String(keyword !== undefined ? keyword : ($('#pan-search-input')?.value || '')).trim();
  const force = !!opts.force;
  const grid = $('#pan-grid');
  const empty = $('#pan-empty');
  const sitesBar = $('#pan-sites-bar');
  const sumEl = $('#pan-summary');
  if (grid) grid.innerHTML = '<div class="loading-block" style="grid-column:1/-1"><div class="spinner"></div><p>正在聚合网盘资源…</p></div>';
  if (empty) empty.classList.add('hidden');
  try {
    const r = kw
      ? await API.panSearch({ keyword: kw, provider: panActiveProvider, force })
      : await API.panList({ provider: panActiveProvider, force });
    if (tok !== panLoadToken) return;
    if (!r || !r.ok) {
      if (grid) grid.innerHTML = '';
      if (empty) empty.classList.remove('hidden');
      return;
    }
    if (sitesBar && Array.isArray(r.sites)) {
      sitesBar.innerHTML = r.sites.slice(0, 20).map(s =>
        `<span class="hot-chip" title="${escapeHtml(s.api || '')}">${escapeHtml(s.providerLabel || '网盘')} · ${escapeHtml(s.name || s.key || '')}</span>`
      ).join('');
    }
    const items = r.items || [];
    const configured = Array.isArray(r.configuredCookies) ? r.configuredCookies : [];
    if (sumEl) {
      const ck = configured.length
        ? ` · 已登录: ${configured.map(panProviderLabelOf).join('、')}`
        : ' · 未配置网盘 Cookie';
      sumEl.textContent = `共 ${items.length} 条网盘资源${ck}`;
    }
    if (!items.length) {
      if (grid) grid.innerHTML = '';
      if (empty) empty.classList.remove('hidden');
      return;
    }
    renderGrid(grid, items, {
      play: true,
      titleOf: item => item.name,
      subOf: item => [item.panLabel, item.siteName, item.remarks].filter(Boolean).join(' · '),
      onClick: it => {
        if (it.isPanLink && it.panUrl) {
          openPanResource(it, configured);
          return;
        }
        openDetail(it, [it]);
      },
      onPlay: it => {
        if (it.isPanLink && it.panUrl) {
          openPanResource(it, configured);
          return;
        }
        quickPlay(it, [it]);
      }
    });
  } catch (_) {
    if (tok !== panLoadToken) return;
    if (grid) grid.innerHTML = '';
    if (empty) empty.classList.remove('hidden');
  }
}

function bindPanPage() {
  document.querySelectorAll('#pan-provider-chips .chip').forEach(ch => {
    ch.addEventListener('click', () => {
      document.querySelectorAll('#pan-provider-chips .chip').forEach(x => x.classList.remove('active'));
      ch.classList.add('active');
      panActiveProvider = ch.dataset.pan || 'all';
      loadPanPage();
    });
  });
  const sBtn = $('#pan-search-btn');
  if (sBtn) sBtn.addEventListener('click', () => loadPanPage());
  const rBtn = $('#pan-refresh-btn');
  if (rBtn) rBtn.addEventListener('click', () => loadPanPage(undefined, { force: true }));
  const sInp = $('#pan-search-input');
  if (sInp) sInp.addEventListener('keydown', e => {
    if (e.key === 'Enter') loadPanPage();
  });
  const openAuthBtn = $('#open-pan-auth-btn');
  if (openAuthBtn) openAuthBtn.addEventListener('click', () => switchPage('pan-auth'));
  const openAuthFromSettings = $('#open-pan-auth-from-settings');
  if (openAuthFromSettings) openAuthFromSettings.addEventListener('click', () => switchPage('pan-auth'));
  const authBackBtn = $('#pan-auth-back-btn');
  if (authBackBtn) authBackBtn.addEventListener('click', () => switchPage('pan'));
  const prevClose = $('#mag-prev-close');
  if (prevClose) prevClose.addEventListener('click', () => closeMagnetPreview(false));
  const prevModal = $('#magnet-preview-modal');
  if (prevModal) prevModal.addEventListener('click', e => { if (e.target.id === 'magnet-preview-modal') closeMagnetPreview(false); });
  const panShareClose = $('#pan-share-close');
  if (panShareClose) panShareClose.addEventListener('click', closePanShareModal);
  const panShareModal = $('#pan-share-modal');
  if (panShareModal) panShareModal.addEventListener('click', e => { if (e.target.id === 'pan-share-modal') closePanShareModal(); });
  document.querySelectorAll('#magnet-quality-chips .chip').forEach(ch => {
    ch.addEventListener('click', () => {
      document.querySelectorAll('#magnet-quality-chips .chip').forEach(x => x.classList.remove('active'));
      ch.classList.add('active');
      magnetFilterQuality = ch.dataset.mq || 'all';
      renderFilteredMagnetCards(S.magnetRawItems, S.magnetMediaInfo);
    });
  });
  const magSortSel = $('#magnet-sort-select');
  if (magSortSel) magSortSel.addEventListener('change', () => {
    magnetSortBy = magSortSel.value || 'default';
    renderFilteredMagnetCards(S.magnetRawItems, S.magnetMediaInfo);
  });
  const magPasteBtn = $('#magnet-paste-play-btn');
  if (magPasteBtn) magPasteBtn.addEventListener('click', async () => {
    let clip = '';
    try {
      if (navigator.clipboard && navigator.clipboard.readText) clip = (await navigator.clipboard.readText() || '').trim();
    } catch (_) {}
    if (clip && clip.startsWith('magnet:?')) {
      playMagnet({ magnet: clip, title: '剪贴板磁力云播' }, '剪贴板磁力云播');
      return;
    }
    const manual = window.prompt('请粘贴 magnet:? 磁力链接立即云播：', clip || '');
    const m = String(manual || '').trim();
    if (m.startsWith('magnet:?')) {
      playMagnet({ magnet: m, title: '自定义磁力云播' }, '自定义磁力云播');
    } else if (m) {
      toast('请输入以 magnet:? 开头的有效磁力链接');
    }
  });
  if (API.onPanCookieCaptured) {
    API.onPanCookieCaptured(ev => {
      if (!ev || !ev.provider) return;
      const inp = document.querySelector(`.pan-cookie-input[data-pan="${ev.provider}"]`);
      if (inp) inp.value = ev.cookie || '';
      if (S.page === 'pan-auth') renderPanAuthPage();
      toast(`已自动获取并保存「${PAN_PROVIDERS.find(p => p.id === ev.provider)?.name || ev.provider}」Cookie`, 3200);
      if (panShareModal && !panShareModal.classList.contains('hidden') && panShareModalState.item) {
        openPanShareModal(panShareModalState.item);
      }
      if (pendingPanAutoPlay && pendingPanAutoPlay.item && pendingPanAutoPlay.item.panProvider === ev.provider) {
        executePanPlay(pendingPanAutoPlay.item, pendingPanAutoPlay.title);
      }
    });
  }
}

const PAN_PROVIDERS = [
  { id: 'quark', name: '夸克网盘', hint: '支持 夸克App扫码 / 手机号短信验证码 / 淘宝·微信登录' },
  { id: 'aliyun', name: '阿里云盘', hint: '支持 阿里云盘App扫码 / 手机号短信验证码 / 支付宝·微信登录' },
  { id: 'uc', name: 'UC 网盘', hint: '支持 UC App扫码 / 手机号短信验证码登录' },
  { id: 'baidu', name: '百度网盘', hint: '支持 百度App扫码 / 短信验证码 / 微信 / QQ 登录' },
  { id: 'pan115', name: '115 网盘', hint: '支持 115 App扫码 / 手机号短信验证码登录' },
  { id: 'thunder', name: '迅雷云盘', hint: '支持 迅雷App扫码 / 短信验证码 / 微信 / QQ 登录' },
  { id: 'tianyi', name: '天翼云盘', hint: '支持 天翼App扫码 / 手机号短信验证码 / 微信 / QQ 登录' },
  { id: 'pikpak', name: 'PikPak', hint: '支持 邮箱 / 手机号 / Google / Telegram 登录' },
  { id: 'pan139', name: '移动云盘', hint: '支持 移动云盘扫码 / 手机号短信验证码登录' },
];

async function renderPanAuthPage() {
  const grid = $('#pan-auth-grid');
  if (!grid || !API.panCookiesGet) return;
  let cookies = {};
  try {
    const r = await API.panCookiesGet();
    if (r && r.ok && r.cookies) cookies = r.cookies;
  } catch (_) {}
  grid.innerHTML = '';
  const frag = document.createDocumentFragment();
  for (const p of PAN_PROVIDERS) {
    const val = (cookies[p.id] || '').trim();
    const card = document.createElement('div');
    card.className = 'pan-auth-card';
    card.innerHTML = `
      <div class="pan-auth-head">
        <strong>${escapeHtml(p.name)}</strong>
        <span class="status-pill ${val ? 'completed' : ''}">${val ? '已自动获取 Cookie' : '未配置'}</span>
      </div>
      <div class="pan-auth-hint">${escapeHtml(p.hint)}</div>
      <input type="text" class="text-input pan-auth-input" data-pan="${escapeHtml(p.id)}" value="${escapeHtml(val)}" placeholder="登录后自动填入，也可手动粘贴保存" />
      <div class="pan-auth-actions">
        <button type="button" class="btn primary small-btn pan-login-btn">扫码 / 短信 / 微信QQ登录</button>
        <button type="button" class="btn ghost small-btn pan-cap-btn">读取已登录Cookie</button>
        <button type="button" class="btn ghost small-btn pan-save-one-btn">保存</button>
        ${val ? '<button type="button" class="btn ghost small-btn pan-clear-one-btn">清空</button>' : ''}
      </div>`;
    card.querySelector('.pan-login-btn').addEventListener('click', async () => {
      if (!API.panOpenLogin) return;
      const res = await API.panOpenLogin(p.id);
      if (res && res.ok) {
        toast(`已打开「${p.name}」官方登录窗口，登录成功后将自动抓取 Cookie 并关闭窗口`, 3500);
      } else {
        toast((res && res.error) || '打开登录窗口失败');
      }
    });
    card.querySelector('.pan-cap-btn').addEventListener('click', async () => {
      if (!API.panCaptureCookies) return;
      const res = await API.panCaptureCookies(p.id);
      if (res && res.ok) {
        card.querySelector('.pan-auth-input').value = res.cookie || '';
        renderPanAuthPage();
        toast(`已成功读取「${p.name}」Cookie`);
      } else {
        toast((res && res.error) || '读取失败');
      }
    });
    card.querySelector('.pan-save-one-btn').addEventListener('click', async () => {
      const nv = card.querySelector('.pan-auth-input').value.trim();
      const next = { ...cookies, [p.id]: nv };
      await API.panCookiesSet(next);
      cookies = next;
      const sInp = document.querySelector(`.pan-cookie-input[data-pan="${p.id}"]`);
      if (sInp) sInp.value = nv;
      renderPanAuthPage();
      toast(`已保存「${p.name}」Cookie`);
    });
    const clrBtn = card.querySelector('.pan-clear-one-btn');
    if (clrBtn) {
      clrBtn.addEventListener('click', async () => {
        const next = { ...cookies, [p.id]: '' };
        await API.panCookiesSet(next);
        cookies = next;
        const sInp = document.querySelector(`.pan-cookie-input[data-pan="${p.id}"]`);
        if (sInp) sInp.value = '';
        renderPanAuthPage();
        toast(`已清空「${p.name}」Cookie`);
      });
    }
    frag.appendChild(card);
  }
  grid.appendChild(frag);
}

function itemTitleOf(it) {
  return (it && it.title) || 'BT';
}

let magPreviewState = { token: 0, item: null, preloaded: null, timer: null, probeVideo: null };

function closeMagnetPreview(keepPlaying = false) {
  magPreviewState.token++;
  if (magPreviewState.timer) { clearInterval(magPreviewState.timer); magPreviewState.timer = null; }
  if (magPreviewState.probeVideo) {
    try { magPreviewState.probeVideo.pause(); magPreviewState.probeVideo.src = ''; } catch (_) {}
    magPreviewState.probeVideo = null;
  }
  if (!keepPlaying && magPreviewState.preloaded && magPreviewState.preloaded.streamId && API.magnetPauseStream) {
    const sid = magPreviewState.preloaded.streamId;
    if (P.p2pStreamId !== sid) {
      API.magnetPauseStream({ streamId: sid }).catch(() => {});
    }
  }
  const m = $('#magnet-preview-modal');
  if (m) m.classList.add('hidden');
}

function playPreloadedMagnet(item, pre, startAt = 0) {
  const info = S.magnetMediaInfo || {};
  closeMagnetPreview(true);
  if (pre && pre.ok && pre.streamUrl) {
    showPlayer();
    P.live = false;
    P.p2pTried = true;
    P.title = item.title || info.title || 'P2P 秒播';
    P.currentRaw = item.magnet;
    P.p2pStreamId = pre.streamId || '';
    attachP2pFilesLine(item, pre);
    $('#player-title-text').textContent = P.title;
    $('#player-sub').textContent = `P2P 预加载毫秒播 · ${item.size || ''}`;
    $('#player-line-name').textContent = 'P2P磁力';
    loadMedia(pre.streamUrl, startAt, { sourceName: 'P2P磁力', flag: 'P2P', isP2P: true, fileName: pre.fileName || '', subtitles: pre.subtitles || [] });
  } else {
    playMagnet(item, item.title);
  }
}

function captureBtPreviewFrames(streamUrl, tok, item, pre) {
  const box = $('#mag-prev-frames');
  if (!box) return;
  const v = document.createElement('video');
  v.muted = true;
  v.preload = 'metadata';
  v.crossOrigin = 'anonymous';
  v.src = streamUrl;
  magPreviewState.probeVideo = v;

  const ratios = [0.05, 0.25, 0.52, 0.78];
  const slots = Array.from(box.querySelectorAll('.mag-prev-frame'));

  let capturedCount = 0;
  v.addEventListener('error', () => {
    const tip = $('#mag-prev-frames-tip');
    if (tip && tok === magPreviewState.token) {
      tip.textContent = '该封装/编码暂不支持预览截帧，可直接点击「立即毫秒开播」尝试播放';
    }
  }, { once: true });

  v.addEventListener('loadedmetadata', async () => {
    if (tok !== magPreviewState.token) return;
    const dur = Number.isFinite(v.duration) && v.duration > 5 ? v.duration : 120;
    const canvas = document.createElement('canvas');
    canvas.width = 320;
    canvas.height = 180;
    const ctx = canvas.getContext('2d');
    for (let idx = 0; idx < ratios.length; idx++) {
      if (tok !== magPreviewState.token) return;
      const targetSec = Math.max(1, Math.floor(dur * ratios[idx]));
      await new Promise(resolve => {
        let done = false;
        const finish = () => { if (!done) { done = true; resolve(); } };
        const tmo = setTimeout(finish, 2600);
        v.onseeked = () => {
          clearTimeout(tmo);
          try {
            if (ctx) {
              ctx.drawImage(v, 0, 0, canvas.width, canvas.height);
              const dataUrl = canvas.toDataURL('image/jpeg', 0.78);
              const slot = slots[idx];
              if (slot && dataUrl && dataUrl.length > 500) {
                const mm = String(Math.floor(targetSec / 60)).padStart(2, '0');
                const ss = String(targetSec % 60).padStart(2, '0');
                slot.innerHTML = `<img src="${dataUrl}" alt="帧${idx + 1}" /><span class="ts">${mm}:${ss}</span>`;
                slot.onclick = () => playPreloadedMagnet(item, pre, targetSec);
                capturedCount++;
              }
            }
          } catch (_) {}
          finish();
        };
        try { v.currentTime = targetSec; } catch (_) { clearTimeout(tmo); finish(); }
      });
    }
    const tip = $('#mag-prev-frames-tip');
    if (tip && tok === magPreviewState.token) {
      tip.textContent = capturedCount > 0
        ? `已生成 ${capturedCount} 张实况预览截图（点击画面直接从该时间起播）`
        : '预加载已就绪，点击「立即毫秒开播」即可开始播放';
    }
  }, { once: true });
}

async function openMagnetPreview(item) {
  if (!item || !item.magnet) return;
  const tok = ++magPreviewState.token;
  if (magPreviewState.timer) { clearInterval(magPreviewState.timer); magPreviewState.timer = null; }
  magPreviewState = { token: tok, item, preloaded: null, timer: null, probeVideo: null };
  const modal = $('#magnet-preview-modal');
  if (!modal) { playMagnet(item, item.title); return; }
  const info = S.magnetMediaInfo || {};
  const rawCover = item.cover || info.cover || '';
  const cover = rawCover ? coverUrl(rawCover, '', item.title || info.title || '') : '';
  const posterBox = $('#mag-prev-poster');
  if (posterBox) {
    const fb = makeThumbFallbackHtml(info.title || item.title, item.quality || 'PREVIEW', 'magnet-thumb-gen');
    posterBox.innerHTML = cover
      ? `<img src="${escapeHtml(cover)}" alt="" referrerpolicy="no-referrer" /><div class="poster-fallback hidden"></div>`
      : fb;
    const prevImg = posterBox.querySelector('img');
    if (prevImg) {
      prevImg.addEventListener('error', () => {
        posterBox.innerHTML = fb;
      });
    }
  }
  $('#mag-prev-title').textContent = item.title || '';
  $('#mag-prev-meta').textContent = [item.quality, item.size, `做种 ${Number(item.seeders || 0)}`, item.source].filter(Boolean).join(' · ');
  $('#mag-prev-summary').textContent = item.summary || info.summary || '正在为您预加载片源元数据与首段缓冲，准备就绪后即可毫秒级播放…';
  $('#mag-prev-bar').style.width = '12%';
  $('#mag-prev-status').textContent = '正在连接 P2P 节点并开启后台预加载…';
  const framesBox = $('#mag-prev-frames');
  if (framesBox) {
    framesBox.innerHTML = ['5%', '25%', '52%', '78%'].map((p, i) =>
      `<div class="mag-prev-frame">截帧 ${i + 1} (${p})</div>`
    ).join('');
  }
  const tip = $('#mag-prev-frames-tip');
  if (tip) tip.textContent = '预加载就绪后自动截取多张画面（点击可直达对应时间播放）';
  modal.classList.remove('hidden');

  $('#mag-prev-play').onclick = () => playPreloadedMagnet(item, magPreviewState.preloaded, 0);
  $('#mag-prev-dl').onclick = () => addMagnetOffline(item, item.title);
  $('#mag-prev-copy').onclick = () => copyText(item.magnet, '已复制磁力链接');
  const copyStreamBtn = $('#mag-prev-copy-stream');
  if (copyStreamBtn) copyStreamBtn.classList.add('hidden');
  const filesWrap = $('#mag-prev-files-wrap');
  const filesList = $('#mag-prev-files-list');
  if (filesWrap) filesWrap.classList.add('hidden');
  if (filesList) filesList.innerHTML = '';

  if (!API.magnetPlay) return;
  try {
    const pr = await API.magnetPlay({ magnet: item.magnet, title: item.title || info.title || '' });
    if (tok !== magPreviewState.token) return;
    if (pr && pr.ok && pr.streamUrl) {
      magPreviewState.preloaded = pr;
      $('#mag-prev-bar').style.width = '65%';
      $('#mag-prev-status').textContent = `已就绪（${pr.fileName || '主视频'}）· 正在后台持续缓冲，点击「立即毫秒开播」秒起播`;
      if (copyStreamBtn) {
        copyStreamBtn.classList.remove('hidden');
        copyStreamBtn.onclick = () => copyText(pr.streamUrl, '已复制本地 HTTP 流地址，可直接拖入 PotPlayer / VLC / IINA 播放');
      }
      if (filesWrap && filesList && Array.isArray(pr.files) && pr.files.length > 1) {
        const cntEl = $('#mag-prev-files-count');
        if (cntEl) cntEl.textContent = `共 ${pr.files.length} 个视频`;
        const ffrag = document.createDocumentFragment();
        for (const f of pr.files) {
          const row = document.createElement('div');
          row.className = 'pan-share-file-row';
          const shortName = String(f.name || '').split(/[\\/]/).pop() || f.name;
          row.innerHTML = `
            <div class="pan-share-file-info">
              <div class="pan-share-file-name">${escapeHtml(shortName)}</div>
              <div class="pan-share-file-meta"><span>${escapeHtml(f.size || '')}</span></div>
            </div>
            <button type="button" class="btn primary small-btn">播这集</button>`;
          row.querySelector('button').addEventListener('click', () => {
            closeMagnetPreview(true);
            playMagnet({ ...item, fileId: f.id, size: f.size || item.size }, shortName);
          });
          ffrag.appendChild(row);
        }
        filesList.appendChild(ffrag);
        filesWrap.classList.remove('hidden');
      }
      captureBtPreviewFrames(pr.streamUrl, tok, item, pr);
      if (API.magnetStatus) {
        magPreviewState.timer = setInterval(async () => {
          if (tok !== magPreviewState.token) { clearInterval(magPreviewState.timer); return; }
          try {
            const st = await API.magnetStatus({ streamId: pr.streamId });
            if (st && st.ok) {
              const pct = Math.max(15, Math.min(100, Number(st.progress) || 0));
              $('#mag-prev-bar').style.width = pct + '%';
              const spd = st.speedMbps ? `${Number(st.speedMbps).toFixed(2)} MB/s` : '预热中';
              const peerNum = Number(st.peers || 0);
              const extraFiles = Array.isArray(pr.files) && pr.files.length > 1 ? ` · 共 ${pr.files.length} 集` : '';
              $('#mag-prev-status').textContent = `预加载中 ${pct}% · ${spd} · 节点 ${peerNum}${extraFiles}（随时可毫秒开播）`;
            }
          } catch (_) {}
        }, 900);
      }
    } else {
      $('#mag-prev-status').textContent = '预加载等待节点响应：' + ((pr && pr.error) || '可点击立即播放重试');
    }
  } catch (e) {
    if (tok === magPreviewState.token) $('#mag-prev-status').textContent = '预加载异常，可直接点击「立即毫秒开播」';
  }
}

// ---------------------------------------------------------------- 页面切换

const pageScroll = {};

function updateNavBackBtn() {
  const btn = $('#nav-back-btn');
  if (!btn) return;
  const canBack = P.active || !!S.detail || !!S.searchKeyword || S.page !== 'home' || (S.currentPage || 1) > 1 || (S.aggregatePage || 1) > 1 || (S.doubanPage || 1) > 1;
  btn.classList.toggle('hidden', !canBack);
}

function pushNavStep() {
  try {
    if (window.history && window.history.pushState) {
      window.history.pushState({ syc: Date.now() }, '');
    }
  } catch (_) {}
}

function goBack() {
  if (P.active) {
    const openDrawer = ['#line-drawer', '#ep-drawer', '#cache-drawer', '#magnet-drawer', '#pan-login-drawer'].find(sel => $(sel) && !$(sel).classList.contains('hidden'));
    if (openDrawer) { $(openDrawer).classList.add('hidden'); return true; }
    hidePlayer();
    updateNavBackBtn();
    return true;
  }
  if (S.detail) {
    closeDetail();
    updateNavBackBtn();
    return true;
  }
  if (S.searchKeyword) {
    clearSearch();
    updateNavBackBtn();
    return true;
  }
  if (S.page !== 'home') {
    switchPage('home');
    updateNavBackBtn();
    return true;
  }
  if ((S.aggregatePage || 1) > 1 && S.aggregateTid) {
    loadAggregateCategory(S.aggregateTid, S.aggregatePage - 1, false);
    return true;
  }
  if ((S.doubanPage || 1) > 1 && S.doubanTid) {
    loadDoubanCategory(S.doubanTid, S.doubanPage - 1, false);
    return true;
  }
  if ((S.currentPage || 1) > 1 && S.currentTid) {
    loadCategory(S.currentTid, S.currentPage - 1, false);
    return true;
  }
  return false;
}

let dlPollTimer = null;

function stopDownloadsPoll() {
  if (dlPollTimer) { clearInterval(dlPollTimer); dlPollTimer = null; }
}

function startDownloadsPoll() {
  stopDownloadsPoll();
  dlPollTimer = setInterval(() => {
    if (S.page === 'downloads') refreshDownloadsPage();
    else stopDownloadsPoll();
  }, 1800);
}

async function refreshDownloadsPage() {
  try {
    const [mr, cr] = await Promise.all([
      API.magnetListDownloads ? API.magnetListDownloads().catch(() => null) : Promise.resolve(null),
      API.cacheList ? API.cacheList().catch(() => null) : Promise.resolve(null)
    ]);
    const magItems = (mr && mr.ok && Array.isArray(mr.items)) ? mr.items : [];
    const mediaItems = (cr && cr.ok && Array.isArray(cr.items)) ? cr.items : [];
    const totalCount = magItems.length + mediaItems.length;
    const sumEl = $('#downloads-summary');
    const dirText = [cr && cr.cacheDir ? `边看边缓存: ${cr.cacheDir}` : '', mr && mr.cacheDir ? `P2P: ${mr.cacheDir}` : ''].filter(Boolean).join(' ｜ ');
    if (sumEl) sumEl.textContent = `共 ${totalCount} 个任务（边看边缓存 ${mediaItems.length} · P2P ${magItems.length}）${dirText ? ' · ' + dirText : ''}`;
    const listEl = $('#downloads-list');
    const emptyEl = $('#downloads-empty');
    if (!listEl) return;
    listEl.innerHTML = '';
    if (!totalCount) {
      if (emptyEl) emptyEl.classList.remove('hidden');
      return;
    }
    if (emptyEl) emptyEl.classList.add('hidden');
    const frag = document.createDocumentFragment();
    for (const m of mediaItems) {
      const card = document.createElement('div');
      card.className = 'download-item';
      const stLabel = m.status === 'ready' ? '已完成' : (m.status === 'caching' ? '边看边缓存中' : '出错');
      const pct = Math.max(0, Math.min(100, Number(m.progress) || 0));
      const errText = m.error ? ` · ${escapeHtml(m.error)}` : '';
      const segInfo = m.total > 0 && m.ext === 'ts' ? ` (${m.done}/${m.total} 分片)` : '';
      card.innerHTML = `
        <div class="download-head">
          <strong>[边看边缓存] ${escapeHtml(m.title || m.fileName || '在线缓存影片')}</strong>
          <span class="status-pill ${m.status === 'ready' ? 'completed' : (m.status === 'caching' ? 'downloading' : 'error')}">${escapeHtml(stLabel)} ${pct}%</span>
        </div>
        <div class="download-progress-bar"><i style="width:${pct}%"></i></div>
        <div class="download-meta">
          <span>${escapeHtml(m.fileName || '')}${segInfo}</span>
          <span>${formatCacheBytes(m.bytes || 0)}${errText}</span>
        </div>
        <div class="download-actions">
          ${m.status === 'ready' ? '<button class="btn primary small-btn mc-play-btn" type="button">本地播放</button>' : ''}
          ${m.status === 'ready' && API.cacheSave ? '<button class="btn ghost small-btn mc-save-btn" type="button">另存为</button>' : ''}
          <button class="btn ghost small-btn mc-del-btn" type="button">删除</button>
        </div>`;
      const playBtn = card.querySelector('.mc-play-btn');
      if (playBtn) playBtn.addEventListener('click', async () => {
        if (!API.cachePlay) return;
        const pr = await API.cachePlay(m.id);
        if (!pr || !pr.ok || !pr.streamUrl) { toast((pr && pr.error) || '播放失败'); return; }
        showPlayer();
        P.live = false;
        P.p2pStreamId = '';
        P.title = m.title || '本地缓存播放';
        P.currentRaw = pr.streamUrl;
        $('#player-title-text').textContent = P.title;
        $('#player-sub').textContent = '边看边缓存 · 本地离线播放';
        $('#player-line-name').textContent = '本地缓存';
        loadMedia(pr.streamUrl, 0, { sourceName: '本地缓存', flag: '离线', isM3u8: !!pr.isM3u8, isLocalCache: true, episodes: [{ name: '缓存文件', url: pr.streamUrl }] });
      });
      const saveBtn = card.querySelector('.mc-save-btn');
      if (saveBtn) saveBtn.addEventListener('click', async () => {
        const sr = await API.cacheSave({ url: m.url, title: m.title || '四叶草TV影片' });
        if (sr && sr.ok) toast('已保存到：' + (sr.path || '本地'));
        else if (sr && !sr.canceled) toast((sr && sr.error) || '保存失败');
      });
      card.querySelector('.mc-del-btn').addEventListener('click', () => API.cacheRemove(m.id).then(refreshDownloadsPage));
      frag.appendChild(card);
    }
    for (const t of magItems) {
      const card = document.createElement('div');
      card.className = 'download-item';
      const statusMap = {
        completed: '已完成',
        downloading: '缓存中',
        paused: '已暂停',
        queued: '解析中',
        error: '出错'
      };
      const stLabel = statusMap[t.status] || t.status;
      const pct = Math.max(0, Math.min(100, Number(t.progress) || 0));
      const spd = t.status === 'downloading' && t.speedMbps ? ` · ${Number(t.speedMbps).toFixed(2)} MB/s` : '';
      const peerBadge = t.status === 'downloading' ? ` · ${Number(t.peers || 0)} 节点` : '';
      const errText = t.error ? ` · ${escapeHtml(t.error)}` : '';
      card.innerHTML = `
        <div class="download-head">
          <strong>${escapeHtml(t.title || t.fileName || '磁力任务')}</strong>
          <span class="status-pill ${escapeHtml(t.status || '')}">${escapeHtml(stLabel)} ${pct}%${spd}${peerBadge}</span>
        </div>
        <div class="download-progress-bar"><i style="width:${pct}%"></i></div>
        <div class="download-meta">
          <span>${escapeHtml(t.fileName || '等待元数据…')}</span>
          <span>${formatCacheBytes(t.downloadedBytes || 0)} / ${escapeHtml(t.size || formatCacheBytes(t.totalBytes || 0))}${errText}</span>
        </div>
        <div class="download-actions">
          <button class="btn primary small-btn dl-play-btn" type="button">立即播放</button>
          ${t.status === 'paused'
            ? '<button class="btn ghost small-btn dl-resume-btn" type="button">继续</button>'
            : (t.status !== 'completed' ? '<button class="btn ghost small-btn dl-pause-btn" type="button">暂停</button>' : '')}
          <button class="btn ghost small-btn dl-del-btn" type="button">删除</button>
        </div>`;
      card.querySelector('.dl-play-btn').addEventListener('click', async () => {
        if (!API.magnetPlayDownload) return;
        showPlayer();
        P.live = false;
        P.p2pTried = true;
        P.title = t.title || t.fileName || 'P2P 离线播放';
        P.currentRaw = t.magnet;
        $('#player-title-text').textContent = P.title;
        $('#player-sub').textContent = 'P2P 离线缓存播放 · ' + (t.size || '');
        $('#player-line-name').textContent = 'P2P磁力';
        setPlayerStatus('正在加载本地离线缓存…');
        const pr = await API.magnetPlayDownload(t.id);
        if (!P.active) return;
        if (!pr || !pr.ok || !pr.streamUrl) {
          setPlayerStatus('播放失败：' + ((pr && pr.error) || '未知错误'), false);
          return;
        }
        P.p2pStreamId = pr.streamId || '';
        loadMedia(pr.streamUrl, 0, { sourceName: 'P2P磁力', flag: 'P2P', isP2P: true, fileName: pr.fileName || '', subtitles: pr.subtitles || [] });
      });
      const pauseBtn = card.querySelector('.dl-pause-btn');
      if (pauseBtn) pauseBtn.addEventListener('click', () => API.magnetPauseDownload(t.id).then(refreshDownloadsPage));
      const resumeBtn = card.querySelector('.dl-resume-btn');
      if (resumeBtn) resumeBtn.addEventListener('click', () => API.magnetResumeDownload(t.id).then(refreshDownloadsPage));
      card.querySelector('.dl-del-btn').addEventListener('click', () => API.magnetRemoveDownload(t.id, true).then(refreshDownloadsPage));
      frag.appendChild(card);
    }
    listEl.appendChild(frag);
  } catch (_) {}
}

function switchPage(page) {
  const mainEl0 = document.querySelector('main');
  if (mainEl0 && S.page) pageScroll[S.page] = mainEl0.scrollTop;
  S.page = page;
  document.querySelectorAll('.tab').forEach(t => t.classList.toggle('active', t.dataset.page === page));
  document.querySelectorAll('.page').forEach(p => p.classList.toggle('active', p.id === 'page-' + page));
  if (page === 'live' && !S.live.groups.length) loadLive(false);
  if (page === 'pan') loadPanPage();
  if (page === 'pan-auth') renderPanAuthPage();
  if (page === 'library' && libStale()) renderLibrary();
  if (page === 'settings') { refreshSettingsCache(); refreshTvboxSourcesUI(); refreshPanCookiesUI(); }
  if (page === 'downloads') { refreshDownloadsPage(); startDownloadsPoll(); }
  else stopDownloadsPoll();
  // 没有搜索关键词时永远不显示搜索结果区，防止迟到的进度事件把页面弹回搜索页
  if (!S.searchKeyword) $('#search-section').classList.add('hidden');
  showTopbar();
  const mainEl1 = document.querySelector('main');
  if (mainEl1) mainEl1.scrollTop = pageScroll[page] || 0;
  updateBackTop(mainEl1?.scrollTop || 0);
  updateNavBackBtn();
}

// ---------------------------------------------------------------- 返回顶部

/** 仅在首页/收藏/设置向下滚动超过阈值时显示返回顶部按钮 */
function updateBackTop(top) {
  const btn = $('#back-top');
  if (!btn) return;
  const allowed = ['home', 'library', 'settings'].includes(S.page);
  btn.classList.toggle('hidden', !(allowed && top > 320));
}

// ---------------------------------------------------------------- 顶部导航自动收起

let navLastScroll = 0;
let navTick = 0;

function navPinned() { return !!(S.prefs && S.prefs.navPinned === true); }

function applyNavPin() {
  const b = $('#nav-pin');
  if (b) b.classList.toggle('on', navPinned());
  if (navPinned()) $('#app').classList.remove('nav-hidden');
}

/** 立即显示导航栏（切页、回到顶部、聚焦搜索时用） */
function showTopbar() {
  navLastScroll = 0;
  $('#app').classList.remove('nav-hidden');
}

function bindTopbarAutoHide() {
  const mainEl = document.querySelector('main');
  if (!mainEl) return;
  mainEl.addEventListener('scroll', () => {
    const top = mainEl.scrollTop;
    if (navTick) return;
    navTick = requestAnimationFrame(() => {
      navTick = 0;
      const app = $('#app');
      const delta = top - navLastScroll;
      navLastScroll = top;
      if (navPinned()) { app.classList.remove('nav-hidden'); updateBackTop(top); return; }
      // 顶部附近、或向上滚动（delta < 0）时始终显示；向下滚动超过阈值后收起
      if (top <= 8) { app.classList.remove('nav-hidden'); updateBackTop(0); return; }
      if (delta < -4) app.classList.remove('nav-hidden');
      else if (delta > 4) app.classList.add('nav-hidden');
      updateBackTop(top);
    });
  }, { passive: true });
  // 搜索框获得焦点时保证导航栏可见，避免输入时找不到输入框
  $('#search-input').addEventListener('focus', showTopbar);
  // 边缘悬浮呼出：鼠标贴顶边显示；离开导航栏 600ms 后（已滚动、未固定、搜索框无焦点）再收起
  let hideTimer = null;
  const cancelHide = () => { if (hideTimer) { clearTimeout(hideTimer); hideTimer = null; } };
  const reveal = () => { cancelHide(); $('#app').classList.remove('nav-hidden'); };
  const scheduleHide = () => {
    cancelHide();
    hideTimer = setTimeout(() => {
      hideTimer = null;
      if (navPinned() || mainEl.scrollTop <= 8 || document.activeElement === $('#search-input')) return;
      $('#app').classList.add('nav-hidden');
    }, 600);
  };
  $('#nav-edge').addEventListener('pointerenter', reveal);
  const bar = document.querySelector('.topbar');
  bar.addEventListener('pointerenter', cancelHide);
  bar.addEventListener('pointerleave', scheduleHide);
  $('#nav-pin').addEventListener('click', () => {
    savePrefs({ navPinned: !navPinned() });
    applyNavPin();
  });
  applyNavPin();
  $('#back-top').addEventListener('click', () => {
    mainEl.scrollTo({ top: 0, behavior: 'smooth' });
  });
}

function bindNav() {
  document.querySelectorAll('.tab').forEach(t => {
    t.addEventListener('click', () => {
      // 搜索页点「首页」：退出搜索并恢复首页区块（与 mac 端一致）
      if (t.dataset.page === 'home' && S.searchKeyword) clearSearch();
      switchPage(t.dataset.page);
    });
  });
  $('#search-input').addEventListener('keydown', e => {
    if (e.key === 'Enter') {
      const kw = e.target.value.trim();
      if (!kw) return;
      $('#search-clear').classList.remove('hidden');
      runUnifiedSearch(kw);
    }
  });
  $('#search-input').addEventListener('input', e => {
    $('#search-clear').classList.toggle('hidden', !e.target.value.trim());
  });
  $('#search-clear').addEventListener('click', () => {
    clearSearch();
    $('#search-input').focus();
  });
  $('#detail-close').addEventListener('click', closeDetail);
  $('#detail').addEventListener('click', e => { if (e.target.id === 'detail') closeDetail(); });
  $('#detail-fav').addEventListener('click', toggleFavorite);
  $('#detail-play').addEventListener('click', () => {
    const d = S.detail;
    if (!d || !d.lines.length) { toast('线路还在聚合中'); return; }
    const line = d.lines[d.lineIndex];
    playEpisode(line, Math.min(d.epIndex, line.episodes.length - 1), 0);
  });
  $('#category-more').addEventListener('click', () => {
    if (!S.currentTid) return;
    loadCategory(S.currentTid, S.currentPage + 1, true);
  });
  $('#category-prev').addEventListener('click', () => {
    if (!S.currentTid || (S.currentPage || 1) <= 1) return;
    loadCategory(S.currentTid, S.currentPage - 1, false);
    const mainEl = document.querySelector('main');
    if (mainEl) mainEl.scrollTo({ top: 0, behavior: 'smooth' });
  });
  $('#aggregate-more').addEventListener('click', () => {
    if (!S.aggregateLoading && S.aggregateHasMore) loadAggregateCategory(S.aggregateTid, S.aggregatePage + 1, true);
  });
  $('#aggregate-prev').addEventListener('click', () => {
    if (!S.aggregateLoading && (S.aggregatePage || 1) > 1) {
      loadAggregateCategory(S.aggregateTid, S.aggregatePage - 1, false);
      const mainEl = document.querySelector('main');
      if (mainEl) mainEl.scrollTo({ top: 0, behavior: 'smooth' });
    }
  });
  $('#douban-prev').addEventListener('click', () => {
    if (!S.doubanLoading && (S.doubanPage || 1) > 1) {
      loadDoubanCategory(S.doubanTid, S.doubanPage - 1, false);
      const mainEl = document.querySelector('main');
      if (mainEl) mainEl.scrollTo({ top: 0, behavior: 'smooth' });
    }
  });
  $('#nav-back-btn').addEventListener('click', () => { goBack(); });
  const magBtn = $('#magnet-search-btn');
  if (magBtn) magBtn.addEventListener('click', () => doMagnetSearch($('#search-input')?.value));
  const detailVodBtn = $('#detail-vod-btn');
  if (detailVodBtn) detailVodBtn.addEventListener('click', () => {
    if (!S.detail || !Array.isArray(S.detail.lines)) return;
    const vodIdx = S.detail.lines.findIndex(l => !l.isPanLine);
    if (vodIdx < 0) {
      toast('当前影片暂无在线点播线路');
      return;
    }
    if (S.detail.lines[S.detail.lineIndex]?.isPanLine || !$('#detail-episodes .ep')) {
      S.detail.lineIndex = vodIdx;
      S.detail.epIndex = 0;
    }
    renderDetailLines();
    renderDetailEpisodes();
    toast('已切回在线点播线路');
  });
  const detailMagBtn = $('#detail-magnet-btn');
  if (detailMagBtn) detailMagBtn.addEventListener('click', () => {
    const title = S.detail?.video?.name || $('#detail-title')?.textContent || '';
    if (title) searchAndAttachMagnets(title);
  });
  const detailPanBtn = $('#detail-pan-btn');
  if (detailPanBtn) detailPanBtn.addEventListener('click', () => {
    const title = S.detail?.video?.name || $('#detail-title')?.textContent || '';
    if (title) searchAndAttachPanLines(title);
  });
  const cacheClearBtn = $('#cache-clear-btn');
  if (cacheClearBtn) cacheClearBtn.addEventListener('click', clearAllVideoCache);
  const settingsClearBtn = $('#settings-clear-cache');
  if (settingsClearBtn) settingsClearBtn.addEventListener('click', clearAllVideoCache);
  const settingsRefreshBtn = $('#settings-refresh-cache');
  if (settingsRefreshBtn) settingsRefreshBtn.addEventListener('click', refreshSettingsCache);
  // 预加速 / 封面预合开关（item 6）：持久化到 preferences，全局生效
  const prefetchToggle = $('#settings-prefetch-toggle');
  if (prefetchToggle) {
    prefetchToggle.checked = S.prefs.prefetchAccel === true;
    $('#settings-prefetch-state').textContent = prefetchToggle.checked ? '已开启' : '未开启';
    prefetchToggle.addEventListener('change', () => {
      savePrefs({ prefetchAccel: prefetchToggle.checked });
      $('#settings-prefetch-state').textContent = prefetchToggle.checked ? '已开启' : '未开启';
      toast(prefetchToggle.checked ? '预加速已开启：可见即后台预取' : '预加速已关闭');
    });
  }
  const coverWarmToggle = $('#settings-cover-warm-toggle');
  if (coverWarmToggle) {
    coverWarmToggle.checked = S.prefs.coverWarm === true;
    $('#settings-cover-warm-state').textContent = coverWarmToggle.checked ? '已开启' : '未开启';
    coverWarmToggle.addEventListener('change', () => {
      savePrefs({ coverWarm: coverWarmToggle.checked });
      $('#settings-cover-warm-state').textContent = coverWarmToggle.checked ? '已开启' : '未开启';
      toast(coverWarmToggle.checked ? '封面预合已开启：封面秒开' : '封面预合已关闭');
    });
  }
  const pickCacheDirBtn = $('#settings-pick-cache-dir');
  if (pickCacheDirBtn) pickCacheDirBtn.addEventListener('click', async () => {
    if (!API.cachePickDir) return;
    const r = await API.cachePickDir();
    if (r && r.ok) {
      toast('缓存目录已更新：' + (r.cacheRoot || ''), 3000);
      refreshSettingsCache();
    } else if (r && !r.canceled && r.error) {
      toast(r.error);
    }
  });
  const resetCacheDirBtn = $('#settings-reset-cache-dir');
  if (resetCacheDirBtn) resetCacheDirBtn.addEventListener('click', async () => {
    if (!API.cacheSetDir) return;
    const r = await API.cacheSetDir('');
    if (r && r.ok) {
      toast('已恢复为默认安装目录', 2600);
      refreshSettingsCache();
    }
  });
  const dlPlayNowBtn = $('#dl-play-now-btn');
  if (dlPlayNowBtn) dlPlayNowBtn.addEventListener('click', () => {
    const mag = ($('#dl-magnet-input')?.value || '').trim();
    const title = ($('#dl-title-input')?.value || '').trim();
    if (!mag.startsWith('magnet:?')) { toast('请输入有效的 magnet:? 磁力链接'); return; }
    playMagnet({ magnet: mag, title: title || '磁力云播' }, title || '磁力云播');
  });
  const dlAddBtn = $('#dl-add-btn');
  if (dlAddBtn) dlAddBtn.addEventListener('click', async () => {
    const mag = ($('#dl-magnet-input')?.value || '').trim();
    const title = ($('#dl-title-input')?.value || '').trim();
    if (!mag.startsWith('magnet:?')) { toast('请输入有效的 magnet:? 磁力链接'); return; }
    await addMagnetOffline({ magnet: mag }, title || '磁力离线任务');
    if ($('#dl-magnet-input')) $('#dl-magnet-input').value = '';
    if ($('#dl-title-input')) $('#dl-title-input').value = '';
    refreshDownloadsPage();
  });
  const dlRefreshBtn = $('#downloads-refresh');
  if (dlRefreshBtn) dlRefreshBtn.addEventListener('click', refreshDownloadsPage);
  const dlOpenDirBtn = $('#downloads-open-dir');
  if (dlOpenDirBtn) dlOpenDirBtn.addEventListener('click', () => {
    if (API.cacheOpenDir) API.cacheOpenDir('p2p');
  });
  if (API.onMagnetSearchProgress) {
    API.onMagnetSearchProgress(ev => {
      if (!ev || S.page !== 'home' || $('#search-section').classList.contains('hidden')) return;
      if ($('#magnet-search-wrap')?.classList.contains('hidden')) return;
      if (ev.keyword !== S.searchKeyword) return;
      if (ev.mediaInfo) renderMagnetHero(ev.mediaInfo);
      if (!Array.isArray(ev.items) || !ev.items.length) return;
      P.magnets = ev.items;
      const hints = [];
      if (ev.correctedTitle) hints.push(`已纠错「${ev.correctedTitle}」`);
      if (ev.resolvedTitle) hints.push(`原名「${ev.resolvedTitle}」`);
      const hintStr = hints.length ? `（${hints.join(' · ')}）` : '';
      $('#magnet-search-progress').textContent = `已返回 ${ev.items.length} 条（源 ${ev.done}/${ev.total}）${hintStr}`;
      $('#magnet-empty').classList.add('hidden');
      renderFilteredMagnetCards(ev.items, ev.mediaInfo);
    });
  }
  document.querySelectorAll('[data-open-cache]').forEach(b => {
    b.addEventListener('click', () => {
      if (API.cacheOpenDir) API.cacheOpenDir(b.dataset.openCache).then(r => { if (r && !r.ok && r.path) toast('缓存目录：' + r.path, 3500); });
    });
  });
  $('#search-back-btn').addEventListener('click', () => { clearSearch(); updateNavBackBtn(); });
  window.__sycAndroidBack = () => goBack();
  window.toast = toast;
  window.addEventListener('popstate', () => {
    if (goBack()) pushNavStep();
  });
  // 分类芯片滚到底部自动加载下一页（与 mac 一致，无需手动点按钮）
  bindAutoLoadMore('aggregate-more-wrap', 'aggregate-more');
  $('#continue-clear').addEventListener('click', () => {
    if (!S.history.length) return;
    S.history = [];
    API.setState({ history: [] });
    renderContinue();
    if (S.page === 'library') renderLibrary();
    toast('已清空播放记录');
  });
  $('#library-clear').addEventListener('click', () => {
    if (S.libTab === 'favorites') {
      if (!S.favorites.length) return;
      S.favorites = [];
      API.setState({ favorites: [] });
      toast('已清空收藏');
    } else {
      if (!S.history.length) return;
      S.history = [];
      API.setState({ history: [] });
      renderContinue();
      toast('已清空播放记录');
    }
    renderLibrary();
  });
  $('#douban-more').addEventListener('click', () => {
    if (!S.doubanLoading && S.doubanHasMore) loadDoubanCategory(S.doubanTid, S.doubanPage + 1, true);
  });
  if ($('#live-probe-btn')) $('#live-probe-btn').addEventListener('click', () => probeCurrentLiveGroup(true));
  $('#live-refresh').addEventListener('click', () => { S.live.health = {}; loadLive(true); });
  $('#live-filter').addEventListener('input', debounce(e => {
    S.live.filter = e.target.value;
    renderLiveChannels();
  }, 120));
  document.querySelectorAll('.seg-btn').forEach(b => {
    b.addEventListener('click', () => {
      document.querySelectorAll('.seg-btn').forEach(x => x.classList.remove('active'));
      b.classList.add('active');
      S.libTab = b.dataset.lib;
      renderLibrary();
    });
  });
  document.addEventListener('keydown', e => {
    if (e.key === 'Escape') {
      if (!$('#player').classList.contains('hidden')) return;
      if (!$('#detail').classList.contains('hidden')) closeDetail();
    }
  });
}

bindNav();
bindSettings();
bindPlayerControls();
bindTopbarAutoHide();
boot();
