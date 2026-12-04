'use strict';
// 封面加载调度：可见区域优先，视口下方一屏低优先级预取，并发有上限。纯逻辑（pick/next）与 DOM 解耦，便于测试。
(function (root) {
  const MAX_HIGH = 24;  // 同时在飞的高优先级（可见）请求数
  const MAX_LOW = 12;    // 低优先级（预取）并发

  // 纯函数：给定队列状态，返回下一个应启动的任务；没有则 null。
  // state: { high:[{id,top}], low:[{id,top}], inflightHigh, inflightLow }
  function next(state) {
    if (state.high.length && state.inflightHigh < MAX_HIGH) {
      let bi = 0;
      for (let i = 1; i < state.high.length; i++) if (state.high[i].top < state.high[bi].top) bi = i;
      return { lane: 'high', index: bi };
    }
    if (state.inflightHigh < 8 && state.low.length && state.inflightLow < MAX_LOW) {
      let bi = 0;
      for (let i = 1; i < state.low.length; i++) if (state.low[i].top < state.low[bi].top) bi = i;
      return { lane: 'low', index: bi };
    }
    return null;
  }

  function create(doc, win) {
    const state = { high: [], low: [], inflightHigh: 0, inflightLow: 0 };
    const pending = new Map(); // img -> {lane, task}
    const activeHigh = new Set();
    const activeLow = new Set();
    let seq = 0;
    const topOf = img => { const r = img.getBoundingClientRect(); return r.top + win.scrollY; };

    function prune() {
      state.high = state.high.filter(t => t.img.isConnected && t.img.dataset.src);
      state.low = state.low.filter(t => t.img.isConnected && t.img.dataset.src);
      for (const task of Array.from(activeHigh)) {
        if (!task.img.isConnected) task.cleanup();
      }
      for (const task of Array.from(activeLow)) {
        if (!task.img.isConnected) task.cleanup();
      }
    }

    function start(lane, task) {
      const img = task.img;
      pending.delete(img);
      if (!img.isConnected || !img.dataset.src) { pump(); return; }
      const active = lane === 'high' ? activeHigh : activeLow;
      if (lane === 'high') state.inflightHigh++; else state.inflightLow++;
      active.add(task);
      let finished = false;
      let timer = null;
      const cleanup = () => {
        if (finished) return;
        finished = true;
        active.delete(task);
        if (timer) { win.clearTimeout(timer); timer = null; }
        if (lane === 'high') state.inflightHigh = Math.max(0, state.inflightHigh - 1);
        else state.inflightLow = Math.max(0, state.inflightLow - 1);
        img.removeEventListener('load', done);
        img.removeEventListener('error', done);
        vis.unobserve(img);
        near.unobserve(img);
      };
      const done = () => {
        cleanup();
        pump();
      };
      task.cleanup = cleanup;
      img.addEventListener('load', done); img.addEventListener('error', done);
      timer = win.setTimeout(done, 3500);
      img.decoding = 'async';
      img.src = img.dataset.src;
      delete img.dataset.src;
    }

    function pump() {
      prune();
      for (;;) {
        const n = next(state);
        if (!n) return;
        const task = state[n.lane].splice(n.index, 1)[0];
        start(n.lane, task);
      }
    }

    function enqueue(img, lane) {
      const cur = pending.get(img);
      if (cur && cur.lane === 'high') return;
      if (cur) { const q = state[cur.lane]; const i = q.indexOf(cur.task); if (i >= 0) q.splice(i, 1); }
      const task = { img, id: ++seq, top: topOf(img) };
      pending.set(img, { lane, task });
      state[lane].push(task);
      pump();
    }

    // 两个观察器：可见区 → high；视口下方一屏 → low
    const vis = new win.IntersectionObserver(es => es.forEach(e => {
      if (e.isIntersecting) { enqueue(e.target, 'high'); vis.unobserve(e.target); near.unobserve(e.target); }
    }), { rootMargin: '240px 0px' });
    const near = new win.IntersectionObserver(es => es.forEach(e => {
      if (e.isIntersecting) enqueue(e.target, 'low');
    }), { rootMargin: '0px 0px ' + Math.round(win.innerHeight) + 'px 0px' });

    function register(img) {
      try {
        const r = img.getBoundingClientRect();
        if (r.width > 0 && r.top < win.innerHeight + 320 && r.bottom > -200) {
          enqueue(img, 'high');
          return;
        }
        if (r.width === 0 && typeof win.requestAnimationFrame === 'function') {
          win.requestAnimationFrame(() => {
            if (!img.isConnected || !img.dataset.src) return;
            try {
              const r2 = img.getBoundingClientRect();
              if (r2.width > 0 && r2.top < win.innerHeight + 480 && r2.bottom > -200) {
                enqueue(img, 'high');
              }
            } catch (_) {}
          });
        }
      } catch (_) {}
      vis.observe(img);
      near.observe(img);
    }
    return { register, _state: state };
  }

  const api = { next, create, MAX_HIGH, MAX_LOW };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.SiQueue = api;
})(typeof window !== 'undefined' ? window : globalThis);
