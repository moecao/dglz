// 5 次冷启动(清 covercache) + 5 次热启动(保留 covercache)，结果逐行写入 argv[3]
const { execSync } = require('child_process'); const fs = require('fs');
const exe = process.argv[2], out = process.argv[3];
fs.writeFileSync(out, '');
for (const mode of ['cold', 'hot']) for (let i = 1; i <= 5; i++) {
  try {
    const o = execSync(`node cover_net.js "${exe}"`, { env: { ...process.env, COLD: mode === 'cold' ? '1' : '0', WAIT_MS: '30000' }, encoding: 'utf8', timeout: 120000 });
    const line = o.split('\n').find(l => l.startsWith('{')) || 'null';
    fs.appendFileSync(out, JSON.stringify({ mode, run: i, r: JSON.parse(line) }) + '\n');
  } catch (e) { fs.appendFileSync(out, JSON.stringify({ mode, run: i, error: String(e.message).slice(0, 200) }) + '\n'); }
}
fs.appendFileSync(out, 'DONE\n');
