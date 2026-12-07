use std::time::Duration;

use serde_json::Value;

use crate::model::Policy;

pub const USER_AGENT: &str = concat!(
    "Youtube Music Desktop/",
    env!("CARGO_PKG_VERSION"),
    " (https://github.com/ponder2000/youtube-music-desktop)"
);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub at: f64,
    pub text: String,
}

pub fn base_url(policy: &Policy) -> String {
    if policy.home().scheme() == "http" {
        policy.home().origin().ascii_serialization()
    } else {
        "https://lrclib.net".into()
    }
}

/// Parses the line-synced LRC subset that LRCLIB serves: `[mm:ss.xx]` stamps,
/// optionally several per line, plus untimed metadata tags which are skipped.
pub fn parse_lrc(input: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    for raw in input.lines() {
        let mut rest = raw;
        let mut stamps = Vec::new();
        while let Some(tag) = rest.strip_prefix('[')
            && let Some((tag, tail)) = tag.split_once(']')
        {
            if let Some(at) = stamp(tag) {
                stamps.push(at);
            }
            rest = tail;
        }
        let text = rest.trim();
        if stamps.is_empty() || text.is_empty() {
            continue;
        }
        lines.extend(stamps.into_iter().map(|at| Line {
            at,
            text: text.to_owned(),
        }));
    }
    lines.sort_by(|left, right| left.at.total_cmp(&right.at));
    lines.dedup_by(|left, right| left.at == right.at && left.text == right.text);
    lines
}

fn stamp(tag: &str) -> Option<f64> {
    let (minutes, seconds) = tag.split_once(':')?;
    let minutes: f64 = minutes.parse().ok()?;
    let seconds: f64 = seconds.parse().ok()?;
    (minutes >= 0. && (0. ..60.).contains(&seconds)).then_some(minutes * 60. + seconds)
}

pub fn find(base: &str, track: &Track) -> Result<Vec<Line>, String> {
    if track.title.is_empty() {
        return Err("No track is playing.".into());
    }
    // ureq defaults to rustls; this build uses the system TLS stack instead.
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .into();
    let mut url = format!("{base}/api/search?track_name={}", urlencode(&track.title));
    if !track.artist.is_empty() {
        url.push_str(&format!("&artist_name={}", urlencode(&track.artist)));
    }
    let body = agent
        .get(&url)
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|error| format!("Lyrics request failed: {error}"))?
        .body_mut()
        .read_to_string()
        .map_err(|error| format!("Lyrics response failed: {error}"))?;
    let records: Value =
        serde_json::from_str(&body).map_err(|_| "Lyrics response was not JSON.".to_string())?;
    select(&records, track.duration)
}

fn select(records: &Value, duration: f64) -> Result<Vec<Line>, String> {
    let records = records
        .as_array()
        .ok_or_else(|| "Lyrics response was not a list.".to_string())?;
    let close = |record: &Value| {
        let candidate = record
            .get("duration")
            .and_then(Value::as_f64)
            .unwrap_or_default();
        duration <= 0. || candidate <= 0. || (candidate - duration).abs() <= 5.
    };
    let synced = records
        .iter()
        .filter(|record| close(record))
        .filter_map(|record| {
            record
                .get("syncedLyrics")
                .and_then(Value::as_str)
                .map(parse_lrc)
        })
        .find(|lines| !lines.is_empty());
    synced.ok_or_else(|| "No synced lyrics found for this track.".into())
}

fn urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lrc_parsing_keeps_multiple_stamps_and_sorts() {
        let lines = parse_lrc(
            "[ar:Artist]\n[00:12.50]second\n[00:01.00][00:20.00]repeat\nplain\n[00:30]last\n",
        );
        assert_eq!(
            lines,
            vec![
                Line {
                    at: 1.,
                    text: "repeat".into()
                },
                Line {
                    at: 12.5,
                    text: "second".into()
                },
                Line {
                    at: 20.,
                    text: "repeat".into()
                },
                Line {
                    at: 30.,
                    text: "last".into()
                },
            ]
        );
        assert!(parse_lrc("[99:99.99]bad\n[00:05.00]  ").is_empty());
    }

    #[test]
    fn selection_prefers_matching_duration_and_skips_unsynced() {
        let records = serde_json::json!([
            { "duration": 90., "syncedLyrics": "[00:01.00]wrong length" },
            { "duration": 10., "syncedLyrics": null },
            { "duration": 12., "syncedLyrics": "[00:01.00]right" }
        ]);
        assert_eq!(select(&records, 11.5).unwrap()[0].text, "right");
        assert!(select(&records, 90.).is_ok());
        assert!(select(&serde_json::json!([]), 10.).is_err());
    }

    #[test]
    #[ignore = "contacts lrclib.net"]
    fn live_lookup_returns_synced_lines() {
        let track = Track {
            title: "Kesariya".into(),
            artist: "Arijit Singh".into(),
            ..Track::default()
        };
        assert!(!find("https://lrclib.net", &track).unwrap().is_empty());
    }

    #[test]
    fn query_encoding_covers_spaces_and_symbols() {
        assert_eq!(
            urlencode("Tum Se (Live) & More"),
            "Tum+Se+%28Live%29+%26+More"
        );
    }

    #[test]
    fn lyric_origin_is_the_fixture_server_only_for_local_policy() {
        let production = Policy::production();
        assert_eq!(base_url(&production), "https://lrclib.net");
        #[cfg(feature = "fixture")]
        {
            let local = url::Url::parse("http://127.0.0.1:4321/").unwrap();
            let policy = Policy::fixture(local).unwrap();
            assert_eq!(base_url(&policy), "http://127.0.0.1:4321");
        }
    }
}
