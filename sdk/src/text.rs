pub fn form_urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0f) as usize] as char);
            }
        }
    }
    out
}

fn entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ => {
            let number = name.strip_prefix('#')?;
            let n = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(n).filter(|&c| !c.is_control() || c.is_ascii_whitespace())
        }
    }
}

pub fn decode_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for part in raw.split_inclusive(';') {
        if let Some((prefix, name)) = part.strip_suffix(';').and_then(|s| s.rsplit_once('&')) {
            if let Some(c) = entity(name) {
                out.push_str(prefix);
                out.push(c);
                continue;
            }
        }
        out.push_str(part);
    }
    out
}

// Remove search highlighting before unescaping literal angle brackets in titles.
pub fn clean(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some((before, after)) = rest.split_once('<') {
        text.push_str(before);
        if let Some((tag, tail)) = after.split_once('>') {
            if tag
                .trim_start_matches('/')
                .starts_with(|c: char| c.is_ascii_alphabetic())
            {
                rest = tail;
                continue;
            }
        }
        text.push('<');
        rest = after;
    }
    text.push_str(rest);
    decode_entities(&text).trim().chars().take(1000).collect()
}

pub fn https_cover(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let path = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .or_else(|| raw.strip_prefix("//"))?;
    if path.is_empty() || path.starts_with('/') || path.contains(char::is_whitespace) {
        return None;
    }
    Some(format!("https://{path}"))
}

pub fn release_date(raw: &str) -> Option<&str> {
    let date = raw.trim().split([' ', 'T']).next()?;
    let mut parts = date.split('-');
    let number = |part: &str, width| {
        if part.len() != width || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse::<u32>().ok().filter(|&n| n > 0)
    };
    let year = number(parts.next()?, 4)?;
    let Some(month) = parts.next() else {
        return Some(date);
    };
    let days = match number(month, 2)? {
        2 if year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    let Some(day) = parts.next() else {
        return Some(date);
    };
    (number(day, 2)? <= days && parts.next().is_none()).then_some(date)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entities_are_decoded_once_and_literals_survive() {
        assert_eq!(
            clean(" <em>A&amp;B</em>&nbsp;&lt;3 &apos;&quot;&#38;&#40;&#x29; "),
            "A&B <3 '\"&()"
        );
        assert_eq!(
            clean("1 < 2 &amp;lt; &bad; &#0; &#xD800;"),
            "1 < 2 &lt; &bad; &#0; &#xD800;"
        );
    }

    #[test]
    fn cover_and_dates() {
        for value in [
            "//img.test/a.jpg",
            "http://img.test/a.jpg",
            "https://img.test/a.jpg",
        ] {
            assert_eq!(
                https_cover(value).as_deref(),
                Some("https://img.test/a.jpg")
            );
        }
        assert_eq!(https_cover("file:///tmp/cover"), None);
        assert_eq!(release_date("2024-05-08T19:00:00"), Some("2024-05-08"));
        assert_eq!(release_date("0000-00-00"), None);
        assert_eq!(release_date("2024-13"), None);
        assert_eq!(release_date("2023-02-29"), None);
        assert_eq!(release_date("2024-02-29"), Some("2024-02-29"));
    }
}
