use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use super::MUSICU;
use crate::sdk::{
    check_business, check_status, cookie_value, form_urlencode, response, text, value_as_i64,
    Engine, FetchFn, AUTH, BASE64, INVALID, UPSTREAM,
};

const REFERER: &str = "https://xui.ptlogin2.qq.com/";
const REDIRECT: &str = "https://y.qq.com/portal/wx_redirect.html";

fn hash33(value: &str, seed: u32) -> u32 {
    value
        .bytes()
        .fold(seed, |h, b| h.wrapping_mul(33).wrapping_add(u32::from(b)))
        & 0x7fff_ffff
}

pub fn auth_qr_start(fetch: FetchFn, _: &Value) -> Result<Value, String> {
    let reply = fetch(
        "GET",
        "https://ssl.ptlogin2.qq.com/ptqrshow?appid=716027609&e=2&l=M&s=3&d=72&v=4&daid=383&pt_3rd_aid=100497308",
        BTreeMap::from([("Referer".into(), REFERER.into())]),
        &[],
        false,
    )?;
    check_status(reply.status)?;
    if !reply.body.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(INVALID.into());
    }
    let cookies = reply.cookies();
    let qrsig = cookies
        .get("qrsig")
        .filter(|s| cookie_value(s))
        .ok_or(INVALID)?;
    Ok(json!({
        "qr_image_data_url": format!("data:image/png;base64,{}", BASE64.encode(reply.body)),
        "session": {"qrsig": qrsig},
        "expires_in": 180,
        "hint": "请打开手机 QQ 扫码授权登录 QQ 音乐（也可直接在下方手动粘贴 Cookie）"
    }))
}

pub fn auth_qr_poll(fetch: FetchFn, value: &Value) -> Result<Value, String> {
    let qrsig = value["session"]["qrsig"]
        .as_str()
        .filter(|s| cookie_value(s))
        .ok_or(INVALID)?;
    let mut url = format!(
        "https://ssl.ptlogin2.qq.com/ptqrlogin?u1=https%3A%2F%2Fgraph.qq.com%2Foauth2.0%2Flogin_jump\
         &ptqrtoken={}&ptredirect=0&h=1&t=1&g=1&from_ui=1&ptlang=2052\
         &js_ver=20102616&js_type=1&pt_uistyle=40&aid=716027609&daid=383&pt_3rd_aid=100497308&has_onekey=1",
        hash33(qrsig, 0)
    );
    // Some WASI hosts start the clock at 2022-01-01 on each call.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    if now.as_secs() > 1_640_995_200 {
        url.push_str(&format!("&action=0-0-{}", now.as_millis()));
    }
    let reply = fetch(
        "GET",
        &url,
        BTreeMap::from([
            ("Referer".into(), REFERER.into()),
            ("Cookie".into(), format!("qrsig={qrsig}")),
        ]),
        &[],
        false,
    )?;
    check_status(reply.status)?;
    let callback = str::from_utf8(&reply.body)
        .map_err(|_| INVALID)?
        .trim()
        .trim_end_matches(';')
        .strip_prefix("ptuiCB(")
        .and_then(|s| s.strip_suffix(')'))
        .ok_or(INVALID)?;
    let mut args = callback
        .split(',')
        .map(|s| s.trim().strip_prefix('\'')?.strip_suffix('\''));
    match args.next().flatten().ok_or(INVALID)? {
        "66" => return Ok(json!({"status": "waiting"})),
        "67" => return Ok(json!({"status": "scanned"})),
        "65" => return Ok(json!({"status": "expired"})),
        "68" => return Err(AUTH.into()),
        "0" => {}
        _ => return Err(INVALID.into()),
    }

    // Select one login method before spending the single-use code.
    let check_sig = args.nth(1).flatten().ok_or(INVALID)?;
    let (module, method) = match check_sig.split_once('?') {
        Some(("https://ptlogin2.y.qq.com/check_sig", _)) => ("music.login.LoginServer", "Login"),
        Some(("https://ssl.ptlogin2.graph.qq.com/check_sig", _)) => {
            ("QQConnectLogin.LoginServer", "QQLogin")
        }
        _ => return Err(INVALID.into()),
    };
    let code = authorize(fetch, check_sig, reply.header("date"))?;
    exchange(fetch, module, method, &code)
}

fn exchange(fetch: FetchFn, module: &str, method: &str, code: &str) -> Result<Value, String> {
    let payload = json!({
        "comm": {"ct": "24", "cv": "4747474", "platform": "yqq.json", "format": "json", "tmeLoginType": 2},
        "req_0": {"module": module, "method": method, "param": {"code": code}}
    });
    let reply = fetch(
        "POST",
        MUSICU,
        BTreeMap::from([
            ("Content-Type".into(), "application/json".into()),
            ("Referer".into(), "https://y.qq.com/".into()),
        ]),
        payload.to_string().as_bytes(),
        false,
    )?;
    let cookies = reply.cookies();
    let body = response(reply)?;
    let data = &body["req_0"]["data"];
    for part in [&body, &body["req_0"], data] {
        match value_as_i64(part.get("code")) {
            Some(1000 | 20261 | 20271 | 20272 | 20274 | 20277..=20279 | 20450) => {
                return Err(AUTH.into());
            }
            _ => check_business(part, &[("code", &[0])])?,
        }
    }
    let uin = ["str_musicid", "musicid", "uin"]
        .iter()
        .find_map(|name| value_as_i64(data.get(name)));
    let (uin, key) = match (uin, text(data, &["musickey", "qm_keyst"])) {
        (Some(id), key) if !key.is_empty() => (id, key),
        _ => (
            cookies
                .get("uin")
                .and_then(|s| s.parse().ok())
                .ok_or(INVALID)?,
            cookies.get("qm_keyst").ok_or(INVALID)?.as_str(),
        ),
    };
    if uin <= 0 || !cookie_value(key) {
        return Err(INVALID.into());
    }
    Ok(json!({
        "status": "authorized",
        "secrets": {"cookie": format!("uin={uin}; qm_keyst={key}")},
    }))
}

