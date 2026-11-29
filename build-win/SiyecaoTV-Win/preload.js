'use strict';

const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('api', {
  getState: () => ipcRenderer.invoke('state:get'),
  setState: patch => ipcRenderer.invoke('state:set', patch),
  loadConfig: opts => ipcRenderer.invoke('config:load', opts || {}),
  configMirrors: () => ipcRenderer.invoke('config:mirrors'),
  pickConfigFile: () => ipcRenderer.invoke('config:pick-file'),
  listSites: () => ipcRenderer.invoke('sites:list'),
  home: payload => ipcRenderer.invoke('cms:home', payload),
  list: payload => ipcRenderer.invoke('cms:list', payload),
  aggregateHome: () => ipcRenderer.invoke('aggregate:home'),
  aggregateQuickHome: () => ipcRenderer.invoke('aggregate:quick-home'),
  aggregateList: payload => ipcRenderer.invoke('aggregate:list', payload),
  doubanHome: () => ipcRenderer.invoke('douban:home'),
  doubanList: payload => ipcRenderer.invoke('douban:list', payload),
  doubanResolve: payload => ipcRenderer.invoke('douban:resolve', payload),
  searchAll: keyword => ipcRenderer.invoke('search:all', { keyword }),
  searchCancel: () => ipcRenderer.invoke('search:cancel'),
  aggregate: payload => ipcRenderer.invoke('detail:aggregate', payload),
  resolveParse: url => ipcRenderer.invoke('resolve:parse', { url }),
  loadLive: force => ipcRenderer.invoke('live:load', { force }),
  fetchDanmaku: payload => ipcRenderer.invoke('danmaku:fetch', payload),
  proxyBase: () => ipcRenderer.invoke('proxy:base'),
  openExternal: url => ipcRenderer.invoke('open:external', { url }),
  syncLogin: payload => ipcRenderer.invoke('sync:login', payload),
  syncRegister: payload => ipcRenderer.invoke('sync:register', payload),
  syncLogout: () => ipcRenderer.invoke('sync:logout'),
  syncPush: () => ipcRenderer.invoke('sync:push'),
  syncPull: () => ipcRenderer.invoke('sync:pull'),
  syncNow: () => ipcRenderer.invoke('sync:now'),
  deviceInfo: () => ipcRenderer.invoke('device:info'),
  devicesList: () => ipcRenderer.invoke('devices:list'),
  remotePlay: payload => ipcRenderer.invoke('remote:play', payload),
  ackRemote: id => ipcRenderer.invoke('remote:ack', { id }),
  reportPlaying: playing => ipcRenderer.invoke('device:playing', playing),
  updateCheck: () => ipcRenderer.invoke('update:check'),
  updateDownload: payload => ipcRenderer.invoke('update:download', payload),
  onSearchProgress: cb => {
    const handler = (_e, data) => cb(data);
    ipcRenderer.on('search:progress', handler);
    return () => ipcRenderer.removeListener('search:progress', handler);
  },
  onDetailPartial: cb => {
    const handler = (_e, data) => cb(data);
    ipcRenderer.on('detail:partial', handler);
    return () => ipcRenderer.removeListener('detail:partial', handler);
  },
  onRemoteCommand: cb => {
    const handler = (_e, data) => cb(data);
    ipcRenderer.on('remote:command', handler);
    return () => ipcRenderer.removeListener('remote:command', handler);
  },
  onSyncUpdated: cb => {
    const handler = (_e, data) => cb(data);
    ipcRenderer.on('sync:updated', handler);
    return () => ipcRenderer.removeListener('sync:updated', handler);
  }
});
