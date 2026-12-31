use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::sdk::{
    check_business, clean, cookie_value, form_urlencode, https_cover, lrc_stamp, lyric,
    parse_cookies, positive, release_date, response, text, value_as_i64, Engine, FetchFn,
    HttpReply, AUTH, BASE64, INVALID, LIMITED, SEARCH_LIMIT, UPSTREAM,
};
use md5::{Digest, Md5};
use serde_json::{json, Value};

const GATEWAY_DOMAIN: &str = "https://gateway.kugou.com";
const LYRICS_DOMAIN: &str = "https://lyrics.kugou.com";
const LOGIN_DOMAIN: &str = "https://login-user.kugou.com";
const QR_PAGE: &str = "https://h5.kugou.com/apps/loginQRCode/html/index.html";
const APPID: &str = "1005";
const CLIENTVER: &str = "20489";
const ANDROID_SIGN_SALT: &str = "OIlwieks28dk2k092lksi2UIkp";
const WEB_SIGN_SALT: &str = "NVPh5oo715z5DIWAeQlhMDsWXXQV4hwt";
const KRC_KEY: [u8; 16] = [
    64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105,
];

fn signature(params: &BTreeMap<String, String>, body: &str, salt: &str) -> String {
    let mut buf = String::from(salt);
    for (k, v) in params {
        buf.push_str(k);
        buf.push('=');
        buf.push_str(v);
    }
    buf.push_str(body);
    buf.push_str(salt);
    let mut hasher = Md5::new();
    hasher.update(buf.as_bytes());
    hex::encode(hasher.finalize())
}

fn client_time(fetch: FetchFn, date: Option<&str>) -> Result<String, String> {
    // wazero's default wall clock starts at 2022-01-01 for every invocation.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if now > 1_640_995_200 {
        return Ok(now.to_string());
    }
    // The unsigned lyric search usually already supplied the server time.
    let probe;
    let date = match date {
        Some(date) => date,
        None => {
            let headers = BTreeMap::from([("Cache-Control".into(), "no-cache".into())]);
            probe = fetch("HEAD", GATEWAY_DOMAIN, headers, &[], false)?;
            if probe.status == 429 {
                return Err(LIMITED.into());
            }
            probe.header("date").ok_or(UPSTREAM)?
        }
    };
    let time = httpdate::parse_http_date(date).map_err(|_| UPSTREAM)?;
    Ok(time
        .duration_since(UNIX_EPOCH)
        .map_err(|_| UPSTREAM)?
        .as_secs()
        .to_string())
}

fn default_params(
    cookie: &str,
    clienttime: String,
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let cookies = parse_cookies(cookie);
    let dfid = cookies.get("dfid").map(String::as_str).unwrap_or("-");
    let mid = cookies
        .get("KUGOU_API_MID")
        .map(String::as_str)
        .unwrap_or("0");
    let mut params = BTreeMap::new();
    params.insert("dfid".into(), dfid.into());
    params.insert("mid".into(), mid.into());
    params.insert("uuid".into(), "-".into());
    params.insert("appid".into(), APPID.into());
    params.insert("clientver".into(), CLIENTVER.into());
    params.insert("clienttime".into(), clienttime.clone());
    if let Some(token) = cookies.get("token").filter(|s| !s.is_empty()) {
        params.insert("token".into(), token.clone());
    }
    if let Some(uid) = cookies.get("userid").filter(|s| !s.is_empty() && *s != "0") {
        params.insert("userid".into(), uid.clone());
    }
    let mut headers = BTreeMap::new();
    headers.insert("dfid".into(), dfid.into());
    headers.insert("clienttime".into(), clienttime);
    headers.insert("mid".into(), mid.into());
    headers.insert("kg-rc".into(), "1".into());
    headers.insert("kg-thash".into(), "5d816a0".into());
    headers.insert("kg-rec".into(), "1".into());
    headers.insert("kg-rf".into(), "B9EDA08A64250DEFFBCADDEE00F8F25F".into());
    (params, headers)
}

fn build_query(params: &BTreeMap<String, String>) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{}={}", form_urlencode(k), form_urlencode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn check_response(reply: HttpReply) -> Result<Value, String> {
    let body = response(reply)?;
    check_business(
        &body,
        &[
            ("error_code", &[0]),
            ("errcode", &[0]),
            ("code", &[0, 200]),
            ("status", &[1, 200]),
        ],
    )?;
    Ok(body)
}

