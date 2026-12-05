'use strict';
(function () {
  const T = window.__TAURI__;
  const call = (channel, args) => T.core.invoke('ipc', { channel, args: args === undefined ? null : args });
  const v = document.getElementById('mini-video');
  const titleEl = document.getElementById('mini-title');
  const bar = document.getElementById('mini-bar');
  const ontopBtn = document.getElementById('mini-ontop');
  const restoreBtn = document.getElementById('mini-restore');
  const closeBtn = document.getElementById('mini-close');

  let hls = null;
  let ontop = true;
  let closing = false;

  function destroyHls() {
    if (hls) {
      try { hls.destroy(); } catch (_) {}
      hls = null;
    }
    v.removeAttribute('src');
    v.load();
  }

  function loadPayload(d) {
    if (!d || !d.streamUrl) return;
    destroyHls();
    titleEl.textContent = d.title ? (d.sub ? `${d.title} · ${d.sub}` : d.title) : '四叶草TV 小窗';
    if (typeof d.volume === 'number' && isFinite(d.volume)) v.volume = Math.max(0, Math.min(1, d.volume));
    const startAt = Number(d.currentTime) || 0;
    const rate = Number(d.playbackRate) || 1;
    const wantPaused = !!d.paused;

    const onReady = () => {
      if (startAt > 0) {
        try { if (Math.abs(v.currentTime - startAt) > 1) v.currentTime = startAt; } catch (_) {}
      }
      try { v.playbackRate = rate; } catch (_) {}
      if (!wantPaused) v.play().catch(() => {});
    };

    if (d.isM3u8 && window.Hls && window.Hls.isSupported()) {
      const isLinuxDesktop = /Linux/i.test(navigator.userAgent || '') && !/Android/i.test(navigator.userAgent || '');
      hls = new window.Hls({ enableWorker: !isLinuxDesktop, maxBufferLength: 30, maxMaxBufferLength: 60 });
      hls.loadSource(d.streamUrl);
      hls.attachMedia(v);
      hls.on(window.Hls.Events.MANIFEST_PARSED, onReady);
    } else {
      v.src = d.streamUrl;
      v.addEventListener('loadedmetadata', onReady, { once: true });
    }
  }

  function startWinDrag() {
    try {
      const win = T && T.window && T.window.getCurrentWindow();
      if (win && win.startDragging) win.startDragging();
    } catch (_) {}
  }

  // 顶部栏直接拖拽整个系统窗口（可拖出主应用到整个 Windows 屏幕任意位置）
  bar.addEventListener('pointerdown', e => {
    if (e.button !== 0 || e.target.closest('button')) return;
    startWinDrag();
  });

  // 视频画面按住拖动超过 6px 同样触发系统窗口拖拽；单击暂停/播放；双击还原主窗口
  let downPt = null;
  v.addEventListener('pointerdown', e => {
    if (e.button !== 0) return;
    const rect = v.getBoundingClientRect();
    // 底部 42px 留给原生进度条/音量控件操作
    if (e.clientY > rect.bottom - 42) { downPt = null; return; }
    downPt = { x: e.clientX, y: e.clientY };
  });
  v.addEventListener('pointermove', e => {
    if (!downPt) return;
    if (Math.hypot(e.clientX - downPt.x, e.clientY - downPt.y) > 6) {
      downPt = null;
      startWinDrag();
    }
  });
  window.addEventListener('pointerup', () => { downPt = null; });
  v.addEventListener('dblclick', e => {
    const rect = v.getBoundingClientRect();
    if (e.clientY > rect.bottom - 42) return;
    restoreToMain();
  });

  async function restoreToMain() {
    if (closing) return;
    closing = true;
    const t = isFinite(v.currentTime) ? v.currentTime : 0;
    const paused = v.paused;
    destroyHls();
    await call('player:mini-sync', { restore: true, currentTime: t, paused });
  }

  async function closeMini() {
    if (closing) return;
    closing = true;
    const t = isFinite(v.currentTime) ? v.currentTime : 0;
    destroyHls();
    await call('player:mini-sync', { closed: true, currentTime: t, paused: true });
  }

  ontopBtn.addEventListener('click', async () => {
    ontop = !ontop;
    ontopBtn.classList.toggle('active', ontop);
    try {
      const win = T && T.window && T.window.getCurrentWindow();
      if (win && win.setAlwaysOnTop) await win.setAlwaysOnTop(ontop);
    } catch (_) {}
  });
  restoreBtn.addEventListener('click', restoreToMain);
  closeBtn.addEventListener('click', closeMini);

  // 短暂显示顶栏提示可拖拽，2.5 秒后鼠标移开自动隐藏
  setTimeout(() => bar.classList.remove('show'), 2500);

  if (T && T.event && T.event.listen) {
    T.event.listen('mini:load', e => loadPayload(e.payload));
  }
  call('player:mini-state').then(loadPayload).catch(() => {});
})();
