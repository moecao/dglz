#!/usr/bin/env node
/**
 * 双壳前端 ui/ 目录零差异同步校验脚本
 * 比对 SiyecaoTV-Cross/ui 与 build-win/SiyecaoTV-Rust/ui 下全部文件集合与内容哈希。
 * 用法：
 *   node scripts/check-ui-parity.mjs         # 校验零差异（CI 门禁）
 *   node scripts/check-ui-parity.mjs --sync  # 以 SiyecaoTV-Cross/ui 为准覆盖同步到 build-win
 */
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const crossUi = path.join(root, 'SiyecaoTV-Cross/ui');
const winUi = path.join(root, 'build-win/SiyecaoTV-Rust/ui');
const doSync = process.argv.includes('--sync');

function walk(dir, base = dir) {
  const out = [];
  for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, ent.name);
    if (ent.isDirectory()) out.push(...walk(full, base));
    else out.push(path.relative(base, full).replace(/\\/g, '/'));
  }
  return out.sort();
}

function hashFile(p) {
  const buf = fs.readFileSync(p);
  return crypto.createHash('sha256').update(buf).digest('hex');
}

const crossFiles = walk(crossUi);
const winFiles = walk(winUi);

if (doSync) {
  for (const rel of crossFiles) {
    const src = path.join(crossUi, rel);
    const dst = path.join(winUi, rel);
    fs.mkdirSync(path.dirname(dst), { recursive: true });
    fs.copyFileSync(src, dst);
  }
  const crossSet = new Set(crossFiles);
  for (const rel of winFiles) {
    if (!crossSet.has(rel)) {
      fs.unlinkSync(path.join(winUi, rel));
    }
  }
  console.log(`已同步 ${crossFiles.length} 个前端文件至 build-win/SiyecaoTV-Rust/ui`);
  process.exit(0);
}

let diffs = 0;
const crossSet = new Set(crossFiles);
const winSet = new Set(winFiles);

for (const rel of crossFiles) {
  if (!winSet.has(rel)) {
    console.error(`[缺失文件] build-win/SiyecaoTV-Rust/ui/${rel}`);
    diffs++;
    continue;
  }
  const h1 = hashFile(path.join(crossUi, rel));
  const h2 = hashFile(path.join(winUi, rel));
  if (h1 !== h2) {
    console.error(`[内容不一致] ${rel}`);
    diffs++;
  }
}
for (const rel of winFiles) {
  if (!crossSet.has(rel)) {
    console.error(`[多余文件] build-win/SiyecaoTV-Rust/ui/${rel}`);
    diffs++;
  }
}

if (diffs > 0) {
  console.error(`双壳 UI 同步校验失败：发现 ${diffs} 处差异，请运行: node scripts/check-ui-parity.mjs --sync`);
  process.exit(1);
}

console.log(`双壳 UI 零差异校验通过：共 ${crossFiles.length} 个文件 SHA-256 完全一致`);
