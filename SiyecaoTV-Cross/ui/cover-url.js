'use strict';
// 封面/代理地址的纯函数：不依赖全局状态，便于单元测试。
(function (root) {
  const COVER_BASE = 'http://cover.localhost/';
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