fn signed_request(
    fetch: FetchFn,
    endpoint: &str,
    mut params: BTreeMap<String, String>,
    mut headers: BTreeMap<String, String>,
    body: &str,
    salt: &str,
) -> Result<Value, String> {
    params.insert("signature".into(), signature(&params, body, salt));
    let method = if body.is_empty() {
        "GET"
    } else {
        headers.insert("Content-Type".into(), "application/json".into());
        "POST"
    };
    let url = format!("{endpoint}?{}", build_query(&params));
    check_response(fetch(method, &url, headers, body.as_bytes(), false)?)
}

fn qr_request(fetch: FetchFn, qrcode: Option<&str>) -> Result<Value, String> {
    let (mut params, headers) = default_params("", client_time(fetch, None)?);
    params.insert("plat".into(), "4".into());
    params.insert("srcappid".into(), "2919".into());
    let path = if let Some(key) = qrcode {
        params.insert("qrcode".into(), key.into());
        // Keep the ten-character device label stable across stateless polls of this QR.
        params.insert("dev".into(), hex::encode_upper(&Md5::digest(key)[..5]));
        "get_userinfo_qrcode"
    } else {
        params.insert("appid".into(), "1001".into());
        params.insert("type".into(), "1".into());
        params.insert("qrcode_txt".into(), format!("{QR_PAGE}?appid={APPID}&"));
        "qrcode"
    };
    signed_request(
        fetch,
        &format!("{LOGIN_DOMAIN}/v2/{path}"),
        params,
        headers,
        "",
        WEB_SIGN_SALT,
    )
}

fn qr_key(data: &Value) -> Result<&str, &'static str> {
    data["qrcode"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(INVALID)
}

pub fn auth_qr_start(fetch: FetchFn, _value: &Value) -> Result<Value, String> {
    let result = qr_request(fetch, None)?;
    let key = qr_key(&result["data"])?;
    Ok(json!({
        "qr_url": format!("{QR_PAGE}?qrcode={}", form_urlencode(key)),
        "session": {"qrcode": key},
        "expires_in": 180,
        "hint": "请打开酷狗音乐手机 App 扫码确认登录",
    }))
}

pub fn auth_qr_poll(fetch: FetchFn, value: &Value) -> Result<Value, String> {
    let key = qr_key(&value["session"])?;
    let result = qr_request(fetch, Some(key))?;
    qr_status(&result["data"])
}

fn qr_status(data: &Value) -> Result<Value, String> {
    match value_as_i64(data.get("status")) {
        Some(0) => Ok(json!({"status": "expired"})),
        Some(1) => Ok(json!({"status": "waiting"})),
        Some(2) => Ok(json!({"status": "scanned"})),
        Some(4) => {
            let token = data["token"]
                .as_str()
                .filter(|s| cookie_value(s))
                .ok_or(AUTH)?;
            let userid = value_as_i64(data.get("userid"))
                .filter(|&id| id > 0)
                .ok_or(AUTH)?;
            let mut result = json!({
                "status": "authorized",
                "secrets": {"cookie": format!("token={token}; userid={userid}")},
            });
            let nickname = clean(text(data, &["nickname"]));
            if !nickname.is_empty() {
                result["account"] = json!(nickname);
            }
            Ok(result)
        }
        _ => Err(INVALID.into()),
    }
}

fn duration(song: &Value) -> Option<i64> {
    value_as_i64(song.get("duration_ms"))
        .filter(|&ms| ms > 0)
        .or_else(|| {
            value_as_i64(song.get("Duration").or_else(|| song.get("duration")))?
                .checked_mul(1000)
                .filter(|&ms| ms > 0)
        })
}

