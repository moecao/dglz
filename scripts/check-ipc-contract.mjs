#!/usr/bin/env node
/**
 * 前后端 IPC 契约一致性校验脚本
 * 校验：
 *   1. 前端 SiyecaoTV-Cross/ui/shim.js 中所有 call('...') 通道在 crates/core/src/{lib,sync}.rs 中均有对应处理；
 *   2. 后端 crates/core/src/{lib,sync}.rs 中所有通道均被前端使用（无僵尸通道）；
 *   3. 前端 shim.js 中所有 on('...') 事件在 crates/core/src/*.rs 中均有 .emit('...') 发送点。
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const shimSrc = fs.readFileSync(path.join(root, 'SiyecaoTV-Cross/ui/shim.js'), 'utf8');
const coreSrcDir = path.join(root, 'crates/core/src');
const libSrc = fs.readFileSync(path.join(coreSrcDir, 'lib.rs'), 'utf8');
const syncSrc = fs.readFileSync(path.join(coreSrcDir, 'sync.rs'), 'utf8');

const feChannels = new Set([...shimSrc.matchAll(/call\(\s*'([^']+)'/g)].map(m => m[1]));
const feEvents = new Set([...shimSrc.matchAll(/on\(\s*'([^']+)'/g)].map(m => m[1]));

function stripInlineTests(src) {
  const m = src.match(/#\[cfg\(test\)\]\s*mod\s+\w+\s*\{/);
  return m ? src.slice(0, m.index) : src;
}

// 从 lib.rs dispatch() 与 sync.rs ipc() 中提取 match 分支里的通道名
const beChannels = new Set();
for (const src of [libSrc, syncSrc]) {
  const prod = stripInlineTests(src);
  for (const m of prod.matchAll(/"([a-z0-9_-]+:[a-z0-9_-]+)"\s*=>/g)) {
    beChannels.add(m[1]);
  }
}

// 从全部 crates/core/src/*.rs 生产代码中提取 emit("...") 事件名（支持换行）
const beEvents = new Set();
for (const file of fs.readdirSync(coreSrcDir)) {
  if (!file.endsWith('.rs') || file === 'immunity_tests.rs') continue;
  const prod = stripInlineTests(fs.readFileSync(path.join(coreSrcDir, file), 'utf8'));
  for (const m of prod.matchAll(/\.emit\(\s*"([^"]+)"/gs)) {
    beEvents.add(m[1]);
  }
}

let errors = 0;

for (const ch of feChannels) {
  if (!beChannels.has(ch)) {
    console.error(`[IPC 缺失] 前端 shim.js 调用了后端未实现的通道: ${ch}`);
    errors++;
  }
}
for (const ch of beChannels) {
  if (!feChannels.has(ch)) {
    console.error(`[IPC 冗余] 后端实现了前端 shim.js 未调用的通道: ${ch}`);
    errors++;
  }
}
for (const ev of feEvents) {
  if (!beEvents.has(ev)) {
    console.error(`[事件缺失] 前端 shim.js 监听了后端未发送的事件: ${ev}`);
    errors++;
  }
}

if (errors > 0) {
  console.error(`IPC 契约校验失败：共 ${errors} 处不一致`);
  process.exit(1);
}

console.log(
  `IPC 契约校验通过：${feChannels.size} 条调用通道 1:1 匹配，${feEvents.size} 条事件均有后端发送点`
);