fn authorize(fetch: FetchFn, check_sig: &str, poll_date: Option<&str>) -> Result<String, String> {
    let reply = fetch(
        "GET",
        check_sig,
        BTreeMap::from([("Referer".into(), REFERER.into())]),
        &[],
        true,
    )?;
    if reply.status != 302 {
        check_status(reply.status)?;
    }
    let cookies = reply.cookies();
    let token = hash33(
        cookies
            .get("p_skey")
            .filter(|s| cookie_value(s))
            .ok_or(AUTH)?,
        5381,
    );
    let cookie = ["p_skey", "p_uin", "skey", "uin", "pt4_token"]
        .into_iter()
        .filter_map(|name| cookies.get(name).map(|value| format!("{name}={value}")))
        .collect::<Vec<_>>()
        .join("; ");
    let time = [reply.header("date"), poll_date]
        .into_iter()
        .flatten()
        .find_map(|date| httpdate::parse_http_date(date).ok())
        .unwrap_or_else(SystemTime::now)
        .duration_since(UNIX_EPOCH)
        .map_err(|_| UPSTREAM)?;
    if time.as_secs() <= 1_640_995_200 {
        return Err(UPSTREAM.into());
    }
    let auth_time = time.as_millis();
    let redirect = form_urlencode(&format!("{REDIRECT}?login_type=1&surl=https://y.qq.com/"));
    let form = format!(
        "response_type=code&client_id=100497308&redirect_uri={redirect}&scope=get_user_info\
         &state=state&switch=&from_ptlogin=1&src=1&update_auth=1&openapi=1010_1030&g_tk={token}&auth_time={auth_time}"
    );
    let reply = fetch(
        "POST",
        "https://graph.qq.com/oauth2.0/authorize",
        BTreeMap::from([
            (
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ),
            ("Cookie".into(), cookie),
        ]),
        form.as_bytes(),
        true,
    )?;
    if reply.status != 302 {
        check_status(reply.status)?;
    }
    let (target, query) = reply
        .header("location")
        .and_then(|url| url.split_once('?'))
        .ok_or(AUTH)?;
    if target != REDIRECT {
        return Err(INVALID.into());
    }
    let code = query
        .split('&')
        .find_map(|part| part.strip_prefix("code="))
        .filter(|s| !s.is_empty())
        .ok_or(AUTH)?;
    Ok(code.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdk::HttpReply;

    #[test]
    fn png_session_and_poll_states() {
        let start = auth_qr_start(
            |_, _, _, _, _| {
                Ok(HttpReply {
                    status: 200,
                    body: b"\x89PNG\r\n\x1a\n".to_vec(),
                    headers: json!({"set-cookie": "qrsig=test==; Path=/; Secure"}),
                })
            },
            &Value::Null,
        )
        .unwrap();
        assert_eq!(start["session"]["qrsig"], "test==");
        assert_eq!(
            start["qr_image_data_url"],
            "data:image/png;base64,iVBORw0KGgo="
        );
        for (code, status) in [("65", "expired"), ("66", "waiting"), ("67", "scanned")] {
            let result = auth_qr_poll(
                |_, _, headers, _, _| {
                    let code = headers["Cookie"].strip_prefix("qrsig=").unwrap();
                    Ok(HttpReply {
                        status: 200,
                        body: format!("ptuiCB('{code}','0','');").into_bytes(),
                        ..Default::default()
                    })
                },
                &json!({"session":{"qrsig":code}}),
            )
            .unwrap();
            assert_eq!(result, json!({"status":status}));
        }
        let confirmed = exchange(
            |_, _, _, _, _| {
                Ok(HttpReply {
                    status: 200,
                    body:
                        br#"{"code":0,"req_0":{"code":0,"data":{"uin":"42","qm_keyst":"test=="}}}"#
                            .to_vec(),
                    ..Default::default()
                })
            },
            "music.login.LoginServer",
            "Login",
            "fixture",
        )
        .unwrap();
        assert_eq!(
            confirmed,
            json!({"status":"authorized", "secrets":{"cookie":"uin=42; qm_keyst=test=="}})
        );
    }

    #[test]
    fn separates_poll_and_oauth_tokens() {
        assert_eq!(hash33("qr-fixture", 0), 1_493_550_519);
        assert_eq!(hash33("pkey-fixture", 5381), 1_489_596_498);
    }

    #[test]
    fn rejects_invalid_sessions_before_sending_a_cookie() {
        for value in ["", "a;b=c", "a\r\nb", "a b"] {
            let session = json!({"session": {"qrsig": value}});
            let result = auth_qr_poll(|_, _, _, _, _| panic!("unexpected request"), &session);
            assert_eq!(result.unwrap_err(), INVALID);
        }
    }

    #[test]
    fn failed_exchange_never_returns_a_cookie() {
        let result = exchange(
            |_, _, _, _, _| {
                Ok(HttpReply {
                    status: 200,
                    headers: json!({"set-cookie": "uin=123; qm_keyst=fixture"}),
                    body: br#"{"code":0,"req_0":{"code":104401}}"#.to_vec(),
                })
            },
            "music.login.LoginServer",
            "Login",
            "fixture",
        );
        assert_eq!(result.unwrap_err(), AUTH);
    }
}
