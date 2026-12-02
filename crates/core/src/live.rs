//! 直播源：解析 #genre# 文本与 M3U，镜像轮换，本地缓存。对应 main.js 的 parseLive / loadLive。

use crate::{http, state};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const LIVE_MIRRORS: [&str; 9] = [
    "https://live.zbds.top/tv/iptv4.txt",
    "https://fastly.jsdelivr.net/gh/vbskycn/iptv@master/tv/iptv4.txt",
    "https://gcore.jsdelivr.net/gh/vbskycn/iptv@master/tv/iptv4.txt",
    "https://iptv-org.github.io/iptv/countries/cn.m3u",
    "https://cdn.jsdelivr.net/gh/vbskycn/iptv@master/tv/iptv4.txt",
    "https://raw.gitmirror.com/vbskycn/iptv/master/tv/iptv4.txt",
    "https://raw.githubusercontent.com/vbskycn/iptv/master/tv/iptv4.txt",
    "https://fastly.jsdelivr.net/gh/ssili126/tv@main/itvlist.txt",
    "https://raw.githubusercontent.com/ssili126/tv/main/itvlist.txt",
];

static GROUP_TITLE: Lazy<Regex> = Lazy::new(|| crate::logx::re(r#"group-title="([^"]*)""#));

#[derive(Default)]
struct Builder {
    order: Vec<String>,
    seen: HashSet<String>,
    map: HashMap<String, Vec<(String, Vec<String>)>>,
}

impl Builder {
    fn touch(&mut self, group: &str) {
        if self.seen.insert(group.to_string()) {
            self.order.push(group.to_string());
        }
    }

    fn append(&mut self, name: &str, url: &str, group: &str) {
        self.touch(group);
        let list = self.map.entry(group.to_string()).or_default();
        if let Some(c) = list.iter_mut().find(|c| c.0 == name) {
            if !c.1.contains(&url.to_string()) {
                c.1.push(url.to_string());
            }
        } else {
            list.push((name.to_string(), vec![url.to_string()]));
        }
    }

    fn groups(self) -> Vec<Value> {
        let mut map = self.map;
        self.order
            .into_iter()
            .filter_map(|g| {
                let ch = map.remove(&g).unwrap_or_default();
                if ch.is_empty() {
                    return None;
                }
                let items: Vec<Value> = ch.into_iter().map(|(n, l)| json!({ "name": n, "title": n, "links": l })).collect();
                Some(json!({ "id": g, "title": g, "items": items }))
            })
            .collect()
    }
}

fn parse_genre(text: &str) -> Vec<Value> {
    let mut b = Builder::default();
    let mut current = "默认分组".to_string();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line.contains("#genre#") {
            let g = line.split(',').next().unwrap_or("").trim();
            current = if g.is_empty() { "其他".to_string() } else { g.to_string() };
            b.touch(&current);
            continue;
        }
        let idx = match line.find(',') { Some(i) => i, None => continue };
        let name = line[..idx].trim();
        let url = line[idx + 1..].trim();
        if name.is_empty() || !url.starts_with("http") {
            continue;
        }
        let g = current.clone();
        b.append(name, url, &g);
    }
    b.groups()
}

fn parse_m3u(text: &str) -> Vec<Value> {
    let mut b = Builder::default();
    let mut name = String::new();
    let mut group = "默认分组".to_string();
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with("#EXTINF") {
            let n = line.rsplit(',').next().unwrap_or("").trim();
            name = if n.is_empty() { "频道".to_string() } else { n.to_string() };
            if let Some(c) = GROUP_TITLE.captures(line) {
                let g = c.get(1).map(|m| m.as_str()).unwrap_or("");
                group = if g.is_empty() { "默认分组".to_string() } else { g.to_string() };
            }
        } else if line.starts_with("http") {
            let n = if name.is_empty() { "频道".to_string() } else { name.clone() };
            let g = group.clone();
            b.append(&n, line, &g);
            name.clear();
        }
    }
    b.groups()
}

pub fn parse_live(text: &str) -> Vec<Value> {
    if text.contains("#EXTM3U") { parse_m3u(text) } else { parse_genre(text) }
}

fn cache_file() -> std::path::PathBuf {
    state::data_dir().join("live.txt")
}

pub async fn load_live(force: bool) -> Value {
    if !force {
        if let Ok(cached) = std::fs::read_to_string(cache_file()) {
            let groups = parse_live(&cached);
            if !groups.is_empty() {
                return json!({ "ok": true, "groups": groups, "cached": true });
            }
        }
    }
    let mut last_error = String::new();
    for url in LIVE_MIRRORS.iter() {
        match http::fetch_text(url, &http::Opts { timeout_secs: 10, ..Default::default() }).await {
            Ok(text) => {
                let groups = parse_live(&text);
                if !groups.is_empty() {
                    if let Err(e) = std::fs::write(cache_file(), &text) {
                        log::warn!("[live] 写缓存失败: {}", e);
                    }
                    return json!({ "ok": true, "groups": groups });
                }
                last_error = "直播源格式不正确".into();
            }
            Err(e) => last_error = e,
        }
    }
    json!({ "ok": false, "error": if last_error.is_empty() { "直播源加载失败".to_string() } else { last_error } })
}

pub async fn ipc_load(args: &Value) -> Value {
    load_live(args["force"].as_bool().unwrap_or(false)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_genre_and_merges_duplicates() {
        let t = "央视,#genre#\nCCTV1,http://a/1.m3u8\nCCTV1,http://b/1.m3u8\nCCTV1,http://a/1.m3u8\n// c\nbad,ftp://x\n卫视,#genre#\n湖南,http://c/h.m3u8\n空组,#genre#\n";
        let g = parse_live(t);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0]["title"], "央视");
        assert_eq!(g[0]["items"][0]["links"].as_array().unwrap().len(), 2);
        assert_eq!(g[1]["items"][0]["name"], "湖南");
    }

    #[test]
    fn parses_m3u_group_titles() {
        let t = "#EXTM3U\n#EXTINF:-1 group-title=\"央视\",CCTV1\nhttp://a/1.m3u8\n#EXTINF:-1,无组\nhttp://a/2.m3u8\n";
        let g = parse_live(t);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0]["title"], "央视");
        assert_eq!(g[0]["items"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn garbage_yields_no_groups() {
        assert!(parse_live("").is_empty());
        assert!(parse_live("随便一段文字").is_empty());
    }
}
