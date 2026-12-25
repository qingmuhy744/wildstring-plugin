use std::collections::HashMap;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde_json::{json, Value};

const MUSICU: &str = "https://u.y.qq.com/cgi-bin/musicu.fcg";
const INVALID: &str = "source_plugin_invalid_response";
const LIMITED: &str = "source_plugin_rate_limited";
const REJECTED: &str = "source_plugin_auth_or_rejected";
const BATCH_SIZE: usize = 20;

pub type FetchFn = fn(&str, &str, HashMap<String, String>, &[u8]) -> Result<HttpReply, String>;

pub struct HttpReply {
    pub status: u16,
    pub body: Vec<u8>,
}

// musicu uses numbered slots. Keep missing or rejected slots in place so a partial
// result cannot assign another song's metadata to a candidate.
fn cgi(
    fetch: FetchFn,
    cookie: &str,
    module: &str,
    method: &str,
    params: &[Value],
) -> Result<Vec<Option<Value>>, String> {
    let mut headers = HashMap::from([
        ("Content-Type".into(), "application/json".into()),
        ("Referer".into(), "https://y.qq.com/".into()),
    ]);
    if !cookie.trim().is_empty() {
        headers.insert("Cookie".into(), cookie.trim().into());
    }
    let mut payload = json!({"comm": {
        "ct": "24", "cv": "4747474", "platform": "yqq.json", "format": "json",
        "inCharset": "utf-8", "outCharset": "utf-8", "need_new_code": "1",
    }});
    for (index, param) in params.iter().enumerate() {
        payload[format!("req_{index}")] = json!({
            "module": module, "method": method, "param": param,
        });
    }
    let reply = fetch("POST", MUSICU, headers, payload.to_string().as_bytes())?;
    match reply.status {
        429 => return Err(LIMITED.into()),
        200..=299 => {}
        _ => return Err(REJECTED.into()),
    }
    let mut body: serde_json::Map<String, Value> =
        serde_json::from_slice(&reply.body).map_err(|_| INVALID)?;
    let code = match body.get("code") {
        Some(value) => value.as_i64().ok_or(INVALID)?,
        None => 0,
    };
    if matches!(code, 429 | 2001)
        || body.iter().any(|(name, item)| {
            name.starts_with("req_") && matches!(item["code"].as_i64(), Some(429 | 2001))
        })
    {
        return Err(LIMITED.into());
    }
    if code != 0 {
        return Err(REJECTED.into());
    }
    Ok((0..params.len())
        .map(|index| {
            let mut slot = body.remove(&format!("req_{index}"))?;
            if slot.get("code").is_some_and(|code| code != 0) || !slot["data"].is_object() {
                return None;
            }
            Some(slot["data"].take())
        })
        .collect())
}

fn id_param(value: &str, id_key: &str, mid_key: &str) -> Value {
    match value.parse::<u64>() {
        Ok(id) => json!({ (id_key): id }),
        Err(_) => json!({ (mid_key): value }),
    }
}

fn text<'a>(value: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter()
        .find_map(|key| value[key].as_str().map(str::trim).filter(|s| !s.is_empty()))
        .unwrap_or("")
}

