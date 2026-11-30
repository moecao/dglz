'use strict';
// 封面/代理地址的纯函数：不依赖全局状态，便于单元测试。
(function (root) {
  // Tauri v2 自定义 URI scheme 在各平台的实际访问形式不同：
  // - Windows / Android：WebView 无法直接支持自定义 scheme，Tauri 会把它映射为
  //   http://<scheme>.localhost/（见 Tauri 官方安全公告 GHSA-7gmj-67g7-phm9）。
  // - macOS (WKWebView) / Linux (WebKitGTK)：WebView 原生支持自定义 scheme，
  //   地址就是 <scheme>://localhost/（与 src-tauri/src/cover.rs 内部测试用的形式一致）。
  // 之前这里硬编码成 Windows 的形式，导致 macOS/Linux 上封面请求根本没有被
  // cover 协议处理器接收到，图片永远加载失败。
  function detectCoverBase() {
    try {
      const ua = (typeof navigator !== 'undefined' && navigator.userAgent) || '';
      if (/Android/i.test(ua)) return 'http://cover.localhost/';
      if (/Macintosh|Mac OS X/i.test(ua)) return 'cover://localhost/';
      if (/Linux/i.test(ua)) return 'cover://localhost/';
    } catch (_) {
      // 忽略探测失败，走下面的默认值
    }
    return 'http://cover.localhost/'; // Windows，以及 Node 测试环境（无 navigator）默认值
  }
  const COVER_BASE = detectCoverBase();
  const DOUBAN = /^https?:\/\/[^/]*(?:doubanio|douban)\.com\//i;

  // 解析出 { target, ref }；不合法返回 null。支持 "url@Referer=xxx" 写法、协议相对地址 //host/x。
  function parseTarget(url, referer) {
    if (url == null) return null;
    let target = String(url).trim();
    if (!target) return null;
    let ref = referer || '';
    const marker = target.indexOf('@Referer=');
    if (marker > 0) {
      if (!ref) ref = target.slice(marker + 9);
      target = target.slice(0, marker);
    }
    if (target.startsWith('//')) target = 'https:' + target;
    if (!/^https?:\/\/[^\s/]/i.test(target)) return null;
    if (!ref && DOUBAN.test(target)) ref = 'https://movie.douban.com/';
    return { target, ref };
  }

  function query(p, title) {
    return '?url=' + encodeURIComponent(p.target) + (p.ref ? '&ref=' + encodeURIComponent(p.ref) : '') + (title ? '&t=' + encodeURIComponent(String(title).slice(0, 80)) : '');
  }

  function coverUrl(url, referer, title) {
    const p = parseTarget(url, referer);
    return p ? COVER_BASE + query(p, title) : '';
  }

  function proxyUrl(base, url, referer) {
    const p = parseTarget(url, referer);
    return p ? (base || '') + '/proxy' + query(p) : '';
  }

  const api = { COVER_BASE, parseTarget, coverUrl, proxyUrl };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.SiCover = api;
})(typeof window !== 'undefined' ? window : globalThis);
