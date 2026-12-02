//! 片名归一化、形态判断、播放串解析等纯函数。对应 main.js 的 normalizeName / isCommentary / aggregateBaseKind /
//! matchesAggregateCategory / parsePlayGroups / aggregateVideoKey / isSensitiveCategory。

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

fn re(p: &str) -> Regex {
    crate::logx::re(p)
}

static BRACKET: Lazy<Regex> = Lazy::new(|| re(r"[（(\[【][^）)\]】]*[）)\]】]"));
static PUNCT: Lazy<Regex> = Lazy::new(|| re(r"[\s\p{P}\p{S}。，、！？：；“”‘’（）《》【】·…—\-]+"));
static SUFFIX: Lazy<Regex> = Lazy::new(|| {
    re(r"(?i)(第[0-9一二三四五六七八九十百千]+[集话期季]|全[0-9]+集|更新至.*|(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|国语|粤语|英语|中字|字幕|完整版|抢先版|未删减|加长版)+)")
});
static SUFFIX_KEEP_SEASON: Lazy<Regex> = Lazy::new(|| {
    re(r"(?i)(第[0-9一二三四五六七八九十百千]+[集话]|全[0-9]+集|更新至.*|(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|国语|粤语|英语|中字|字幕|完整版|抢先版|未删减|加长版)+)")
});
static KEY_TAGS: Lazy<Regex> = Lazy::new(|| {
    re(r"(hd|bd|tc|ts|4k|2160p|1080p|720p|高清|超清|蓝光|国语|粤语|英语|中字|字幕|完整版|抢先版|未删减|加长版)+")
});
static COMMENTARY: Lazy<Regex> = Lazy::new(|| {
    re(r"(解说|影视解说|电影解说|剧集解说|速看|解说版|剪辑版|混剪|片段|合集|盘点|影评|吐槽|名场面|高能片段|预告片?|花絮|彩蛋|幕后|拍摄花絮|完整解说|分钟看完|看完本片|讲电影|说电影|电影讲解|剧情讲解)")
});
static SERIES_MARK: Lazy<Regex> = Lazy::new(|| {
    re(r"(?i)(全\s*[0-9]+\s*集|共\s*[0-9]+\s*集|更新至|已完结|[0-9]+\s*集全|第\s*[0-9零一二三四五六七八九十百千两]+\s*[集话期]|ep\s*[0-9]+)")
});
static MOVIE_MARK: Lazy<Regex> = Lazy::new(|| {
    re(r"(?i)(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|正片|完整版|抢先版|未删减|加长版)")
});

const SENSITIVE_CATEGORY_WORDS: [&str; 46] = [
    "福利", "福利视频", "网红", "网红主播", "主播", "写真", "套图", "丝袜", "尤物", "女神", "模特", "私密", "秀人网", "秀人",
    "尤果网", "尤果", "推女神", "dgc套图", "尤蜜荟", "尤蜜", "模特学院", "尤物馆", "优星馆", "蜜桃社", "蜜桃", "嗲味生活",
    "嗲味", "星乐园", "花の颜", "花漾", "花颜", "星颜社", "星颜", "画语界", "海外抖音", "波罗社", "魅影社", "哔哔图",
    "情趣", "自拍", "偷拍", "午夜", "夜色", "微女郎", "糖果画报", "女郎",
];