fn clean(raw: &str) -> String {
    let mut in_tag = false;
    raw.chars()
        .filter(|&c| match c {
            '<' => {
                in_tag = true;
                false
            }
            '>' if in_tag => {
                in_tag = false;
                false
            }
            _ => !in_tag,
        })
        .take(1000)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn positive(value: &Value) -> Option<u32> {
    let number = match value {
        Value::Number(n) => u32::try_from(n.as_u64()?).ok()?,
        Value::String(s) => s.trim().parse().ok()?,
        _ => return None,
    };
    (1..=99999).contains(&number).then_some(number)
}

fn album_mid(song: &Value) -> &str {
    text(&song["album"], &["mid", "albumMid", "albumMID", "albummid"])
}

fn song_fields(song: &Value) -> Value {
    let artists = song["singer"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|singer| clean(text(singer, &["name", "singerName", "singer_name"])))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    json!({
        "title": clean(text(song, &["title", "name"])),
        "artists": artists,
        "album": clean(text(&song["album"], &["name", "albumName"])),
    })
}

pub fn handle_search(fetch: FetchFn, value: &Value, cookie: &str) -> Result<Value, String> {
    let query = value.as_str().unwrap_or("").trim();
    if query.is_empty() {
        return Ok(json!([]));
    }
    let data = cgi(
        fetch,
        cookie,
        "music.search.SearchCgiService",
        "DoSearchForQQMusicDesktop",
        &[json!({
            "query": query, "search_type": 0, "num_per_page": 3, "page_num": 1,
            "highlight": 0, "grp": 1,
        })],
    )?
    .pop()
    .flatten()
    .ok_or(INVALID)?;
    let body = &data["body"];
    let songs = body["song"]["list"]
        .as_array()
        .or_else(|| body["item_song"].as_array());
    let mut output = Vec::new();
    for song in songs.into_iter().flatten().take(3) {
        let id = text(song, &["mid"]);
        if id.is_empty() {
            continue;
        }
        let mut candidate = song_fields(song);
        candidate["id"] = json!(id);
        candidate["release_id"] = json!(album_mid(song));
        candidate["duration_ms"] = json!(positive(&song["interval"]).map(|s| s * 1000));
        candidate["source_url"] = json!(format!("https://y.qq.com/n/ryqq/songDetail/{id}"));
        output.push(candidate);
    }
    Ok(Value::Array(output))
}

pub fn handle_metadata(fetch: FetchFn, value: &Value, cookie: &str) -> Result<Value, String> {
    let include_release = value["include_release"].as_bool().unwrap_or(false);
    let candidates = value["candidates"].as_array().ok_or(INVALID)?;
    let mut tracks = Vec::new();
    let mut mids = Vec::new();
    for chunk in candidates.chunks(BATCH_SIZE) {
        let params = chunk
            .iter()
            .map(|candidate| {
                let id = candidate["id"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or(INVALID)?;
                Ok(id_param(id, "song_id", "song_mid"))
            })
            .collect::<Result<Vec<_>, &str>>()?;
        let results = cgi(
            fetch,
            cookie,
            "music.pf_song_detail_svr",
            "get_song_detail_yqq",
            &params,
        )?;
        for (candidate, result) in chunk.iter().zip(results) {
            let Some(mut data) = result else { continue };
            if !data["track_info"].is_object() {
                continue;
            }
            let song = data["track_info"].take();
            let mid = album_mid(&song).to_owned();
            if include_release && !mid.is_empty() && !mids.contains(&mid) {
                mids.push(mid);
            }
            tracks.push((candidate, song));
        }
    }
    if !candidates.is_empty() && tracks.is_empty() {
        return Err(INVALID.into());
    }

    let mut releases = HashMap::new();
    for chunk in mids.chunks(BATCH_SIZE) {
        let params: Vec<_> = chunk
            .iter()
            .map(|mid| id_param(mid, "albumId", "albumMId"))
            .collect();
        let results = cgi(
            fetch,
            cookie,
            "music.musichallAlbum.AlbumInfoServer",
            "GetAlbumDetail",
            &params,
        )?;
        for (mid, result) in chunk.iter().zip(results) {
            let Some(data) = result else { continue };
            if data["basicInfo"].is_object() {
                releases.insert(mid.as_str(), json!({
                    "album": data["basicInfo"], "company": data["company"],
                    "singers": data["singer"]["singerList"].as_array().cloned().unwrap_or_default(),
                }));
            }
        }
    }
    if !mids.is_empty() && releases.is_empty() {
        return Err(INVALID.into());
    }

    let mut output = Vec::new();
    for (candidate, song) in tracks {
        let mid = album_mid(&song);
        let details = releases.get(mid);
        let mut fields = song_fields(&song);
        if include_release {
            let album = details.map(|d| &d["album"]).unwrap_or(&song["album"]);
            let name = clean(text(album, &["name", "albumName"]));
            if !name.is_empty() {
                fields["album"] = json!(name);
            }
            let date = text(album, &["time_public", "publishDate", "publish_date"]);
            if !date.is_empty() {
                fields["release_date"] = json!(date);
            }
            let genre = clean(text(album, &["genre"]));
            if !genre.is_empty() {
                fields["genres"] = json!([genre]);
            }
        }
        for (field, key) in [("track_number", "index_album"), ("disc_number", "index_cd")] {
            if let Some(number) = positive(&song[key]) {
                fields[field] = json!(number);
            }
        }
        let mut item = candidate.clone();
        item["title"] = fields["title"].clone();
        item["artists"] = fields["artists"].clone();
        item["fields"] = fields;
        item["duration_ms"] = json!(positive(&song["interval"]).map(|s| s * 1000));
        item["release_id"] = json!(mid);
        item["cover_url"] = if include_release && !mid.is_empty() {
            json!(format!(
                "https://y.gtimg.cn/music/photo_new/T002R500x500M000{mid}.jpg"
            ))
        } else {
            Value::Null
        };
        let mut raw = json!({"album": details.cloned().unwrap_or_else(|| json!({}))});
        raw["song"] = song;
        item["raw"] = raw;
        output.push(item);
    }
    Ok(Value::Array(output))
}

// The web endpoint may send plain UTF-8 or Base64 even with nobase64=1.
// Never pass an opaque encrypted payload to the host as a line of text.
fn lyric_text(value: &Value) -> String {
    let raw = value.as_str().unwrap_or("").trim();
    if raw.len() >= 16 && raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return String::new();
    }
    let decoded = BASE64
        .decode(raw)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok());
    let text = decoded
        .as_deref()
        .unwrap_or(raw)
        .trim_start_matches('\u{feff}');
    if let Some((_, rest)) = text.split_once("LyricContent=\"") {
        return rest
            .split_once('"')
            .map(|(s, _)| s.trim().to_owned())
            .unwrap_or_default();
    }
    text.trim().to_owned()
}

