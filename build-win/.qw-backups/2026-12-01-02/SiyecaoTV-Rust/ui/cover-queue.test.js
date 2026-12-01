const assert = require('assert');
const { next, MAX_HIGH, MAX_LOW } = require('./cover-queue.js');
const S = (o) => Object.assign({ high: [], low: [], inflightHigh: 0, inflightLow: 0 }, o);
assert.strictEqual(next(S({})), null);
// 可见区优先，且按离页面顶部最近的先发
assert.deepStrictEqual(next(S({ high: [{ top: 300 }, { top: 100 }, { top: 200 }] })), { lane: 'high', index: 1 });
// 高优先级并发上限
assert.strictEqual(next(S({ high: [{ top: 1 }], inflightHigh: MAX_HIGH })), null);
// 高优先级未清空时，低优先级一律不发
assert.strictEqual(next(S({ high: [{ top: 1 }], low: [{ top: 5 }], inflightHigh: MAX_HIGH })), null);
// 高优先级队列空但仍有在飞，低优先级仍等待
assert.strictEqual(next(S({ low: [{ top: 5 }], inflightHigh: 1 })), null);
// 首屏全部完成后才放行预取，且有并发上限、取最近的
assert.deepStrictEqual(next(S({ low: [{ top: 900 }, { top: 700 }] })), { lane: 'low', index: 1 });
assert.strictEqual(next(S({ low: [{ top: 700 }], inflightLow: MAX_LOW })), null);
console.log('cover-queue tests passed');
