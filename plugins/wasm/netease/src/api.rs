use std::collections::BTreeMap;

use serde_json::{json, map::Entry, Map, Value};

use crate::crypto::{eapi_encode, weapi_encode};
use crate::sdk::{
    check_business, clean, cookie_value, form_urlencode, https_cover, lyric, parse_cookies,
    positive, response, value_as_i64, FetchFn, HttpReply, AUTH, INVALID, SEARCH_LIMIT,
};

const WEAPI_DOMAIN: &str = "https://music.163.com";
const EAPI_DOMAIN: &str = "https://interface.music.163.com";
const WEAPI_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36 Edg/124.0.0.0";
const EAPI_UA: &str = "NeteaseMusic 9.0.90/5038 (iPhone; iOS 16.2; zh_CN)";

// NetEase release timestamps use midnight in China (16:00 UTC the previous day).
// Convert the local day to a civil date using Howard Hinnant's algorithm.
fn release_date(ms: i64) -> Option<String> {
    if ms <= 0 {
        return None;
    }
    let days = ms.checked_add(8 * 3_600_000)?.div_euclid(86_400_000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year <= 9999).then(|| format!("{year:04}-{m:02}-{d:02}"))
}

fn cookie_header(cookies: &BTreeMap<String, String>) -> String {
    let mut merged: Vec<(&str, &str)> = Vec::with_capacity(cookies.len() + 6);
    for (k, v) in cookies {
        merged.push((k.as_str(), v.as_str()));
    }
    for (k, v) in [
        ("__remember_me", "true"),
        ("os", "pc"),
        ("appver", "3.1.17.204416"),
        ("channel", "netease"),
        ("deviceId", "WildStringSourcePlugin"),
    ] {
        if !cookies.contains_key(k) {
            merged.push((k, v));
        }
    }
    merged
        .into_iter()
        // Set-Cookie values are already in their wire representation.
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn eapi_header_value(cookies: &BTreeMap<String, String>) -> Value {
    let mut obj = Map::new();
    obj.insert("osver".into(), json!("16.2"));
    obj.insert(
        "deviceId".into(),
        json!(cookies
            .get("deviceId")
            .map(String::as_str)
            .unwrap_or("WildStringSourcePlugin")),
    );
    obj.insert(
        "os".into(),
        json!(cookies.get("os").map(String::as_str).unwrap_or("iPhone OS")),
    );
    obj.insert(
        "appver".into(),
        json!(cookies
            .get("appver")
            .map(String::as_str)
            .unwrap_or("9.0.90")),
    );
    obj.insert("versioncode".into(), json!("140"));
    obj.insert("resolution".into(), json!("1920x1080"));
    obj.insert(
        "__csrf".into(),
        json!(cookies.get("__csrf").map(String::as_str).unwrap_or("")),
    );
    obj.insert(
        "channel".into(),
        json!(cookies
            .get("channel")
            .map(String::as_str)
            .unwrap_or("distribution")),
    );
    if let Some(v) = cookies.get("MUSIC_U") {
        if !v.is_empty() {
            obj.insert("MUSIC_U".into(), json!(v));
        }
    }
    if let Some(v) = cookies.get("MUSIC_A") {
        if !v.is_empty() {
            obj.insert("MUSIC_A".into(), json!(v));
        }
    }
    if let Some(v) = cookies.get("NMTID") {
        if !v.is_empty() {
            obj.insert("NMTID".into(), json!(v));
        }
    }
    Value::Object(obj)
}

fn check_netease_response(reply: HttpReply) -> Result<Value, String> {
    let body = response(reply)?;
    check_business(&body, &[("code", &[0, 200]), ("error_code", &[0])])?;
    Ok(body)
}

fn post_weapi(
    fetch: FetchFn,
    api_path: &str,
    mut payload: Value,
    cookie_raw: &str,
) -> Result<HttpReply, String> {
    let cookies = parse_cookies(cookie_raw);
    payload["csrf_token"] = json!(cookies.get("__csrf").map(String::as_str).unwrap_or(""));
    payload["e_r"] = json!(false);
    let json_body = payload.to_string();
    let body = weapi_encode(&json_body, &format!("{api_path}:{json_body}"));
    let rel = api_path.strip_prefix("/api/").unwrap_or(api_path);
    let url = format!("{WEAPI_DOMAIN}/weapi/{rel}");
    let mut headers = BTreeMap::new();
    headers.insert(
        "Content-Type".into(),
        "application/x-www-form-urlencoded".into(),
    );
    headers.insert("Referer".into(), WEAPI_DOMAIN.into());
    headers.insert("User-Agent".into(), WEAPI_UA.into());
    headers.insert("Cookie".into(), cookie_header(&cookies));
    fetch("POST", &url, headers, body.as_bytes(), false)
}

fn call_eapi(
    fetch: FetchFn,
    api_path: &str,
    mut payload: Map<String, Value>,
    cookie_raw: &str,
) -> Result<Value, String> {
    let cookies = parse_cookies(cookie_raw);
    payload.insert("e_r".into(), json!(false));
    payload.insert("header".into(), eapi_header_value(&cookies));
    let json_body = serde_json::to_string(&Value::Object(payload))
        .map_err(|_| "source_plugin_worker_failed".to_string())?;
    let body = eapi_encode(api_path, &json_body);
    let rel = api_path.strip_prefix("/api/").unwrap_or(api_path);
    let url = format!("{EAPI_DOMAIN}/eapi/{rel}");
    let mut headers = BTreeMap::new();
    headers.insert(
        "Content-Type".into(),
        "application/x-www-form-urlencoded".into(),
    );
    headers.insert("User-Agent".into(), EAPI_UA.into());
    headers.insert("Cookie".into(), cookie_header(&cookies));
    check_netease_response(fetch("POST", &url, headers, body.as_bytes(), false)?)
}

fn unikey(value: &Value) -> Result<&str, &'static str> {
    value["unikey"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(INVALID)
}

pub fn auth_qr_start(fetch: FetchFn, _value: &Value) -> Result<Value, String> {
    let data = post_weapi(fetch, "/api/login/qrcode/unikey", json!({"type": 1}), "")
        .and_then(check_netease_response)?;
    let key = unikey(&data).or_else(|_| unikey(&data["data"]))?;
    Ok(json!({
        "qr_url": format!("{WEAPI_DOMAIN}/login?codekey={}", form_urlencode(key)),
        "session": {"unikey": key},
        "expires_in": 180,
        "hint": "请打开网易云音乐手机 App 扫码确认登录",
    }))
}

pub fn auth_qr_poll(fetch: FetchFn, value: &Value) -> Result<Value, String> {
    let key = unikey(&value["session"])?;
    let reply = post_weapi(
        fetch,
        "/api/login/qrcode/client/login",
        json!({"type": 1, "key": key}),
        "",
    )?;
    qr_status(reply)
}

fn qr_status(reply: HttpReply) -> Result<Value, String> {
    let header_cookies = reply.cookies();
    let data = response(reply)?;
    // QR status messages can legitimately ask the user to sign in.
    match value_as_i64(data.get("code")) {
        Some(800) => Ok(json!({"status": "expired"})),
        Some(801) => Ok(json!({"status": "waiting"})),
        Some(802) => Ok(json!({"status": "scanned"})),
        Some(803) => {
            let mut cookies = parse_cookies(data["cookie"].as_str().unwrap_or_default());
            cookies.extend(header_cookies);
            let mut fields = Vec::new();
            for key in ["MUSIC_U", "__csrf", "NMTID"] {
                match cookies.get(key).filter(|v| cookie_value(v)) {
                    Some(v) => fields.push(format!("{key}={v}")),
                    None if key == "MUSIC_U" => return Err(AUTH.into()),
                    None => {}
                }
            }
            Ok(json!({"status": "authorized", "secrets": {"cookie": fields.join("; ")}}))
        }
        _ => {
            check_business(&data, &[("code", &[0, 200]), ("error_code", &[0])])?;
            Err(INVALID.into())
        }
    }
}

fn numeric_id(record: &Value) -> Option<i64> {
    value_as_i64(record.get("id")).filter(|&id| id > 0)
}

fn name(record: &Value) -> String {
    clean(record["name"].as_str().unwrap_or_default())
}

fn title_and_artists(song: &Value) -> Result<(String, Vec<String>), String> {
    let title = name(song);
    if title.is_empty() {
        return Err(INVALID.into());
    }
    let mut names = Vec::new();
    for key in ["ar", "artists"] {
        if let Some(artists) = song[key].as_array() {
            for artist in artists {
                let artist = name(artist);
                if !artist.is_empty() && !names.contains(&artist) {
                    names.push(artist);
                }
            }
            if !names.is_empty() {
                break;
            }
        }
    }
    Ok((title, names))
}

fn song_album(song: &Value) -> &Value {
    if song["al"]
        .as_object()
        .is_some_and(|album| !album.is_empty())
    {
        &song["al"]
    } else {
        &song["album"]
    }
}

fn duration_ms(song: &Value) -> Option<i64> {
    ["dt", "duration"]
        .into_iter()
        .find_map(|key| value_as_i64(song.get(key)).filter(|&ms| ms > 0))
}

fn cover(album: &Value) -> Option<String> {
    let url = https_cover(album["picUrl"].as_str()?)?;
    let Some((base, query)) = url.split_once('?') else {
        return Some(url);
    };
    // Keep unrelated parameters, including any opaque access tokens.
    let query = query
        .split('&')
        .filter(|part| {
            !matches!(
                part.split('=').next(),
                Some("param" | "thumbnail" | "imageView" | "quality")
            )
        })
        .collect::<Vec<_>>()
        .join("&");
    Some(if query.is_empty() {
        base.to_owned()
    } else {
        format!("{base}?{query}")
    })
}

pub fn handle_search(fetch: FetchFn, value: &Value, cookie: &str) -> Result<Value, String> {
    let query = value.as_str().ok_or(INVALID)?.trim();
    if query.is_empty() {
        return Ok(json!([]));
    }
    let mut payload = Map::new();
    payload.insert("s".into(), json!(query));
    payload.insert("type".into(), json!(1));
    payload.insert("limit".into(), json!(SEARCH_LIMIT));
    payload.insert("offset".into(), json!(0));
    payload.insert("total".into(), json!(true));
    let data = call_eapi(fetch, "/api/cloudsearch/pc", payload, cookie)?;
    let result = &data["result"];
    if result["songs"].is_null() && value_as_i64(result.get("songCount")) == Some(0) {
        return Ok(json!([]));
    }
    let songs = result["songs"].as_array().ok_or(INVALID)?;
    let mut out = Vec::new();
    for song in songs.iter().take(SEARCH_LIMIT) {
        let id = numeric_id(song).ok_or(INVALID)?;
        let (title, artists) = title_and_artists(song)?;
        let album = song_album(song);
        out.push(json!({
            "id": id.to_string(),
            "title": title,
            "artists": artists,
            "album": name(album),
            "duration_ms": duration_ms(song),
            "release_id": numeric_id(album).map(|id| id.to_string()).unwrap_or_default(),
            "source_url": format!("{WEAPI_DOMAIN}/song?id={id}"),
        }));
    }
    Ok(Value::Array(out))
}

pub fn handle_metadata(fetch: FetchFn, value: &Value, cookie: &str) -> Result<Value, String> {
    let candidates = value["candidates"].as_array().ok_or(INVALID)?;
    let include_release = value["include_release"].as_bool().unwrap_or(false);
    let mut requested = Vec::new();
    for candidate in candidates.iter().take(16) {
        let id = numeric_id(candidate).ok_or(INVALID)?;
        if !requested.iter().any(|&(seen, _)| seen == id) {
            requested.push((id, candidate));
        }
    }
    if requested.is_empty() {
        return Ok(json!([]));
    }
    let ids = requested.iter().map(|(id, _)| json!({"id": id})).collect();
    let payload = json!({"c": Value::Array(ids).to_string()});
    let result = post_weapi(fetch, "/api/v3/song/detail", payload, cookie)
        .and_then(check_netease_response)?;
    let mut songs = Vec::new();
    for song in result["songs"].as_array().ok_or(INVALID)? {
        songs.push((numeric_id(song).ok_or(INVALID)?, song));
    }

    let mut albums = Map::new();
    let mut output = Vec::new();
    for (id, candidate) in requested {
        let Some(&(_, song)) = songs.iter().find(|(song_id, _)| *song_id == id) else {
            continue;
        };
        let (title, artists) = title_and_artists(song)?;
        let album = song_album(song);
        let aid = numeric_id(album);
        let details = if let Some(aid) = aid.filter(|_| include_release) {
            match albums.entry(aid.to_string()) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let mut data =
                        post_weapi(fetch, &format!("/api/v1/album/{aid}"), json!({}), cookie)
                            .and_then(check_netease_response)?;
                    let release = data["album"].take();
                    if release.as_object().is_none_or(Map::is_empty)
                        || (release.get("id").is_some() && numeric_id(&release) != Some(aid))
                    {
                        return Err(INVALID.into());
                    }
                    entry.insert(release)
                }
            }
        } else {
            album
        };
        let mut album_name = name(details);
        if album_name.is_empty() {
            album_name = name(album);
        }
        let mut fields = json!({"title": title, "artists": artists});
        if !album_name.is_empty() {
            fields["album"] = json!(album_name);
        }
        if include_release {
            if let Some(date) = [details, album, song]
                .into_iter()
                .find_map(|item| value_as_i64(item.get("publishTime")).and_then(release_date))
            {
                fields["release_date"] = json!(date);
            }
        }
        if let Some(no) = positive(&song["no"]) {
            fields["track_number"] = json!(no);
        }
        if let Some(cd) = positive(&song["cd"]) {
            fields["disc_number"] = json!(cd);
        }
        let mut item = candidate.clone();
        item["id"] = json!(id.to_string());
        item["release_id"] = json!(aid.map(|n| n.to_string()).unwrap_or_default());
        item["title"] = json!(title);
        item["artists"] = json!(artists);
        item["album"] = json!(album_name);
        item["duration_ms"] = json!(duration_ms(song)
            .or_else(|| value_as_i64(candidate.get("duration_ms")).filter(|&ms| ms > 0)));
        item["source_url"] = json!(format!("{WEAPI_DOMAIN}/song?id={id}"));
        item["fields"] = fields;
        item["cover_url"] = json!(if include_release {
            cover(details).or_else(|| cover(album))
        } else {
            None
        });
        item["raw"] = json!({"song": song, "album": details});
        output.push(item);
    }
    Ok(Value::Array(output))
}

