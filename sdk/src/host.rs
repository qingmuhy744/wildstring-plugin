use std::collections::BTreeMap;
use std::io::{self, Read, Write};

#[cfg(target_arch = "wasm32")]
use crate::{BASE64, INVALID, LIMITED};
#[cfg(target_arch = "wasm32")]
use base64::Engine;
use serde_json::{json, Value};

const FAILED: &str = "source_plugin_worker_failed";

#[derive(Default)]
pub struct HttpReply {
    pub status: u16,
    pub body: Vec<u8>,
    pub headers: Value,
}

impl HttpReply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers[name].as_str()
    }

    pub fn cookies(&self) -> BTreeMap<String, String> {
        // Older hosts join lines with "; ", so cookie attributes need filtering.
        let (raw, separator) = match self.header("set-cookie-lines").filter(|s| !s.is_empty()) {
            Some(lines) => (lines, '\n'),
            None => (self.header("set-cookie").unwrap_or(""), ';'),
        };
        raw.split(separator)
            .filter_map(|line| {
                let (name, value) = line.split(';').next()?.split_once('=')?;
                let name = name.trim();
                if separator == ';'
                    && matches!(
                        name.to_ascii_lowercase().as_str(),
                        "path" | "domain" | "expires" | "max-age" | "samesite" | "priority"
                    )
                {
                    return None;
                }
                Some((name.to_owned(), value.trim().to_owned()))
            })
            .collect()
    }
}

pub type FetchFn =
    fn(&str, &str, BTreeMap<String, String>, &[u8], bool) -> Result<HttpReply, String>;
type QrHandler = fn(FetchFn, &Value) -> Result<Value, String>;
type Handler = fn(FetchFn, &Value, &str) -> Result<Value, String>;

#[cfg(target_arch = "wasm32")]
#[link(wasm_import_module = "wildstring")]
extern "C" {
    fn http_fetch(req_ptr: i32, req_len: i32, out_ptr_ptr: i32, out_len_ptr: i32) -> i32;
}

#[cfg(target_arch = "wasm32")]
#[no_mangle]
pub extern "C" fn ws_alloc(len: i32) -> i32 {
    if len <= 0 {
        return 0;
    }
    let mut buf = Vec::<u8>::with_capacity(len as usize);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr as i32
}

#[cfg(target_arch = "wasm32")]
fn host_fetch(
    method: &str,
    url: &str,
    headers: BTreeMap<String, String>,
    body: &[u8],
    no_redirect: bool,
) -> Result<HttpReply, String> {
    let mut req = json!({
        "method": method,
        "url": url,
        "headers": headers,
        "body_base64": BASE64.encode(body),
    });
    if no_redirect {
        req["no_redirect"] = Value::Bool(true);
    }
    let req_bytes = serde_json::to_vec(&req).map_err(|_| FAILED)?;
    let mut out_ptr: u32 = 0;
    let mut out_len: u32 = 0;
    let rc = unsafe {
        http_fetch(
            req_bytes.as_ptr() as i32,
            req_bytes.len() as i32,
            (&mut out_ptr as *mut u32) as i32,
            (&mut out_len as *mut u32) as i32,
        )
    };
    match rc {
        0 => {}
        -2 => return Err("source_plugin_endpoint_rejected".into()),
        -3 => return Err("source_plugin_timeout".into()),
        -4 => return Err(INVALID.into()),
        -5 => return Err(LIMITED.into()),
        _ => return Err(FAILED.into()),
    }
    if out_ptr == 0 || out_len == 0 {
        return Err(INVALID.into());
    }
    // The host fills exactly the buffer allocated by ws_alloc and transfers it back.
    let resp_bytes =
        unsafe { Vec::from_raw_parts(out_ptr as *mut u8, out_len as usize, out_len as usize) };
    let mut resp: Value = serde_json::from_slice(&resp_bytes).map_err(|_| INVALID)?;
    drop(resp_bytes);
    Ok(HttpReply {
        status: u16::try_from(resp["status"].as_u64().ok_or(INVALID)?).map_err(|_| INVALID)?,
        body: BASE64
            .decode(resp["body_base64"].as_str().ok_or(INVALID)?)
            .map_err(|_| INVALID)?,
        headers: resp["headers"].take(),
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn host_fetch(
    _method: &str,
    _url: &str,
    _headers: BTreeMap<String, String>,
    _body: &[u8],
    _no_redirect: bool,
) -> Result<HttpReply, String> {
    Err(FAILED.into())
}

pub fn run(
    search: Handler,
    metadata: Handler,
    lyrics: Handler,
    qr_start: QrHandler,
    qr_poll: QrHandler,
) {
    let mut input = Vec::new();
    let result = io::stdin()
        .take(256 * 1024)
        .read_to_end(&mut input)
        .ok()
        .and_then(|_| serde_json::from_slice::<Value>(&input).ok())
        .ok_or_else(|| FAILED.to_owned())
        .and_then(|req| {
            let handler = match req["method"].as_str() {
                Some("ping") => return Ok(json!("pong")),
                Some("auth_qr_start") => return qr_start(host_fetch, &req["value"]),
                Some("auth_qr_poll") => return qr_poll(host_fetch, &req["value"]),
                Some("search") => search,
                Some("metadata") => metadata,
                Some("lyrics") => lyrics,
                _ => return Err(FAILED.into()),
            };
            handler(
                host_fetch,
                &req["value"],
                req["secrets"]["cookie"].as_str().unwrap_or(""),
            )
        });
    let mut payload = json!({});
    match result {
        Ok(value) => payload["value"] = value,
        Err(code) => payload["error"] = Value::String(code),
    }
    if let Ok(bytes) = serde_json::to_vec(&payload) {
        let _ = io::stdout().write_all(&bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_cookie_lines_and_preserves_embedded_equals() {
        let mut reply = HttpReply {
            headers: json!({
                "set-cookie-lines": "a=one==; Path=/; HttpOnly\nb=two; Expires=Thu, 01 Jan 2037 00:00:00 GMT",
                "set-cookie": "a=old; Path=/; b=three; Domain=example.com; Secure; SameSite=Lax",
            }),
            ..Default::default()
        };
        assert_eq!(
            reply.cookies(),
            BTreeMap::from([("a".into(), "one==".into()), ("b".into(), "two".into())])
        );
        reply.headers["set-cookie-lines"] = Value::Null;
        assert_eq!(
            reply.cookies(),
            BTreeMap::from([("a".into(), "old".into()), ("b".into(), "three".into())])
        );
    }
}
