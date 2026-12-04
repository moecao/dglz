//! 苹果 CMS 接口：首页分类、列表、详情、搜索。对应 main.js 的 parseRoot / videoFrom / cmsHome / cmsList / cmsDetail / cmsSearch。

use crate::config::Site;
use crate::http;
use serde_json::{json, Value};

#[derive(Clone, Debug, Default)]
pub struct Class {
    pub type_id: String,
    pub type_name: String,
}

#[derive(Clone, Debug, Default)]
pub struct Parsed {
    pub list: Vec<Value>,
    pub classes: Vec<Class>,
}

/// JS flexString：字符串原样，有限数字转字符串，其他为空串
fn flex(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

pub fn classes_json(classes: &[Class]) -> Value {
    Value::Array(
        classes
            .iter()
            .map(|c| json!({ "typeId": c.type_id, "typeName": c.type_name }))
            .collect(),
    )
}

pub fn video_from(d: &Value, site: &Site) -> Value {
    json!({
        "vodId": flex(&d["vod_id"]),
        "name": flex(&d["vod_name"]),
        "pic": flex(&d["vod_pic"]),
        "remarks": flex(&d["vod_remarks"]),
        "year": flex(&d["vod_year"]),
        "area": flex(&d["vod_area"]),
        "typeName": flex(&d["type_name"]),
        "content": flex(&d["vod_content"]),
        "playFrom": flex(&d["vod_play_from"]),
        "playUrl": flex(&d["vod_play_url"]),
        "vodScore": flex(&d["vod_score"]),
        "siteKey": site.key,
        "siteName": site.name,
        "speedMs": 0
    })
}

pub fn parse_root(obj: &Value, site: &Site) -> Parsed {
    if !obj.is_object() {
        return Parsed::default();
    }
    let root = match obj.get("data") {
        Some(d) if d.is_object() => d,
        _ => obj,
    };
    let raw = root.get("list").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let list: Vec<Value> = raw
        .iter()
        .map(|v| video_from(v, site))
        .filter(|v| !v["vodId"].as_str().unwrap_or("").is_empty() && !v["name"].as_str().unwrap_or("").is_empty())
        .collect();
    let mut classes: Vec<Class> = Vec::new();
    if let Some(arr) = root.get("class").and_then(|v| v.as_array()) {
        for c in arr {
            let id = flex(&c["type_id"]);
            let name = flex(&c["type_name"]);
            if !id.is_empty() && !name.is_empty() {
                classes.push(Class { type_id: id, type_name: name });
            }
        }
    }
    if classes.is_empty() {
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for v in &list {
            let t = v["typeName"].as_str().unwrap_or("");
            if !t.is_empty() && seen.insert(t) {
                classes.push(Class { type_id: t.to_string(), type_name: t.to_string() });
            }
        }
    }
    Parsed { list, classes }
}

/// 覆盖同名参数后拼 URL，非法地址返回 None
pub fn build_url(base: &str, params: &[(&str, String)]) -> Option<String> {
    let mut u = url::Url::parse(base).ok()?;
    let keep: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| !params.iter().any(|(pk, _)| pk == k))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    {
        let mut q = u.query_pairs_mut();
        q.clear();
        for (k, v) in keep {
            q.append_pair(&k, &v);
        }
        for (k, v) in params {
            q.append_pair(k, v);
        }
    }
    if u.query() == Some("") {
        u.set_query(None);
    }
    Some(u.to_string())
}

fn opts_for(site: &Site, timeout: u64) -> http::Opts {
    let referer = url::Url::parse(&site.api)
        .ok()
        .map(|u| u.origin().ascii_serialization())
        .filter(|o| o != "null");
    http::Opts {
        headers: referer.map(|r| vec![("Referer".to_string(), r)]).unwrap_or_default(),
        timeout_secs: timeout,
        ..Default::default()
    }
}

use once_cell::sync::Lazy;
use regex::Regex;