fn lyric_layer(data: &Value, key: &str) -> Result<String, String> {
    let layer = &data[key];
    if layer.is_null() {
        return Ok(String::new());
    }
    let text = layer["lyric"].as_str().ok_or(INVALID)?;
    if key == "yrc" && text.contains('{') {
        // YRC may start with JSON credits even when it has no timed words.
        let lines = text
            .trim_start_matches('\u{feff}')
            .lines()
            .filter(|line| !line.trim_start().starts_with('{'))
            .collect::<Vec<_>>();
        return Ok(lyric(&lines.join("\n")));
    }
    Ok(lyric(text))
}

pub fn handle_lyrics(fetch: FetchFn, value: &Value, cookie: &str) -> Result<Value, String> {
    let id = numeric_id(value).ok_or(INVALID)?;
    let mut payload = Map::new();
    payload.insert("id".into(), json!(id.to_string()));
    payload.insert("cp".into(), json!(false));
    for key in ["tv", "lv", "rv", "kv", "yv", "ytv", "yrv"] {
        payload.insert(key.into(), json!(0));
    }
    let data = call_eapi(fetch, "/api/song/lyric/v1", payload, cookie)?;
    if data["nolyric"] == true || data["uncollected"] == true {
        return Ok(Value::Null);
    }
    if data["yrc"].is_null() && data["lrc"].is_null() {
        return Err(INVALID.into());
    }
    let yrc = lyric_layer(&data, "yrc")?;
    let is_yrc = yrc.lines().any(|line| {
        line.trim_start()
            .strip_prefix('[')
            .and_then(|line| line.split_once(']'))
            .is_some_and(|(timing, words)| {
                timing.contains(',') && words.trim_start().starts_with('(')
            })
    });
    let (format, original) = if is_yrc {
        ("yrc", yrc)
    } else {
        let lrc = lyric_layer(&data, "lrc")?;
        if lrc.is_empty() {
            return if yrc.is_empty() {
                Ok(Value::Null)
            } else {
                Err(INVALID.into())
            };
        }
        ("lrc", lrc)
    };
    let companion = |word, line| {
        let (preferred, fallback) = if is_yrc { (word, line) } else { (line, word) };
        let text = lyric_layer(&data, preferred)?;
        if text.is_empty() {
            lyric_layer(&data, fallback)
        } else {
            Ok(text)
        }
    };
    Ok(json!({
        "format": format,
        "original": original,
        "translation": companion("ytlrc", "tlyric")?,
        "romanization": companion("yromalrc", "romalrc")?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_session_keeps_raw_key_and_escapes_only_the_url() {
        let start = auth_qr_start(
            |method, url, headers, _, _| {
                assert_eq!(method, "POST");
                assert_eq!(url, "https://music.163.com/weapi/login/qrcode/unikey");
                assert!(!headers["Cookie"].contains("MUSIC_U"));
                Ok(HttpReply {
                    status: 200,
                    body: br#"{"code":200,"unikey":"test+/="}"#.to_vec(),
                    ..Default::default()
                })
            },
            &Value::Null,
        )
        .unwrap();
        assert_eq!(
            start["qr_url"],
            "https://music.163.com/login?codekey=test%2B%2F%3D"
        );
        assert_eq!(start["session"], json!({"unikey":"test+/="}));
        assert_eq!(start["expires_in"], 180);
        assert_eq!(
            auth_qr_poll(|_, _, _, _, _| unreachable!(), &json!({"session":{}})).unwrap_err(),
            INVALID
        );
    }

    #[test]
    fn qr_poll_only_returns_credentials_after_confirmation() {
        let poll = |body: Value, headers: Value| {
            qr_status(HttpReply {
                status: 200,
                body: body.to_string().into_bytes(),
                headers,
            })
        };
        let headers =
            json!({"set-cookie":"MUSIC_U=fixture=; Path=/; HttpOnly; __csrf=test; Secure"});
        for (code, status) in [(800, "expired"), (801, "waiting"), (802, "scanned")] {
            assert_eq!(
                poll(json!({"code":code,"message":"请登录"}), headers.clone()).unwrap(),
                json!({"status":status})
            );
        }
        assert_eq!(
            poll(json!({"code":"803", "cookie":"MUSIC_U=old"}), headers).unwrap(),
            json!({"status":"authorized", "secrets":{"cookie":"MUSIC_U=fixture=; __csrf=test"}})
        );
        assert_eq!(
            poll(
                json!({"code":803, "cookie":"MUSIC_U=fixture; NMTID=test; Path=/"}),
                Value::Null
            )
            .unwrap(),
            json!({"status":"authorized", "secrets":{"cookie":"MUSIC_U=fixture; NMTID=test"}})
        );
        assert_eq!(
            poll(
                json!({"code":803, "cookie":"MUSIC_U= ; __csrf=test"}),
                Value::Null
            )
            .unwrap_err(),
            AUTH
        );
        assert_eq!(
            poll(json!({"code":-460}), Value::Null).unwrap_err(),
            crate::sdk::LIMITED
        );
        assert_eq!(poll(json!({}), Value::Null).unwrap_err(), INVALID);
    }

    #[test]
    fn release_date_observes_china_midnight() {
        assert_eq!(
            release_date(1_704_038_399_999).as_deref(),
            Some("2023-12-31")
        );
        assert_eq!(
            release_date(1_704_038_400_000).as_deref(),
            Some("2024-01-01")
        );
        assert_eq!(
            release_date(1_704_067_200_000).as_deref(),
            Some("2024-01-01")
        );
        assert_eq!(release_date(0), None);
        assert_eq!(release_date(i64::MAX), None);
    }

    #[test]
    fn original_cover_keeps_unrelated_query_parameters() {
        let album = json!({"picUrl":"//p1.music.126.net/cover.jpg?imageView&thumbnail=200y200&quality=80&token=abc%2Bdef"});
        assert_eq!(
            cover(&album).as_deref(),
            Some("https://p1.music.126.net/cover.jpg?token=abc%2Bdef")
        );
        assert_eq!(
            cover(&json!({"picUrl": "http://p1.music.126.net/a?param=50y50"})).as_deref(),
            Some("https://p1.music.126.net/a")
        );
        assert_eq!(cover(&json!({"picUrl": "data:bad"})), None);
    }
}
