use std::{sync::OnceLock, time::Duration};

use reqwest::Client;
use serde::Deserialize;

const LRCLIB_GET_URL: &str = "https://lrclib.net/api/get";
const USER_AGENT: &str = "ytm-lite/0.1.0";

static HTTP_CLIENT: OnceLock<Client> = OnceLock::new();

fn http_client() -> &'static Client {
    HTTP_CLIENT.get_or_init(|| {
        Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(10))
            .pool_max_idle_per_host(1)
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

/// A single line of song lyrics with its playback timestamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    pub timestamp: Duration,
    pub text: String,
}

/// Fetched lyrics for a track, either time-synced (LRC) or plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsData {
    pub lines: Vec<LyricLine>,
    pub is_synced: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcLibResponse {
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
}

/// Fetches synchronized (or fallback plain) lyrics from LRCLIB.
pub async fn fetch_lyrics(artist: &str, title: &str, duration_sec: u64) -> Option<LyricsData> {
    let duration_str = duration_sec.to_string();
    let response = http_client()
        .get(LRCLIB_GET_URL)
        .query(&[
            ("artist_name", artist),
            ("track_name", title),
            ("duration", duration_str.as_str()),
        ])
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;

    let payload: LrcLibResponse = response.json().await.ok()?;

    if let Some(synced) = payload.synced_lyrics.as_deref() {
        let lines = parse_lrc(synced);
        if !lines.is_empty() {
            return Some(LyricsData {
                lines,
                is_synced: true,
            });
        }
    }

    if let Some(plain) = payload.plain_lyrics.as_deref() {
        let lines = parse_plain_lyrics(plain);
        if !lines.is_empty() {
            return Some(LyricsData {
                lines,
                is_synced: false,
            });
        }
    }

    None
}

/// Parses LRC-formatted text (`[mm:ss.xx] line`) into timestamp-sorted `LyricLine`s.
pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();

    for raw_line in lrc.lines() {
        let mut rest = raw_line.trim();
        let mut timestamps = Vec::new();

        while let Some(after_open) = rest.strip_prefix('[') {
            let Some((tag, after_close)) = after_open.split_once(']') else {
                break;
            };
            if let Some(ts) = parse_lrc_timestamp(tag.trim()) {
                timestamps.push(ts);
                rest = after_close.trim_start();
            } else {
                // Non-timestamp tag (e.g. [ar:...], [ti:...]) — stop parsing tags on this line.
                break;
            }
        }

        if timestamps.is_empty() {
            continue;
        }

        let trimmed_text = rest.trim();
        let text = if trimmed_text.is_empty() {
            String::from("♪")
        } else {
            trimmed_text.to_owned()
        };

        for timestamp in timestamps {
            lines.push(LyricLine {
                timestamp,
                text: text.clone(),
            });
        }
    }

    lines.sort_by_key(|line| line.timestamp);
    lines
}

fn parse_plain_lyrics(plain: &str) -> Vec<LyricLine> {
    plain
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| LyricLine {
            timestamp: Duration::ZERO,
            text: line.to_owned(),
        })
        .collect()
}

fn parse_lrc_timestamp(tag: &str) -> Option<Duration> {
    let (mins_str, sec_part) = tag.split_once(':')?;
    let mins: u64 = mins_str.parse().ok()?;

    let (secs_str, frac_str) = match sec_part.split_once('.') {
        Some((s, f)) => (s, Some(f)),
        None => (sec_part, None),
    };
    let secs: u64 = secs_str.parse().ok()?;
    if secs >= 60 {
        return None;
    }

    let millis = match frac_str {
        None => 0,
        Some(f) if !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()) => match f.len() {
            1 => f.parse::<u64>().ok()? * 100,
            2 => f.parse::<u64>().ok()? * 10,
            3 => f.parse::<u64>().ok()?,
            _ => f[..3].parse::<u64>().ok()?,
        },
        Some(_) => return None,
    };

    Some(Duration::from_secs(mins * 60 + secs) + Duration::from_millis(millis))
}

/// Returns the index of the active lyric line for `position` (assuming `lines` is sorted).
pub fn find_active_line_index(lines: &[LyricLine], position: Duration) -> usize {
    if lines.is_empty() {
        return 0;
    }
    lines.partition_point(|line| line.timestamp <= position).saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_lrc_timestamp() {
        let lrc = "[01:23.45] Instant Crush";
        let lines = parse_lrc(lrc);

        assert_eq!(lines.len(), 1);
        assert_eq!(
            lines[0],
            LyricLine {
                timestamp: Duration::from_secs(83) + Duration::from_millis(450),
                text: String::from("Instant Crush"),
            }
        );
    }

    #[test]
    fn parses_multiple_lines_sorts_and_replaces_empty_with_note() {
        let lrc = "\
[ti:Test Song]
[ar:Test Artist]
[01:23.45] Second line
[00:05.10]
[00:01.00][00:30.00] Repeated chorus
";
        let lines = parse_lrc(lrc);

        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].timestamp, Duration::from_secs(1));
        assert_eq!(lines[0].text, "Repeated chorus");
        assert_eq!(
            lines[1].timestamp,
            Duration::from_secs(5) + Duration::from_millis(100)
        );
        assert_eq!(lines[1].text, "♪");
        assert_eq!(lines[2].timestamp, Duration::from_secs(30));
        assert_eq!(lines[2].text, "Repeated chorus");
        assert_eq!(
            lines[3].timestamp,
            Duration::from_secs(83) + Duration::from_millis(450)
        );
        assert_eq!(lines[3].text, "Second line");
    }

    #[test]
    fn finds_active_line_index_across_positions() {
        let lines = parse_lrc("[00:10.00] Line 1\n[00:20.50] Line 2\n[01:23.45] Line 3");

        assert_eq!(find_active_line_index(&[], Duration::from_secs(5)), 0);
        assert_eq!(find_active_line_index(&lines, Duration::from_secs(0)), 0);
        assert_eq!(find_active_line_index(&lines, Duration::from_secs(10)), 0);
        assert_eq!(find_active_line_index(&lines, Duration::from_secs(15)), 0);
        assert_eq!(
            find_active_line_index(&lines, Duration::from_secs(20) + Duration::from_millis(500)),
            1
        );
        assert_eq!(find_active_line_index(&lines, Duration::from_secs(90)), 2);
    }

    #[test]
    fn parses_plain_lyrics_with_zero_timestamps() {
        let lines = parse_plain_lyrics("First line\n\nSecond line\n");
        assert_eq!(
            lines,
            vec![
                LyricLine {
                    timestamp: Duration::ZERO,
                    text: String::from("First line"),
                },
                LyricLine {
                    timestamp: Duration::ZERO,
                    text: String::from("Second line"),
                },
            ]
        );
    }
}
