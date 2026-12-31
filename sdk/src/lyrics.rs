use std::fmt::Write;

use crate::decode_entities;

pub fn lrc_stamp(ms: i64) -> String {
    format!("[{:02}:{:02}.{:03}]", ms / 60000, ms / 1000 % 60, ms % 1000)
}

fn lrc_ms(stamp: &str) -> Option<i64> {
    let (min, rest) = stamp.split_once(':')?;
    let (sec, frac) = rest.split_once(['.', ':']).unwrap_or((rest, ""));
    if min.len() > 3 || sec.len() != 2 || frac.len() > 3 {
        return None;
    }
    let ms = if frac.is_empty() {
        0
    } else {
        frac.parse::<u32>().ok()? * 10u32.pow(3 - frac.len() as u32)
    };
    Some(min.parse::<i64>().ok()? * 60000 + sec.parse::<i64>().ok()? * 1000 + i64::from(ms))
}

fn offset(line: &str) -> Option<i64> {
    let (name, ms) = line
        .trim()
        .strip_prefix('[')?
        .strip_suffix(']')?
        .split_once(':')?;
    name.eq_ignore_ascii_case("offset")
        .then(|| ms.trim().parse::<i32>().ok().map(i64::from))?
}

// The host reads absolute YRC/QRC word starts but adds KRC word starts to the line.
fn shift_line(line: &str, offset: i64) -> String {
    let mut out = String::new();
    let mut rest = line.trim_start();
    while let Some((stamp, tail)) = rest.strip_prefix('[').and_then(|s| s.split_once(']')) {
        if let Some(ms) = lrc_ms(stamp) {
            out.push_str(&lrc_stamp((ms - offset).max(0)));
            rest = tail;
            continue;
        }
        if let Some((start, duration)) = stamp.split_once(',') {
            if let Ok(ms) = start.parse::<u32>() {
                let shifted = (i64::from(ms) - offset).max(0);
                let _ = write!(out, "[{shifted},{duration}]");
                rest = tail;
                while let Some((before, word)) = rest.split_once('(') {
                    out.push_str(before);
                    out.push('(');
                    rest = word;
                    if let Some((time, after)) = word.split_once(',') {
                        if let Ok(start) = time.parse::<u32>() {
                            let _ = write!(out, "{},", (i64::from(start) - offset).max(0));
                            rest = after;
                        }
                    }
                }
            }
        }
        break;
    }
    out.push_str(rest);
    out
}

fn has_text(line: &str) -> bool {
    let mut rest = line.trim();
    while let Some((_, text)) = rest.strip_prefix('[').and_then(|s| s.split_once(']')) {
        rest = text.trim_start();
    }
    if rest.is_empty() {
        return false;
    }
    // Compare only the visible text, including placeholders split across timed words.
    let mut text = String::new();
    while let Some(index) = rest.find(['(', '<']) {
        text.push_str(&rest[..index]);
        rest = &rest[index..];
        let close = if rest.starts_with('<') { '>' } else { ')' };
        if let Some((tag, tail)) = rest[1..].split_once(close) {
            if tag.contains(',') && tag.bytes().all(|b| b.is_ascii_digit() || b == b',') {
                rest = tail;
                continue;
            }
        }
        text.push_str(&rest[..1]);
        rest = &rest[1..];
    }
    text.push_str(rest);
    text.retain(|c| {
        !c.is_whitespace() && !matches!(c, '，' | ',' | '。' | '!' | '！' | '~' | '～')
    });
    !matches!(
        text.as_str(),
        "" | "纯音乐请欣赏"
            | "纯音乐请您欣赏"
            | "纯音乐无歌词"
            | "此歌曲为没有填词的纯音乐请您欣赏"
            | "此歌曲为没有填词的纯音乐请欣赏"
            | "暂无歌词"
    )
}

pub fn lyric(raw: &str) -> String {
    let text = decode_entities(raw.trim().trim_start_matches('\u{feff}').trim());
    if !text.lines().any(has_text) {
        return String::new();
    }
    // The Go online parser ignores offset tags. Materialize the last offset once.
    let Some(delta) = text.lines().rev().find_map(offset) else {
        return text;
    };
    text.lines()
        .filter(|line| offset(line).is_none())
        .map(|line| shift_line(line, delta))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applies_last_offset_to_each_timestamp() {
        assert_eq!(
            lyric("[offset:-99]\n[00:00.1][00:02.03]A\n[Offset:+120]"),
            "[00:00.000][00:01.910]A"
        );
        assert_eq!(
            lyric("[offset:-50]\n[1000,500]A(1000,500)"),
            "[1050,500]A(1050,500)"
        );
        assert_eq!(
            lyric("[offset:15]\n[1000,500](1000,500,0)A"),
            "[985,500](985,500,0)A"
        );
        assert_eq!(
            lyric("[offset:15]\n[1000,500]<0,500,0>A"),
            "[985,500]<0,500,0>A"
        );
    }

    #[test]
    fn suppresses_only_empty_or_instrumental_layers() {
        for raw in [
            "[ti:A]\n[00:00.00] ",
            "[00:01]纯音乐，请欣赏！",
            "[0,1000]<0,200,0>纯音乐<200,800,0>请欣赏",
            "纯音乐(0,10)，请欣赏(10,20)",
        ] {
            assert!(lyric(raw).is_empty());
        }
        assert_eq!(lyric("\u{feff}[00:01]纯音乐 &amp; A"), "[00:01]纯音乐 & A");
    }
}
