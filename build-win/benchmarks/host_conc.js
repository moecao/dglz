// Fires N concurrent requests at one image host (no app, no proxy) and reports latency.
const urls = process.argv.slice(2);
const N = Number(process.env.N || 50);
const q = (a, p) => { const s = [...a].sort((x, y) => x - y); return s[Math.min(s.length - 1, Math.ceil(p * s.length) - 1)]; };
(async () => {
  const t0 = performance.now();
  const res = await Promise.all(Array.from({ length: N }, async (_, i) => {
    const u = urls[i % urls.length]; const s = performance.now();
    try { const r = await fetch(u, { headers: { Referer: new URL(u).origin } }); const b = await r.arrayBuffer(); return { ms: performance.now() - s, st: r.status, kb: b.byteLength / 1024 }; }
    catch (e) { return { ms: performance.now() - s, err: String(e.cause && e.cause.code || e.message) }; }
  }));
  const ok = res.filter(r => r.st === 200).map(r => r.ms);
  console.log(JSON.stringify({ N, ok: ok.length, errs: res.filter(r => r.err).length, wall_ms: Math.round(performance.now() - t0), median_ms: Math.round(q(ok, 0.5)), p95_ms: Math.round(q(ok, 0.95)), max_ms: Math.round(Math.max(...ok)) }));
})();