fn s(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// 只影响排序，不隐藏内容
pub fn is_sensitive_category(name: &str) -> bool {
    let t = name.to_lowercase();
    if t.is_empty() {
        return false;
    }
    crate::config::adult_text_hit(&t) || SENSITIVE_CATEGORY_WORDS.iter().any(|w| t.contains(w))
}

pub fn normalize_name(name: &str, keep_season: bool) -> String {
    let t = name.to_lowercase();
    let t = BRACKET.replace_all(&t, "");
    let t = PUNCT.replace_all(&t, "");
    let suffix: &Regex = if keep_season { &SUFFIX_KEEP_SEASON } else { &SUFFIX };
    suffix.replace_all(&t, "").trim().to_string()
}

pub fn is_commentary(name: &str) -> bool {
    !name.is_empty() && COMMENTARY.is_match(name)
}

pub fn is_hk_text(text: &str) -> bool {
    let t = text.to_lowercase();
    t.contains("港") || t.contains("粤语") || t.contains("粵語") || t.contains("tvb")
}

pub fn has_cantonese(video: &Value) -> bool {
    for k in ["name", "remarks", "typeName", "note", "playFrom"] {
        let t = s(&video[k]).to_lowercase();
        if t.contains("粤语") || t.contains("粵語") || t.contains("cantonese") {
            return true;
        }
    }
    false
}

pub fn is_mandarin_only(video: &Value) -> bool {
    if has_cantonese(video) {
        return false;
    }
    for k in ["name", "remarks", "typeName", "note"] {
        let t = s(&video[k]).to_lowercase();
        if t.contains("双语") || t.contains("雙語") || t.contains("粤语") || t.contains("粵語") {
            return false;
        }
        if t.contains("国语") || t.contains("國語") || t.contains("普通话") {
            return true;
        }
    }
    false
}

/// 聚合列表去重键：去括号/标点/画质语言标签后带年份
pub fn aggregate_video_key(video: &Value) -> String {
    let raw = s(&video["name"]).to_lowercase();
    let t = BRACKET.replace_all(&raw, "");
    let t = PUNCT.replace_all(&t, "");
    let name = KEY_TAGS.replace_all(&t, "").into_owned();
    if name.is_empty() {
        return format!("{}|{}", s(&video["siteKey"]), s(&video["vodId"]));
    }
    format!("{}|{}", name, s(&video["year"]))
}

/// 1=电影 2=电视剧 0=未知；type_id 仅在名称无法判断时用
pub fn aggregate_base_kind(type_name: &str, type_id: &str) -> i32 {
    let name = type_name.trim().to_lowercase();
    if name.contains("剧场版") || name.contains("电影") || name.ends_with('片') {
        return 1;
    }
    if name == "剧集" || name.contains("电视剧") || name.contains("连续剧") || name.ends_with('剧') {
        return 2;
    }
    match type_id {
        "1" => 1,
        "2" => 2,
        _ => 0,
    }
}

pub fn has_series_mark(text: &str) -> bool {
    SERIES_MARK.is_match(text)
}

pub fn has_movie_mark(text: &str) -> bool {
    MOVIE_MARK.is_match(text)
}

/// (线路名, [(集名, 地址)])
pub type PlayGroup = (String, Vec<(String, String)>);

pub fn parse_play_groups(vod: &Value) -> Vec<PlayGroup> {
    let play_url = s(&vod["playUrl"]);
    if play_url.is_empty() {
        return vec![];
    }
    let from = s(&vod["playFrom"]);
    let froms: Vec<&str> = if from.is_empty() { vec![] } else { from.split("$$$").collect() };
    let mut groups = Vec::new();
    for (i, block) in play_url.split("$$$").enumerate() {
        let flag = froms.get(i).map(|f| f.to_string()).unwrap_or_else(|| format!("线路{}", i + 1));
        let mut eps = Vec::new();
        for item in block.split('#') {
            let line = item.trim();
            if line.is_empty() {
                continue;
            }
            match line.find('$') {
                Some(idx) => {
                    let n = line[..idx].trim();
                    let u = line[idx + 1..].trim();
                    if u.is_empty() {
                        continue;
                    }
                    eps.push((if n.is_empty() { "正片".to_string() } else { n.to_string() }, u.to_string()));
                }
                None => eps.push(("正片".to_string(), line.to_string())),
            }
        }
        if !eps.is_empty() {
            groups.push((flag, eps));
        }
    }
    groups
}

/// 电影分类不得混入剧集；电视剧分类排除明确是电影标记的条目
pub fn matches_aggregate_category(video: &Value, category_name: &str) -> bool {
    let kind = aggregate_base_kind(category_name, "");
    if kind == 0 {
        return true;
    }
    let episode_names: String = parse_play_groups(video)
        .iter()
        .flat_map(|(_, eps)| eps.iter().map(|(n, _)| n.clone()))
        .collect::<Vec<_>>()
        .join(" ");
    let remarks = s(&video["remarks"]);
    let series_marked = has_series_mark(&remarks) || has_series_mark(&episode_names);
    let item_kind = aggregate_base_kind(&s(&video["typeName"]), "");
    if kind == 1 {
        return !series_marked && item_kind != 2;
    }
    if series_marked {
        return true;
    }
    if item_kind == 1 {
        return false;
    }
    if item_kind == 0 && has_movie_mark(&remarks) {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalize_strips_brackets_tags_and_season() {
        assert_eq!(normalize_name("流浪地球（2019）HD 国语", false), "流浪地球");
        assert_eq!(normalize_name("权力的游戏 第二季", false), "权力的游戏");
        assert_eq!(normalize_name("权力的游戏 第二季", true), "权力的游戏第二季");
        assert_eq!(normalize_name("某剧 更新至12集", false), "某剧");
    }

    #[test]
    fn commentary_detection() {
        // 源码正则含「分钟看完」，此标题在原版同样判为解说
        assert!(is_commentary("三分钟看完某电影"));
        assert!(is_commentary("某剧高能片段"));
        assert!(!is_commentary("看完就忘"));
        assert!(is_commentary("某电影解说"));
        assert!(is_commentary("某剧预告片"));
        assert!(!is_commentary("流浪地球"));
        assert!(!is_commentary(""));
    }

    #[test]
    fn base_kind_by_name_then_id() {
        assert_eq!(aggregate_base_kind("动作片", ""), 1);
        assert_eq!(aggregate_base_kind("国产剧", ""), 2);
        assert_eq!(aggregate_base_kind("剧集", ""), 2);
        assert_eq!(aggregate_base_kind("综艺", ""), 0);
        assert_eq!(aggregate_base_kind("x", "1"), 1);
    }

    #[test]
    fn play_groups_parse() {
        let v = json!({"playFrom":"a$$$b","playUrl":"第1集$http://x/1.m3u8#第2集$http://x/2.m3u8$$$http://y/m.m3u8"});
        let g = parse_play_groups(&v);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].0, "a");
        assert_eq!(g[0].1.len(), 2);
        assert_eq!(g[1].1[0].0, "正片");
        assert!(parse_play_groups(&json!({"playUrl":""})).is_empty());
        let g2 = parse_play_groups(&json!({"playUrl":"http://z/1"}));
        assert_eq!(g2[0].0, "线路1");
    }

    #[test]
    fn category_matching_separates_movies_and_series() {
        let movie = json!({"remarks":"HD","typeName":"动作片","playUrl":"正片$http://a/1"});
        let series = json!({"remarks":"更新至8集","typeName":"国产剧","playUrl":"第1集$http://a/1"});
        assert!(matches_aggregate_category(&movie, "电影"));
        assert!(!matches_aggregate_category(&series, "电影"));
        assert!(matches_aggregate_category(&series, "电视剧"));
        assert!(!matches_aggregate_category(&movie, "电视剧"));
        assert!(matches_aggregate_category(&movie, "综艺"));
    }

    #[test]
    fn video_key_ignores_tags() {
        let a = json!({"name":"流浪地球 国语 HD","year":"2019","siteKey":"a","vodId":"1"});
        let b = json!({"name":"流浪地球（粤语）","year":"2019","siteKey":"b","vodId":"2"});
        assert_eq!(aggregate_video_key(&a), aggregate_video_key(&b));
        let empty = json!({"name":"()","siteKey":"a","vodId":"9"});
        assert_eq!(aggregate_video_key(&empty), "a|9");
    }

    #[test]
    fn sensitive_category_only_for_ordering() {
        assert!(is_sensitive_category("福利视频"));
        assert!(!is_sensitive_category("动作片"));
    }
}