static RE_XML_VIDEO: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?is)<video>(.*?)</video>"));
static RE_XML_DD: Lazy<Regex> = Lazy::new(|| crate::logx::re(r#"(?is)<dd[^>]*flag="([^"]*)"[^>]*>(?:<!\[CDATA\[)?(.*?)(?:\]\]>)?</dd>"#));

fn xml_tag(block: &str, tag: &str) -> String {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let Some(s) = block.find(&open) else { return String::new(); };
    let rest = &block[s + open.len()..];
    let Some(e) = rest.find(&close) else { return String::new(); };
    let inner = rest[..e].trim();
    inner
        .strip_prefix("<![CDATA[")
        .and_then(|x| x.strip_suffix("]]>"))
        .unwrap_or(inner)
        .trim()
        .to_string()
}

fn parse_xml_root(xml: &str, site: &Site) -> Parsed {
    let mut list = Vec::new();
    for cap in RE_XML_VIDEO.captures_iter(xml) {
        let blk = &cap[1];
        let vod_id = xml_tag(blk, "id");
        let name = xml_tag(blk, "name");
        if vod_id.is_empty() || name.is_empty() {
            continue;
        }
        let mut froms = Vec::new();
        let mut urls = Vec::new();
        for dcap in RE_XML_DD.captures_iter(blk) {
            let f = dcap[1].trim().to_string();
            let u = dcap[2].trim().to_string();
            if !u.is_empty() {
                froms.push(if f.is_empty() { "默认".to_string() } else { f });
                urls.push(u);
            }
        }
        list.push(json!({
            "vodId": vod_id,
            "name": name,
            "pic": xml_tag(blk, "pic"),
            "remarks": xml_tag(blk, "note"),
            "year": xml_tag(blk, "year"),
            "area": xml_tag(blk, "area"),
            "typeName": xml_tag(blk, "type"),
            "content": xml_tag(blk, "des"),
            "playFrom": froms.join("$$$"),
            "playUrl": urls.join("$$$"),
            "vodScore": "",
            "siteKey": site.key,
            "siteName": site.name,
            "speedMs": 0
        }));
    }
    Parsed { list, classes: Vec::new() }
}

async fn get(site: &Site, url: &str, timeout: u64) -> Result<Parsed, String> {
    let text = http::fetch_text(url, &opts_for(site, timeout)).await?;
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with('<') {
        return Ok(parse_xml_root(trimmed, site));
    }
    let v: Value = serde_json::from_str(trimmed).map_err(|e| format!("JSON 解析失败: {}", e))?;
    Ok(parse_root(&v, site))
}

pub async fn home(site: &Site, timeout: u64) -> Result<Parsed, String> {
    let u = build_url(&site.api, &[]).ok_or("地址无效")?;
    get(site, &u, timeout).await
}

pub async fn list(site: &Site, tid: &str, page: i64, timeout: u64) -> Result<Parsed, String> {
    if let Some(uv) = build_url(&site.api, &[("ac", "videolist".into()), ("t", tid.into()), ("pg", page.to_string())]) {
        if let Ok(r) = get(site, &uv, timeout).await {
            if !r.list.is_empty() {
                return Ok(r);
            }
        }
    }
    let u = build_url(&site.api, &[("ac", "list".into()), ("t", tid.into()), ("pg", page.to_string())]).ok_or("地址无效")?;
    get(site, &u, timeout).await
}

pub async fn detail(site: &Site, vod_id: &str, timeout: u64) -> Result<Value, String> {
    let u = build_url(&site.api, &[("ac", "detail".into()), ("ids", vod_id.into())]).ok_or("地址无效")?;
    let r = get(site, &u, timeout).await?;
    if let Some(v) = r.list.into_iter().next() {
        return Ok(v);
    }
    if let Some(u2) = build_url(&site.api, &[("ac", "videolist".into()), ("ids", vod_id.into())]) {
        let r2 = get(site, &u2, timeout).await?;
        if let Some(v) = r2.list.into_iter().next() {
            return Ok(v);
        }
    }
    Err("没有数据".into())
}

pub async fn search(site: &Site, keyword: &str, page: i64, timeout: u64) -> Result<Vec<Value>, String> {
    // 优先用 ac=detail 搜索：支持 MacCMS V10 直接返回 playFrom/playUrl，省去二次详情请求并提高召回
    if let Some(ud) = build_url(&site.api, &[("ac", "detail".into()), ("wd", keyword.into()), ("pg", page.to_string())]) {
        if let Ok(r) = get(site, &ud, timeout).await {
            if !r.list.is_empty() {
                return Ok(r.list);
            }
        }
    }
    let u = build_url(&site.api, &[("wd", keyword.into()), ("pg", page.to_string())]).ok_or("地址无效")?;
    Ok(get(site, &u, timeout).await?.list)
}

// ---------------------------------------------------------------- IPC

fn str_arg(args: &Value, k: &str) -> String {
    match &args[k] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn pick_site(args: &Value) -> Option<Site> {
    crate::config::site_for_key(&str_arg(args, "siteKey")).or_else(|| crate::config::current_sites().into_iter().next())
}

pub async fn ipc_home(args: &Value) -> Value {
    if !crate::config::ensure_config_loaded() {
        return json!({ "ok": false, "error": "配置未加载" });
    }
    let site = match pick_site(args) {
        Some(s) => s,
        None => return json!({ "ok": false, "error": "没有可用站点" }),
    };
    match home(&site, 12).await {
        Ok(r) => json!({ "ok": true, "site": { "key": site.key, "title": site.title }, "list": filter_adult(r.list), "classes": classes_json(&r.classes) }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

pub async fn ipc_list(args: &Value) -> Value {
    if !crate::config::ensure_config_loaded() {
        return json!({ "ok": false, "error": "配置未加载" });
    }
    let site = match pick_site(args) {
        Some(s) => s,
        None => return json!({ "ok": false, "error": "没有可用站点" }),
    };
    let page = args["page"].as_i64().unwrap_or(1);
    match list(&site, &str_arg(args, "tid"), page, 12).await {
        Ok(r) => json!({ "ok": true, "list": filter_adult(r.list), "classes": classes_json(&r.classes) }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

/// 成人词过滤：仅当 adultFilter 偏好不为 false 时生效（与 main.js isAdultVideo 一致）
fn filter_adult(list: Vec<Value>) -> Vec<Value> {
    if crate::state::snapshot()["preferences"]["adultFilter"].as_bool() == Some(false) {
        return list;
    }
    list.into_iter().filter(|v| !crate::config::is_adult_video(v)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site() -> Site {
        Site { key: "k".into(), name: "站".into(), title: "站".into(), api: "https://a.com/api.php/provide/vod".into(), searchable: 1 }
    }

    #[test]
    fn parses_list_with_numeric_ids_and_classes() {
        let v = json!({"class":[{"type_id":1,"type_name":"电影"},{"type_id":"","type_name":"x"}],"list":[{"vod_id":7,"vod_name":"片","vod_pic":"p"},{"vod_id":"","vod_name":"无id"}]});
        let r = parse_root(&v, &site());
        assert_eq!(r.list.len(), 1);
        assert_eq!(r.list[0]["vodId"], "7");
        assert_eq!(r.classes.len(), 1);
        assert_eq!(r.classes[0].type_id, "1");
    }

    #[test]
    fn unwraps_data_and_derives_classes_from_type_name() {
        let v = json!({"data":{"list":[{"vod_id":"1","vod_name":"a","type_name":"动作片"},{"vod_id":"2","vod_name":"b","type_name":"动作片"}]}});
        let r = parse_root(&v, &site());
        assert_eq!(r.list.len(), 2);
        assert_eq!(r.classes.len(), 1);
        assert_eq!(r.classes[0].type_name, "动作片");
    }

    #[test]
    fn non_object_yields_empty() {
        assert!(parse_root(&json!("x"), &site()).list.is_empty());
    }

    #[test]
    fn build_url_overrides_existing_params() {
        let u = build_url("https://a.com/api.php?ac=old&x=1", &[("ac", "detail".into()), ("ids", "9".into())]).unwrap();
        assert!(u.contains("x=1") && u.contains("ac=detail") && u.contains("ids=9") && !u.contains("ac=old"));
        assert_eq!(build_url("https://a.com/p", &[]).unwrap(), "https://a.com/p");
        assert!(build_url("not a url", &[]).is_none());
    }

    #[tokio::test]
    #[ignore]
    async fn live_cms_home_list_detail_search() {
        let site = Site { key: "zuida".into(), name: "4K·最大资源".into(), title: "x".into(), api: "https://zuidazy.co/api.php/provide/vod/".into(), searchable: 1 };
        let h = home(&site, 12).await;
        println!("home: {:?}", h.as_ref().map(|r| (r.list.len(), r.classes.len())));
        let l = list(&site, "6", 1, 12).await;
        println!("list: {:?}", l.as_ref().map(|r| r.list.len()));
        if let Ok(r) = &l { if let Some(v) = r.list.first() {
            let id = v["vodId"].as_str().unwrap().to_string();
            let d = detail(&site, &id, 12).await;
            println!("detail: {:?}", d.as_ref().map(|v| (v["name"].clone(), v["playUrl"].as_str().map(|s| s.len()))));
        } }
        let s = search(&site, "流浪地球", 1, 8).await;
        println!("search: {:?}", s.as_ref().map(|v| v.len()));
        assert!(h.is_ok() || l.is_ok() || s.is_ok(), "全部失败");
    }
}
