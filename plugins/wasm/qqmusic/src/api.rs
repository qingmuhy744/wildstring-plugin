use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::sdk::{
    check_business, clean, lyric, positive, release_date, response, text, value_as_i64, Engine,
    FetchFn, BASE64, INVALID, LIMITED, SEARCH_LIMIT,
};

mod auth;
pub use auth::{auth_qr_poll, auth_qr_start};

const MUSICU: &str = "https://u.y.qq.com/cgi-bin/musicu.fcg";
const BATCH_SIZE: usize = 20;

// Keep explicit misses in their numbered slots so the next track stays aligned.
fn slot_data(mut slot: Value) -> Result<Option<Value>, String> {
    check_business(&slot, &[("code", &[0, 404])])?;
    if value_as_i64(slot.get("code")) == Some(404) {
        return Ok(None);
    }
    if !slot["data"].is_object() {
        return Err(INVALID.into());
    }
    Ok(Some(slot["data"].take()))
}

fn cgi(
    fetch: FetchFn,
    cookie: &str,
    module: &str,
    method: &str,
    params: &[Value],
) -> Result<Vec<Option<Value>>, String> {
    let mut headers = BTreeMap::from([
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
    let mut body = response(fetch(
        "POST",
        MUSICU,
        headers,
        payload.to_string().as_bytes(),
        false,
    )?)?;
    let slots: Vec<_> = (0..params.len())
        .map(|index| slot_data(body[format!("req_{index}")].take()))
        .collect();
    // The host must observe a cooldown even if another slot failed first.
    if slots
        .iter()
        .any(|slot| slot.as_ref().is_err_and(|e| e == LIMITED))
    {
        return Err(LIMITED.into());
    }
    check_business(&body, &[("code", &[0])])?;
    slots.into_iter().collect()
}

fn id_param(value: &str, id_key: &str, mid_key: &str) -> Value {
    match value.parse::<u64>() {
        Ok(id) => json!({ (id_key): id }),
        Err(_) => json!({ (mid_key): value }),
    }
}

fn artists(singers: &Value) -> Vec<String> {
    let mut names = Vec::new();
    for singer in singers.as_array().into_iter().flatten() {
        let name = clean(text(singer, &["name", "singerName", "singer_name"]));
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn album_mid(song: &Value) -> &str {
    text(&song["album"], &["mid", "albumMid", "albumMID", "albummid"])
}

fn song_fields(song: &Value) -> Result<Value, String> {
    let title = clean(text(song, &["title", "name"]));
    if title.is_empty() {
        return Err(INVALID.into());
    }
    Ok(json!({
        "title": title,
        "artists": artists(&song["singer"]),
        "album": clean(text(&song["album"], &["name", "albumName"])),
    }))
}

pub fn handle_search(fetch: FetchFn, value: &Value, cookie: &str) -> Result<Value, String> {
    let query = value.as_str().ok_or(INVALID)?.trim();
    if query.is_empty() {
        return Ok(json!([]));
    }
    let Some(data) = cgi(
        fetch,
        cookie,
        "music.search.SearchCgiService",
        "DoSearchForQQMusicDesktop",
        &[json!({
            "query": query, "search_type": 0, "num_per_page": SEARCH_LIMIT, "page_num": 1,
            "highlight": 0, "grp": 1,
        })],
    )?
    .pop()
    .flatten() else {
        return Ok(json!([]));
    };
    let body = &data["body"];
    let songs = body["song"]["list"]
        .as_array()
        .or_else(|| body["item_song"].as_array())
        .ok_or(INVALID)?;
    let mut output = Vec::new();
    for song in songs.iter().take(SEARCH_LIMIT) {
        let id = text(song, &["mid"]);
        if id.is_empty() {
            return Err(INVALID.into());
        }
        let mut candidate = song_fields(song)?;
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
                    .map(str::trim)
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
            let song = data["track_info"].take();
            let fields = song_fields(&song)?;
            let mid = album_mid(&song).to_owned();
            if include_release && !mid.is_empty() && !mids.contains(&mid) {
                mids.push(mid);
            }
            tracks.push((candidate, song, fields));
        }
    }

    let mut releases = serde_json::Map::new();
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
            if data["basicInfo"]
                .as_object()
                .is_none_or(|album| album.is_empty())
            {
                return Err(INVALID.into());
            }
            releases.insert(
                mid.clone(),
                json!({
                    "album": data["basicInfo"], "company": data["company"],
                    "singers": data["singer"]["singerList"].as_array().cloned().unwrap_or_default(),
                }),
            );
        }
    }

    let mut output = Vec::new();
    for (candidate, song, mut fields) in tracks {
        let mid = album_mid(&song);
        let details = releases.get(mid).cloned().unwrap_or_else(|| json!({}));
        if include_release {
            let album = &details["album"];
            let name = clean(text(album, &["name", "albumName"]));
            if !name.is_empty() {
                fields["album"] = json!(name);
            }
            let album_artists = artists(&details["singers"]);
            if !album_artists.is_empty() {
                fields["album_artists"] = json!(album_artists);
            }
            if let Some(date) = [album, &song["album"], &song]
                .into_iter()
                .find_map(|source| {
                    release_date(text(
                        source,
                        &["time_public", "publishDate", "publish_date"],
                    ))
                })
            {
                fields["release_date"] = json!(date);
            }
            let genre = clean(text(
                details.get("album").unwrap_or(&song["album"]),
                &["genre"],
            ));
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
        item["album"] = fields["album"].clone();
        if fields["album"] == "" {
            fields["album"] = Value::Null;
        }
        item["fields"] = fields;
        item["duration_ms"] = positive(&song["interval"])
            .map(|seconds| json!(seconds * 1000))
            .unwrap_or_else(|| candidate["duration_ms"].clone());
        item["release_id"] = json!(mid);
        item["cover_url"] = if include_release && !mid.is_empty() {
            json!(format!(
                "https://y.gtimg.cn/music/photo_new/T002R800x800M000{mid}.jpg"
            ))
        } else {
            Value::Null
        };
        item["raw"] = json!({});
        item["raw"]["album"] = details;
        item["raw"]["song"] = song;
        output.push(item);
    }
    Ok(Value::Array(output))
}

// The web endpoint may send plain UTF-8 or Base64 even with nobase64=1.
// Never pass an opaque encrypted payload to the host as a line of text.
fn lyric_text(value: &Value) -> Result<String, String> {
    let raw = match value {
        Value::Null => return Ok(String::new()),
        Value::String(s) => s.trim(),
        _ => return Err(INVALID.into()),
    };
    let decoded = BASE64.decode(raw).ok();
    let text = match decoded.as_deref().map(str::from_utf8) {
        Some(Ok(s)) => s,
        Some(Err(_)) if raw.ends_with('=') || raw.len() >= 16 => return Ok(String::new()),
        _ => raw,
    };
    let text = text.trim_start_matches('\u{feff}').trim();
    let text = if let Some((_, rest)) = text.split_once("LyricContent=\"") {
        rest.split_once('"').ok_or(INVALID)?.0.trim()
    } else if text.starts_with("<?xml") || text.starts_with("<QrcInfos") {
        return Err(INVALID.into());
    } else {
        text
    };
    if (text.len() >= 16 && text.bytes().all(|b| b.is_ascii_hexdigit()))
        || text.chars().any(|c| c.is_control() && !c.is_whitespace())
    {
        return Ok(String::new());
    }
    Ok(lyric(text))
}

pub fn handle_lyrics(fetch: FetchFn, value: &Value, cookie: &str) -> Result<Value, String> {
    let id = text(value, &["id"]);
    if id.is_empty() {
        return Err(INVALID.into());
    }
    let mut param = id_param(id, "songId", "songMid");
    param["songtype"] = json!(0);
    param["format"] = json!("json");
    param["nobase64"] = json!(1);
    param["trans"] = json!(1);
    param["trans_t"] = json!(0);
    param["roma"] = json!(1);
    param["roma_t"] = json!(0);
    let Some(data) = cgi(
        fetch,
        cookie,
        "music.musichallSong.PlayLyricInfo",
        "GetPlayLyricInfo",
        &[param],
    )?
    .pop()
    .flatten() else {
        return Ok(Value::Null);
    };
    let mut original = None;
    for layer in ["qrc", "lyric", "lrc"]
        .iter()
        .filter_map(|key| data.get(key))
    {
        let text = lyric_text(layer)?;
        let readable = !text.is_empty();
        original = Some(text);
        if readable {
            break;
        }
    }
    let original = original.ok_or(INVALID)?;
    if original.is_empty() {
        return Ok(Value::Null);
    }
    let qrc = original.lines().any(|line| {
        line.trim()
            .strip_prefix('[')
            .and_then(|s| s.split_once(']'))
            .is_some_and(|(stamp, words)| {
                stamp.split_once(',').is_some_and(|(start, duration)| {
                    start.parse::<u32>().is_ok() && duration.parse::<u32>().is_ok()
                }) && words.contains('(')
            })
    });
    Ok(json!({
        "format": if qrc { "qrc" } else { "lrc" },
        "original": original,
        "translation": lyric_text(&data["trans"])?,
        "romanization": lyric_text(&data["roma"])?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdk::HttpReply;

    #[test]
    fn lyric_payloads_distinguish_plain_text_from_binary_data() {
        assert_eq!(lyric_text(&json!("Test")).unwrap(), "Test");
        for bytes in [vec![0xff; 16], vec![0; 16]] {
            assert_eq!(lyric_text(&json!(BASE64.encode(bytes))).unwrap(), "");
        }
        assert_eq!(
            lyric_text(&json!("<Lyric_1 LyricContent=\"unterminated")).unwrap_err(),
            INVALID
        );
    }

    #[test]
    fn anonymous_metadata_restarts_slot_numbers_for_each_batch() {
        let candidates: Vec<_> = (1..=21).map(|id| json!({"id": id.to_string()})).collect();
        let output = handle_metadata(
            |_, _, headers, body, _| {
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
                    ..Default::default()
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
