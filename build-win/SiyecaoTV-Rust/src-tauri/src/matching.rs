//! 同名/季数/形态/年份匹配。对应 main.js 的 stripSeason / seasonKey / nameMatches / sameTitle / explicitSeason /
//! mediaKind / yearOf / yearCompatible / compatible。

use crate::names::{is_commentary, normalize_name};
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::Value;

static SEASON_TAIL: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?i)(第[0-9一二三四五六七八九十百千]+[季部篇期集]|season[0-9]{1,2}|s[0-9]{1,2})$"));
static SEASON_ANY: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?i)(第[0-9一二三四五六七八九十百千]+季|season\s*[0-9]{1,2}|s[0-9]{1,2})"));
static YEAR: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?:19|20)[0-9]{2}"));
static SERIES_MARK_OLD: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(全[0-9]+集|共[0-9]+集|更新至|已完结|[0-9]+集全|第[0-9一二三四五六七八九十百千]+[集话期])"));
static MOVIE_MARK: Lazy<Regex> = Lazy::new(|| crate::logx::re(r"(?i)(hd|bd|tc|ts|4k|1080p|720p|2160p|高清|超清|蓝光|正片|完整版|抢先版|未删减|加长版)"));

fn s(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

pub fn strip_season(name: &str) -> String {
    SEASON_TAIL.replace(name, "").into_owned()
}

pub fn season_key(name: &str) -> String {
    match SEASON_TAIL.find(name) {
        None => String::new(),
        Some(m) => {
            let marker = m.as_str();
            if marker.starts_with('第') {
                return marker.to_string();
            }
            let n: String = marker.chars().filter(|c| c.is_ascii_digit()).collect();
            format!("第{}季", n)
        }
    }
}

pub fn explicit_season(name: &str) -> String {
    SEASON_ANY.find(name).map(|m| m.as_str().to_lowercase().split_whitespace().collect::<String>()).unwrap_or_default()
}

pub fn name_matches(a: &str, b: &str) -> bool {
    if is_commentary(a) != is_commentary(b) {
        return false;
    }
    let (na, nb) = (normalize_name(a, false), normalize_name(b, false));
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    if na == nb {
        return true;
    }
    let (sa, sb) = (strip_season(&na), strip_season(&nb));
    if sa.is_empty() || sb.is_empty() {
        return false;
    }
    let (ka, kb) = (season_key(&normalize_name(a, true)), season_key(&normalize_name(b, true)));
    if !ka.is_empty() && !kb.is_empty() && ka != kb {
        return false;
    }
    if sa == sb {
        return true;
    }
    let (la, lb) = (sa.chars().count(), sb.chars().count());
    let (min, max) = (la.min(lb), la.max(lb));
    if min < 4 || max - min > 2 {
        return false;
    }
    sa.contains(&sb) || sb.contains(&sa)
}

pub fn same_title(a: &str, b: &str) -> bool {
    if is_commentary(a) != is_commentary(b) {
        return false;
    }
    let (sa, sb) = (explicit_season(a), explicit_season(b));
    let (mut lhs, mut rhs) = (a.to_string(), b.to_string());
    if !sa.is_empty() && !sb.is_empty() {
        if sa != sb {
            return false;
        }
        lhs = SEASON_ANY.replace(&lhs, "").into_owned();
        rhs = SEASON_ANY.replace(&rhs, "").into_owned();
    }
    let (na, nb) = (normalize_name(&lhs, true), normalize_name(&rhs, true));
    !na.is_empty() && na == nb
}

/// 0=未知 1=电影 2=剧集
pub fn media_kind(type_name: &str, remarks: &str) -> i32 {
    let t = type_name.to_lowercase();
    if t.contains("电影") {
        return 1;
    }
    if ["剧", "动漫", "动画", "番", "综艺", "记录"].iter().any(|k| t.contains(k)) {
        return 2;
    }
    if t.ends_with('片') {
        return 1;
    }
    let m = remarks.to_lowercase();
    if SERIES_MARK_OLD.is_match(&m) {
        return 2;
    }
    if MOVIE_MARK.is_match(&m) {
        return 1;
    }
    0
}

pub fn year_of(text: &str) -> i32 {
    YEAR.find(text).and_then(|m| m.as_str().parse().ok()).unwrap_or(0)
}

pub fn year_compatible(a: &str, b: &str) -> bool {
    let (ya, yb) = (year_of(a), year_of(b));
    if ya == 0 || yb == 0 {
        return true;
    }
    (ya - yb).abs() <= 2
}

pub fn compatible(candidate: &Value, reference: &Value) -> bool {
    if !candidate.is_object() || !reference.is_object() {
        return false;
    }
    let rk = media_kind(&s(&reference["typeName"]), &s(&reference["remarks"]));
    let ik = media_kind(&s(&candidate["typeName"]), &s(&candidate["remarks"]));
    if rk != 0 && ik != 0 && rk != ik {
        return false;
    }
    year_compatible(&s(&reference["year"]), &s(&candidate["year"]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn season_helpers() {
        assert_eq!(strip_season("某剧第二季"), "某剧");
        assert_eq!(season_key("某剧s2"), "第2季");
        assert_eq!(season_key("某剧第三季"), "第三季");
        assert_eq!(explicit_season("某剧 Season 2"), "season2");
    }

    #[test]
    fn name_matching_rules() {
        assert!(name_matches("流浪地球", "流浪地球 HD"));
        // normalize_name 会去掉「第N季」，所以 name_matches 本身不区分季数（与原版一致），季数由 same_title 保护
        assert!(name_matches("某剧第一季", "某剧第二季"));
        assert!(name_matches("权力的游戏", "权力的游戏第二季"));
        assert!(!name_matches("某电影解说", "某电影"));
        assert!(!name_matches("", "x"));
    }

    #[test]
    fn same_title_respects_season() {
        assert!(same_title("某剧（第一季）", "某剧第一季"));
        assert!(!same_title("某剧第一季", "某剧第二季"));
        assert!(same_title("流浪地球", "流浪地球 国语"));
        assert!(same_title("流浪地球", "流浪地球"));
    }

    #[test]
    fn kind_and_year() {
        assert_eq!(media_kind("动作片", ""), 1);
        assert_eq!(media_kind("国产剧", ""), 2);
        assert_eq!(media_kind("", "更新至8集"), 2);
        assert_eq!(media_kind("", "HD"), 1);
        assert!(year_compatible("2019", "2021"));
        assert!(!year_compatible("2019", "2023"));
        assert!(year_compatible("", "2023"));
        let a = json!({"typeName":"动作片","year":"2019"});
        let b = json!({"typeName":"国产剧","year":"2019"});
        assert!(!compatible(&a, &b));
        assert!(compatible(&a, &a));
    }
}
