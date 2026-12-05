#!/usr/bin/env node
/**
 * 版本号唯一真源同步与校验脚本
 * 真源：仓库根 Cargo.toml 中 [workspace.package] 的 version 字段
 * 用法：
 *   node scripts/sync-version.mjs          # 同步所有目标文件到真源版本
 *   node scripts/sync-version.mjs --check  # 仅校验一致性，不一致时非零退出（CI 门禁）
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const checkOnly = process.argv.includes('--check');

const cargoToml = fs.readFileSync(path.join(root, 'Cargo.toml'), 'utf8');
const wsMatch = cargoToml.match(/\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m);
if (!wsMatch) {
  console.error('错误：无法从根目录 Cargo.toml 的 [workspace.package] 解析 version');
  process.exit(1);
}
const version = wsMatch[1];

let mismatches = 0;

function syncJson(relPath) {
  const full = path.join(root, relPath);
  if (!fs.existsSync(full)) return;
  const raw = fs.readFileSync(full, 'utf8');
  const data = JSON.parse(raw);
  if (data.version !== version) {
    if (checkOnly) {
      console.error(`[版本不一致] ${relPath}: 当前 ${data.version}，期望 ${version}`);
      mismatches++;
    } else {
      data.version = version;
      fs.writeFileSync(full, JSON.stringify(data, null, 2) + '\n', 'utf8');
      console.log(`[已同步] ${relPath} -> ${version}`);
    }
  }
}

function syncRegex(relPath, regex, replacer, label) {
  const full = path.join(root, relPath);
  if (!fs.existsSync(full)) return;
  const raw = fs.readFileSync(full, 'utf8');
  const next = raw.replace(regex, replacer);
  if (next !== raw) {
    if (checkOnly) {
      console.error(`[版本不一致] ${relPath} (${label}) 未同步到 ${version}`);
      mismatches++;
    } else {
      fs.writeFileSync(full, next, 'utf8');
      console.log(`[已同步] ${relPath} (${label}) -> ${version}`);
    }
  }
}

syncJson('SiyecaoTV-Cross/package.json');
syncJson('SiyecaoTV-Cross/src-tauri/tauri.conf.json');
syncJson('build-win/SiyecaoTV-Rust/src-tauri/tauri.conf.json');

syncRegex(
  '.github/workflows/release.yml',
  /(echo\s+["']?)(\d+\.\d+\.\d+)(["']?)/g,
  `$1${version}$3`,
  'CI fallback version'
);

if (checkOnly) {
  if (mismatches > 0) {
    console.error(`共发现 ${mismatches} 处版本号不一致，请运行: node scripts/sync-version.mjs`);
    process.exit(1);
  }
  console.log(`版本号校验通过：全部目标一致为 ${version}`);
} else {
  console.log(`版本号同步完成：真源 ${version}`);
}
