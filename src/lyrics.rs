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

    // YouTube Music reports multiple artists for many tracks; widen the search
    // rather than give up when the first query has no duration-compatible match.
    let mut queries = vec![format!(
        "track_name={}&artist_name={}",
        urlencode(&track.title),
        urlencode(&track.artist)
    )];
    queries.push(format!("track_name={}", urlencode(&track.title)));
    if !track.artist.is_empty() {
        queries.push(format!(
            "q={}",
            urlencode(&format!("{} {}", track.title, track.artist))
        ));
    }
    let mut bodies = Vec::new();
    for query in queries {
        let url = format!("{base}/api/search?{query}");
        let body = agent
            .get(&url)
            .header("User-Agent", USER_AGENT)
            .call()
            .map_err(|error| format!("Lyrics request failed: {error}"))?
            .body_mut()
            .read_to_string()
            .map_err(|error| format!("Lyrics response failed: {error}"))?;
        let records: Value = match serde_json::from_str(&body) {
            Ok(records) => records,
            Err(_) => continue,
        };
        if let Some(lines) = pick(&records, track.duration, true) {
            return Ok(lines);
        }
        bodies.push(records);
    }
    for records in &bodies {
        if let Some(lines) = pick(records, track.duration, false) {
            return Ok(lines);
        }
    }
    Err("No lyrics found for this track.".into())
}

/// `synced` prefers timed lines; otherwise plain text is split so something can be shown.
fn pick(records: &Value, duration: f64, synced: bool) -> Option<Vec<Line>> {
    let records = records.as_array()?;
    let distance = |record: &Value| {
        let candidate = record
            .get("duration")
            .and_then(Value::as_f64)
            .unwrap_or_default();
        if duration <= 0. || candidate <= 0. {
            0.
        } else {
            (candidate - duration).abs()
        }
    };
    let mut ranked: Vec<&Value> = records.iter().collect();
    ranked.sort_by(|left, right| distance(left).total_cmp(&distance(right)));
    ranked.into_iter().find_map(|record| {
        let lines = if synced {
            parse_lrc(record.get("syncedLyrics")?.as_str()?)
        } else {
            record
                .get("plainLyrics")?
                .as_str()?
                .lines()
                .map(|text| Line {
                    at: -1.,
                    text: text.trim().to_owned(),
                })
                .filter(|line| !line.text.is_empty())
                .collect::<Vec<_>>()
        };
        (!lines.is_empty() && distance(record) <= 30.).then_some(lines)
    })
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
        assert_eq!(pick(&records, 11.5, true).unwrap()[0].text, "right");
        assert_eq!(pick(&records, 90., true).unwrap()[0].text, "wrong length");
        assert!(pick(&serde_json::json!([]), 10., true).is_none());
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
    #[ignore = "contacts lrclib.net"]
    fn live_lookup_matches_the_reported_track() {
        for duration in [157., 0.] {
            let track = Track {
                title: "Yeh Fitoor Mera".into(),
                artist: "Arijit Singh".into(),
                duration,
                ..Track::default()
            };
            let found = find("https://lrclib.net", &track);
            println!(
                "duration={duration} -> {:?}",
                found.as_ref().map(|l| (l.len(), l.first()))
            );
            assert!(found.is_ok_and(|lines| !lines.is_empty()));
        }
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