pub fn handle_lyrics(fetch: FetchFn, value: &Value, cookie: &str) -> Result<Value, String> {
    let id = text(value, &["id"]);
    if id.is_empty() {
        return Ok(Value::Null);
    }
    let mut param = id_param(id, "songId", "songMid");
    param["songtype"] = json!(0);
    param["format"] = json!("json");
    param["nobase64"] = json!(1);
    param["trans"] = json!(1);
    param["trans_t"] = json!(0);
    param["roma"] = json!(1);
    param["roma_t"] = json!(0);
    let data = cgi(
        fetch,
        cookie,
        "music.musichallSong.PlayLyricInfo",
        "GetPlayLyricInfo",
        &[param],
    )?
    .pop()
    .flatten()
    .ok_or(INVALID)?;
    let original = lyric_text(&data["lyric"]);
    if original.is_empty() {
        return Ok(Value::Null);
    }
    let qrc = original.lines().any(|line| {
        line.trim()
            .strip_prefix('[')
            .and_then(|s| s.split_once(']'))
            .is_some_and(|(stamp, words)| stamp.contains(',') && words.contains('('))
    });
    Ok(json!({
        "format": if qrc { "qrc" } else { "lrc" },
        "original": original,
        "translation": lyric_text(&data["trans"]),
        "romanization": lyric_text(&data["roma"]),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anonymous_metadata_restarts_slot_numbers_for_each_batch() {
        let candidates: Vec<_> = (1..=21).map(|id| json!({"id": id.to_string()})).collect();
        let output = handle_metadata(
            |_, _, headers, body| {
                assert!(!headers.contains_key("Cookie"));
                let request: Value = serde_json::from_slice(body).unwrap();
                let mut response = json!({"code": 0});
                for index in 0..20 {
                    let key = format!("req_{index}");
                    let Some(id) = request[&key]["param"]["song_id"].as_u64() else {
                        break;
                    };
                    response[key] = json!({
                        "code": 0, "data": {"track_info": {"title": format!("Track {id}")}}
                    });
                }
                Ok(HttpReply {
                    status: 200,
                    body: response.to_string().into_bytes(),
                })
            },
            &json!({"candidates": candidates, "include_release": true}),
            "",
        )
        .unwrap();
        assert_eq!(output.as_array().unwrap().len(), candidates.len());
        assert_eq!(output[20]["fields"]["title"], "Track 21");
    }
}