pub fn handle_search(fetch: FetchFn, value: &Value, cookie: &str) -> Result<Value, String> {
    let keyword = value.as_str().ok_or(INVALID)?.trim();
    if keyword.is_empty() {
        return Ok(json!([]));
    }
    let (mut params, mut headers) = default_params(cookie, client_time(fetch, None)?);
    params.insert("keyword".into(), keyword.into());
    params.insert("page".into(), "1".into());
    params.insert("pagesize".into(), SEARCH_LIMIT.to_string());
    params.insert("platform".into(), "AndroidFilter".into());
    params.insert("iscorrection".into(), "1".into());
    params.insert("privilegefilter".into(), "0".into());
    params.insert("area_code".into(), "1".into());
    params.insert("dopicfull".into(), "1".into());
    headers.insert("x-router".into(), "complexsearch.kugou.com".into());
    let result = signed_request(
        fetch,
        &format!("{GATEWAY_DOMAIN}/v2/search/song"),
        params,
        headers,
        "",
        ANDROID_SIGN_SALT,
    )?;
    let data = &result["data"];
    let songs = data
        .get("lists")
        .or_else(|| data.get("info"))
        .and_then(Value::as_array)
        .ok_or(INVALID)?;
    let mut out = Vec::new();
    for song in songs.iter().take(SEARCH_LIMIT) {
        let id = ["MixSongID", "mixsongid", "AlbumAudioID", "album_audio_id"]
            .iter()
            .find_map(|k| value_as_i64(song.get(*k)).filter(|id| *id > 0))
            .ok_or(INVALID)?;
        let release_id = value_as_i64(song.get("AlbumID").or_else(|| song.get("album_id")))
            .filter(|&id| id > 0)
            .map(|id| id.to_string())
            .unwrap_or_default();
        let file_hash = text(song, &["FileHash", "hash"]);
        let title = clean(text(
            song,
            &["SongName", "songname", "FileName", "filename"],
        ));
        if title.is_empty() {
            return Err(INVALID.into());
        }
        let mut artists: Vec<_> = song["Singers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| clean(text(a, &["name", "SingerName"])))
            .filter(|a| !a.is_empty())
            .collect();
        if artists.is_empty() {
            artists = text(song, &["SingerName", "singername"])
                .split('、')
                .map(clean)
                .filter(|a| !a.is_empty())
                .collect();
        }
        out.push(json!({
            "id": id.to_string(), "title": title, "artists": artists,
            "album": clean(text(song, &["AlbumName", "album_name"])),
            "duration_ms": duration(song),
            "release_id": release_id,
            "source_url": format!("https://www.kugou.com/song/#hash={file_hash}"),
            "token": { "hash": file_hash },
        }));
    }
    Ok(Value::Array(out))
}

pub fn handle_metadata(fetch: FetchFn, value: &Value, cookie: &str) -> Result<Value, String> {
    let include_release = value["include_release"].as_bool().unwrap_or(false);
    let mut candidates = BTreeMap::new();
    let mut resource = Vec::new();
    for item in value["candidates"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .take(16)
    {
        let id = value_as_i64(item.get("id"))
            .filter(|&id| id > 0)
            .ok_or(INVALID)?;
        if candidates.insert(id, item).is_none() {
            resource.push(json!({ "entity_id": id }));
        }
    }
    if resource.is_empty() {
        return Ok(json!([]));
    }
    let (params, mut headers) = default_params(cookie, client_time(fetch, None)?);
    headers.insert("x-router".into(), "openapi.kugou.com".into());
    headers.insert("KG-TID".into(), "238".into());
    let body = json!({"data": resource, "fields": "album_info,base,authors.base"}).to_string();
    let result = signed_request(
        fetch,
        &format!("{GATEWAY_DOMAIN}/kmr/v2/audio"),
        params,
        headers,
        &body,
        ANDROID_SIGN_SALT,
    )?;
    let records = result["data"].as_array().ok_or(INVALID)?;
    let mut out = Vec::new();
    for record in records {
        check_business(record, &[("error_code", &[0]), ("code", &[0, 200])])?;
        let base = &record["base"];
        let id = [
            record.get("album_audio_id"),
            record.get("entity_id"),
            base.get("album_audio_id"),
            base.get("id"),
        ]
        .into_iter()
        .filter_map(value_as_i64)
        .find(|id| candidates.contains_key(id))
        .ok_or(INVALID)?;
        let mut item = candidates[&id].clone();
        let album = &record["album_info"];
        let artists: Vec<_> = record["authors"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| clean(text(a.get("base").unwrap_or(a), &["author_name", "name"])))
            .filter(|a| !a.is_empty())
            .collect();
        if !artists.is_empty() {
            item["artists"] = json!(artists);
        }
        for (key, raw) in [
            ("title", text(base, &["audio_name"])),
            ("album", text(album, &["album_name"])),
        ] {
            let name = clean(raw);
            if !name.is_empty() {
                item[key] = json!(name);
            }
        }
        if text(&item, &["title"]).is_empty() {
            return Err(INVALID.into());
        }
        let mut fields = json!({"title": item["title"], "artists": item["artists"]});
        if !text(&item, &["album"]).is_empty() {
            fields["album"] = item["album"].clone();
        }
        for key in ["disc_number", "track_number"] {
            if let Some(n) = positive(&base[key]).or_else(|| positive(&album[key])) {
                fields[key] = json!(n);
            }
        }
        if let Some(release) = value_as_i64(album.get("album_id")).filter(|&id| id > 0) {
            item["release_id"] = json!(release.to_string());
        }
        if let Some(ms) = duration(base) {
            item["duration_ms"] = json!(ms);
        }
        if text(&item["token"], &["hash"]).is_empty() {
            item["token"] = json!({"hash": text(base, &["hash"])});
        }
        item["cover_url"] = Value::Null;
        if include_release {
            if let Some(date) = release_date(text(album, &["publish_date"])) {
                fields["release_date"] = json!(date);
            }
            let cover = ["sizable_cover", "cover"]
                .into_iter()
                .find_map(|key| https_cover(album[key].as_str()?));
            item["cover_url"] = json!(cover.map(|url| url.replace("{size}", "800")));
        }
        item["fields"] = fields;
        item["raw"] = record.clone();
        out.push(item);
    }
    Ok(Value::Array(out))
}

pub fn handle_lyrics(fetch: FetchFn, value: &Value, cookie: &str) -> Result<Value, String> {
    let title = text(value, &["title"]);
    let artists: Vec<_> = value["artists"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let keyword = format!("{title} {}", artists.join(" ")).trim().to_string();
    let hash = value
        .get("token")
        .and_then(|t| t.get("hash"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let duration = value_as_i64(value.get("duration_ms")).unwrap_or(0);
    let mut search_params = BTreeMap::new();
    search_params.insert("album_audio_id".into(), "0".into());
    search_params.insert("appid".into(), APPID.into());
    search_params.insert("clientver".into(), CLIENTVER.into());
    search_params.insert("duration".into(), duration.to_string());
    search_params.insert("hash".into(), hash.into());
    search_params.insert("keyword".into(), keyword);
    search_params.insert("lrctxt".into(), "1".into());
    search_params.insert("man".into(), "yes".into());
    let url = format!("{LYRICS_DOMAIN}/v1/search?{}", build_query(&search_params));
    let reply = fetch("GET", &url, BTreeMap::new(), &[], false)?;
    let date = reply.header("date").map(str::to_owned);
    let found = check_response(reply)?;
    let candidates = found
        .get("candidates")
        .or_else(|| found["data"].get("candidates"))
        .and_then(Value::as_array)
        .ok_or(INVALID)?;
    if candidates.is_empty() {
        return Ok(Value::Null);
    }
    let (lid, accesskey) = candidates
        .iter()
        .find_map(|c| {
            let lid = match &c["id"] {
                Value::String(s) => s.trim().to_owned(),
                Value::Number(n) => n.to_string(),
                _ => return None,
            };
            let key = text(c, &["accesskey"]);
            (!lid.is_empty() && !key.is_empty()).then_some((lid, key))
        })
        .ok_or(INVALID)?;
    let (mut dl_params, dl_headers) = default_params(cookie, client_time(fetch, date.as_deref())?);
    dl_params.insert("ver".into(), "1".into());
    dl_params.insert("client".into(), "android".into());
    dl_params.insert("id".into(), lid);
    dl_params.insert("accesskey".into(), accesskey.into());
    dl_params.insert("fmt".into(), "krc".into());
    dl_params.insert("charset".into(), "utf8".into());
    let data = signed_request(
        fetch,
        &format!("{LYRICS_DOMAIN}/download"),
        dl_params,
        dl_headers,
        "",
        ANDROID_SIGN_SALT,
    )?;
    let content = data["content"].as_str().ok_or(INVALID)?;
    decode_lyrics(content)
}

// The host expects both auxiliary layers as LRC, timed to the original KRC lines.
fn krc_layers(original: &str) -> (String, String) {
    let language = original.lines().find_map(|line| {
        let encoded = line.trim().strip_prefix("[language:")?.strip_suffix(']')?;
        let bytes = BASE64.decode(encoded).ok()?;
        serde_json::from_slice::<Value>(&bytes).ok()
    });
    let mut translation = String::new();
    let mut romanization = String::new();
    let Some(layers) = language.as_ref().and_then(|v| v["content"].as_array()) else {
        return (translation, romanization);
    };
    let times: Vec<_> = original
        .lines()
        .filter_map(|line| {
            let (start, _) = line.trim_start().strip_prefix('[')?.split_once(',')?;
            Some(lrc_stamp(i64::from(start.parse::<u32>().ok()?)))
        })
        .collect();
    for layer in layers {
        let target = match value_as_i64(layer.get("type")) {
            Some(0) => &mut romanization,
            Some(1) => &mut translation,
            _ => continue,
        };
        let Some(rows) = layer["lyricContent"].as_array() else {
            continue;
        };
        if rows.len() != times.len() {
            continue;
        }
        let mut lines = String::new();
        for (row, stamp) in rows.iter().zip(&times) {
            let Some(parts) = row.as_array() else {
                continue;
            };
            let text: String = parts.iter().filter_map(Value::as_str).collect();
            if !text.trim().is_empty() {
                lines.push_str(stamp);
                lines.push_str(text.trim());
                lines.push('\n');
            }
        }
        *target = lyric(&lines);
    }
    (translation, romanization)
}

fn decode_lyrics(content: &str) -> Result<Value, String> {
    let mut raw = BASE64.decode(content.trim()).map_err(|_| INVALID)?;
    // contenttype is not reliable. Use the container magic, or accept a UTF-8 fallback.
    if raw.starts_with(b"krc1") {
        for (i, b) in raw[4..].iter_mut().enumerate() {
            *b ^= KRC_KEY[i % KRC_KEY.len()];
        }
        raw = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&raw[4..], 1 << 20)
            .map_err(|_| INVALID)?;
    }
    let text = std::str::from_utf8(&raw).map_err(|_| INVALID)?;
    if text.trim().is_empty() || text.contains('\0') {
        return Err(INVALID.into());
    }
    let original = lyric(text);
    if original.is_empty() {
        return Ok(Value::Null);
    }
    let krc = original
        .lines()
        .any(|line| line.contains("]<") && line.contains(','));
    let (translation, romanization) = if krc {
        krc_layers(&original)
    } else {
        Default::default()
    };
    Ok(json!({
        "format": if krc { "krc" } else { "lrc" },
        "original": original,
        "translation": translation,
        "romanization": romanization,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn krc_roundtrip_decode() {
        let plain = "[1000,2000]<0,500,0>hello";
        let compressed = miniz_oxide::deflate::compress_to_vec_zlib(plain.as_bytes(), 6);
        let mut raw = b"krc1".to_vec();
        for (i, b) in compressed.iter().enumerate() {
            raw.push(b ^ KRC_KEY[i % KRC_KEY.len()]);
        }
        let encoded = BASE64.encode(&raw);
        let decoded = decode_lyrics(&encoded).unwrap();
        assert_eq!(decoded["format"], "krc");
        assert_eq!(decoded["original"], plain);
        assert_eq!(decoded["translation"], "");
    }

    #[test]
    fn embedded_layers_follow_shifted_lines() {
        let data = json!({"content": [
            {"type": 0, "lyricContent": [["pin ", "yin"], ["B"]]},
            {"type": 1, "lyricContent": [["A &amp; B"], ["乙"]]}
        ]});
        let language = BASE64.encode(data.to_string());
        let text = format!(
            "[language:{language}]\n[offset:125]\n[1125,500]<0,500,0>A\n[2125,500]<0,500,0>B"
        );
        let result = decode_lyrics(&BASE64.encode(text)).unwrap();
        assert_eq!(result["translation"], "[00:01.000]A & B\n[00:02.000]乙");
        assert_eq!(result["romanization"], "[00:01.000]pin yin\n[00:02.000]B");
    }

    #[test]
    fn broken_optional_layer_does_not_discard_original() {
        for language in ["!?", "e30=", "eyJjb250ZW50IjpbXX0="] {
            let text = format!("[language:{language}]\n[1000,500]<0,500,0>A");
            let result = decode_lyrics(&BASE64.encode(&text)).unwrap();
            assert_eq!(result["original"], text);
            assert_eq!(result["translation"], "");
            assert_eq!(result["romanization"], "");
        }
        for content in ["?", "a3JjMQ==", "/w=="] {
            assert_eq!(decode_lyrics(content).unwrap_err(), INVALID);
        }
    }

    #[test]
    fn error_bodies_never_turn_into_songs() {
        for (body, expected) in [
            (json!({"code": -447}), LIMITED),
            (json!({"error_code": "429"}), LIMITED),
            (json!({"status": 0}), UPSTREAM),
            (json!({"code": 405}), UPSTREAM),
            (json!({"status": "bad"}), INVALID),
            (json!({"code": 401}), crate::sdk::AUTH),
        ] {
            let reply = HttpReply {
                status: 200,
                body: body.to_string().into_bytes(),
                ..Default::default()
            };
            assert_eq!(check_response(reply).unwrap_err(), expected);
        }
    }

    #[test]
    fn web_and_android_use_distinct_signatures() {
        let params = BTreeMap::from([("b".into(), "2".into()), ("a".into(), "1".into())]);
        assert_eq!(
            signature(&params, "", ANDROID_SIGN_SALT),
            "b97698f1a4fbf02b349ca851b5dce224"
        );
        assert_eq!(
            signature(&params, "", WEB_SIGN_SALT),
            "70ccbef64fdcc9271fe883d1d7f07395"
        );
    }

    #[test]
    fn qr_session_round_trips_the_unescaped_key() {
        let start = auth_qr_start(
            |_, url, _, _, _| {
                assert!(url.starts_with("https://login-user.kugou.com/v2/qrcode?"));
                Ok(HttpReply {
                    status: 200,
                    body: br#"{"status":1,"data":{"qrcode":"test+key="}}"#.to_vec(),
                    ..Default::default()
                })
            },
            &Value::Null,
        )
        .unwrap();
        assert_eq!(start["session"]["qrcode"], "test+key=");
        assert!(start["qr_url"]
            .as_str()
            .unwrap()
            .ends_with("?qrcode=test%2Bkey%3D"));
        let waiting = auth_qr_poll(
            |_, url, _, _, _| {
                assert!(url.contains("qrcode=test%2Bkey%3D"));
                Ok(HttpReply {
                    status: 200,
                    body: br#"{"status":1,"data":{"status":1}}"#.to_vec(),
                    ..Default::default()
                })
            },
            &start,
        )
        .unwrap();
        assert_eq!(waiting, json!({"status": "waiting"}));
    }

    #[test]
    fn qr_credentials_require_confirmation() {
        for (code, status) in [(0, "expired"), (1, "waiting"), (2, "scanned")] {
            let data = json!({"status": code, "token": "unused", "userid": 12});
            assert_eq!(qr_status(&data).unwrap(), json!({"status": status}));
        }
        let data = json!({"status": "4", "token": "test=", "userid": "12", "nickname": "甲"});
        assert_eq!(
            qr_status(&data).unwrap(),
            json!({"status": "authorized", "account": "甲", "secrets": {"cookie": "token=test=; userid=12"}})
        );
        assert_eq!(qr_status(&json!({"status": 3})).unwrap_err(), INVALID);
    }

    #[test]
    fn qr_rejects_missing_or_malformed_credentials() {
        for data in [
            json!({"status": 4, "userid": 12}),
            json!({"status": 4, "token": "test"}),
            json!({"status": 4, "token": "test", "userid": 0}),
            json!({"status": 4, "token": "test; other=field", "userid": 12}),
            json!({"status": 4, "token": "test\n", "userid": 12}),
        ] {
            assert_eq!(qr_status(&data).unwrap_err(), AUTH);
        }
    }
}
