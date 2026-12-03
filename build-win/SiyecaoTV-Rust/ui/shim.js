'use strict';
// Tauri 适配层：用 window.__TAURI__ 实现与 Electron preload.js 完全一致的 window.api。
// 所有请求统一走 Rust 端的 ipc(channel, args) 命令，channel 名与旧版 ipcMain 一致。
(function () {
  const T = window.__TAURI__;
  const call = (channel, args) => T.core.invoke('ipc', { channel, args: args === undefined ? null : args });
  const on = (event, cb) => {
    let off = null;
    let cancelled = false;
    T.event.listen(event, e => cb(e.payload)).then(fn => { if (cancelled) fn(); else off = fn; });
    return () => { cancelled = true; if (off) off(); };
  };
  window.api = {
    getState: () => call('state:get'),
    setState: patch => call('state:set', patch),
    loadConfig: opts => call('config:load', opts || {}),
    configMirrors: () => call('config:mirrors'),
    pickConfigFile: () => call('config:pick-file'),
    listSites: () => call('sites:list'),
    home: payload => call('cms:home', payload),
    list: payload => call('cms:list', payload),
    aggregateHome: () => call('aggregate:home'),
    aggregateQuickHome: () => call('aggregate:quick-home'),
    aggregateList: payload => call('aggregate:list', payload),
    doubanHome: () => call('douban:home'),
    doubanList: payload => call('douban:list', payload),
    doubanResolve: payload => call('douban:resolve', payload),
    searchAll: keyword => call('search:all', { keyword }),
    searchCancel: () => call('search:cancel'),
    aggregate: payload => call('detail:aggregate', payload),
    prefetchDetail: payload => call('detail:prefetch', payload),
    resolveParse: url => call('resolve:parse', { url }),
    loadLive: force => call('live:load', { force }),
    fetchDanmaku: payload => call('danmaku:fetch', payload),
    proxyBase: () => call('proxy:base'),
    openExternal: url => call('open:external', { url }),
    syncLogin: payload => call('sync:login', payload),
    syncRegister: payload => call('sync:register', payload),
    syncLogout: () => call('sync:logout'),
    syncPush: () => call('sync:push'),
    syncPull: () => call('sync:pull'),
    syncNow: () => call('sync:now'),
    deviceInfo: () => call('device:info'),
    devicesList: () => call('devices:list'),
    remotePlay: payload => call('remote:play', payload),
    ackRemote: id => call('remote:ack', { id }),
    reportPlaying: playing => call('device:playing', playing),
    updateCheck: () => call('update:check'),
    updateDownload: payload => call('update:download', payload),
    updateInstall: () => call('update:install'),
    cacheStart: payload => call('cache:start', payload),
    cacheStatus: payload => call('cache:status', payload),
    cacheSave: payload => call('cache:save', payload),
    cacheInfo: () => call('cache:info'),
    cacheClear: () => call('cache:clear'),
    cacheOpenDir: kind => call('cache:open-dir', { kind }),
    cacheSetDir: path => call('cache:set-dir', { path }),
    cachePickDir: () => call('cache:pick-dir'),
    probeLines: items => call('line:probe', { items }),
    subtitleSearch: payload => call('subtitle:search', payload),
    magnetSearch: payload => call('magnet:search', payload),
    magnetHotKeywords: () => call('magnet:hot-keywords'),
    magnetPlay: payload => call('magnet:play', payload),
    magnetStatus: payload => call('magnet:status', payload),
    magnetAddDownload: payload => call('magnet:add-download', payload),
    magnetListDownloads: () => call('magnet:list-downloads'),
    magnetPauseDownload: id => call('magnet:pause-download', { id }),
    magnetResumeDownload: id => call('magnet:resume-download', { id }),
    magnetRemoveDownload: (id, deleteFiles = true) => call('magnet:remove-download', { id, deleteFiles }),
    magnetPlayDownload: id => call('magnet:play-download', { id }),
    onSearchProgress: cb => on('search:progress', cb),
    onMagnetSearchProgress: cb => on('magnet:search-progress', cb),
    onDetailPartial: cb => on('detail:partial', cb),
    onRemoteCommand: cb => on('remote:command', cb),
    onSyncUpdated: cb => on('sync:updated', cb),
    onGstMissing: cb => on('gst:missing', cb)
  };
})();
