mod host;
mod lyrics;
mod text;

pub use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
pub use host::{run, FetchFn, HttpReply};
pub use lyrics::{lrc_stamp, lyric};
use text::decode_entities;
pub use text::{clean, form_urlencode, https_cover, release_date};

use serde_json::Value;
use std::collections::BTreeMap;

pub const SEARCH_LIMIT: usize = 8;
pub const INVALID: &str = "source_plugin_invalid_response";
pub const LIMITED: &str = "source_plugin_rate_limited";
pub const AUTH: &str = "source_plugin_auth_failed";
pub const UPSTREAM: &str = "source_plugin_upstream_error";

pub fn check_status(status: u16) -> Result<(), String> {
    match status {
        200..=299 => Ok(()),
        429 => Err(LIMITED.into()),
        401 | 403 => Err(AUTH.into()),
        _ => Err(UPSTREAM.into()),
    }
}

pub fn response(reply: HttpReply) -> Result<Value, String> {
    check_status(reply.status)?;
    let body: Value = serde_json::from_slice(&reply.body).map_err(|_| INVALID)?;
    if !body.is_object() {
        return Err(INVALID.into());
    }
    Ok(body)
}

// An explicit throttle must win over generic messages such as "try again later".
pub fn check_business(body: &Value, codes: &[(&str, &[i64])]) -> Result<(), String> {
    let mut error = None;
    for &(key, success) in codes {
        let Some(value) = body.get(key) else { continue };
        match value_as_i64(Some(value)) {
            Some(n) if success.contains(&n) => {}
            Some(429 | -447 | -460 | -462 | 2001 | 104604) => return Err(LIMITED.into()),
            Some(401 | 403 | 301 | -6 | 104401 | 104400) => error = Some(AUTH),
            Some(_) => {
                error.get_or_insert(UPSTREAM);
            }
            None => {
                error.get_or_insert(INVALID);
            }
        }
    }
    for key in ["msg", "message", "errmsg", "error_msg", "error", "errMsg"] {
        let Some(message) = body[key].as_str() else {
            continue;
        };
        let msg = message.to_ascii_lowercase();
        let contains = |terms: &[&str]| terms.iter().any(|s| msg.contains(s));
        if contains(&[
            "频繁",
            "频率过高",
            "限流",
            "次数过多",
            "too many requests",
            "rate limit",
        ]) {
            return Err(LIMITED.into());
        }
        if contains(&["未登录", "请登录", "请先登录", "重新登录", "unauthorized"])
            || (contains(&["登录", "凭据", "凭证", "token", "cookie"])
                && contains(&["过期", "失效", "无效", "expired", "invalid"]))
        {
            error = Some(AUTH);
        }
        if contains(&[
            "验证码",
            "安全验证",
            "风控",
            "访问受限",
            "繁忙",
            "服务忙",
            "稍后再试",
            "captcha",
            "server busy",
            "bad gateway",
        ]) {
            error.get_or_insert(UPSTREAM);
        }
    }
    match error {
        Some(code) => Err(code.into()),
        None => Ok(()),
    }
}

pub fn value_as_i64(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

pub fn positive(value: &Value) -> Option<u32> {
    let n = value_as_i64(Some(value))?;
    (1..=99999).contains(&n).then_some(n as u32)
}

pub fn text<'a>(value: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter()
        .find_map(|key| value[key].as_str().map(str::trim).filter(|s| !s.is_empty()))
        .unwrap_or("")
}

pub fn cookie_value(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b',' | b';' | b'\\'))
}

pub fn parse_cookies(raw: &str) -> BTreeMap<String, String> {
    raw.split(';')
        .filter_map(|part| {
            let (k, v) = part.split_once('=')?;
            let key = k.trim();
            (!key.is_empty()).then(|| (key.to_owned(), v.trim().to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn error_precedence_preserves_throttling_and_expired_credentials() {
        let codes: &[(&str, &[i64])] = &[("code", &[0]), ("error_code", &[0])];
        for (body, expected) in [
            (
                json!({"code": 500, "error_code": "429", "msg": "服务忙"}),
                LIMITED,
            ),
            (json!({"code": 0, "message": "Cookie 已过期"}), AUTH),
            (json!({"code": 0, "msg": "请先登录"}), AUTH),
            (json!({"code": true}), INVALID),
            (json!({"code": 405, "msg": "验证码拦截"}), UPSTREAM),
        ] {
            assert_eq!(check_business(&body, codes).unwrap_err(), expected);
        }
    }
}
