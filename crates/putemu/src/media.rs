use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

pub static VIDEO: &[u8] = include_bytes!("../assets/counter.mp4");
pub static SEGMENTS: &[u8] = include_bytes!("../assets/counter.ts");
pub static SUBTITLE: &str = include_str!("../assets/counter.srt");
pub static FRAME: &[u8] = include_bytes!("../assets/counter.jpg");
pub static ICON: &[u8] = include_bytes!("../assets/icon.png");

pub static CLIP: LazyLock<Clip> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/counter.json"))
        .expect("cargo xtask clips writes counter.json")
});

#[derive(Debug, Deserialize)]
pub struct Clip {
    pub seconds: f64,
    pub bit_rate: u64,
    pub video_bit_rate: u64,
    pub audio_bit_rate: u64,
    pub segments: Vec<Segment>,
    pub keyframes: Vec<Keyframe>,
}

#[derive(Debug, Deserialize)]
pub struct Segment {
    pub seconds: f64,
    pub offset: usize,
    pub length: usize,
}

#[derive(Debug, Deserialize)]
pub struct Keyframe {
    pub segment: usize,
    pub seconds: f64,
    pub offset: usize,
    pub length: usize,
}

const VOD_HEADER: &str = "#EXT-X-ALLOW-CACHE:YES\n#EXT-X-PLAYLIST-TYPE:VOD\n\
                          #EXT-X-VERSION:3\n#EXT-X-MEDIA-SEQUENCE:1\n";

pub struct SubtitleLink {
    pub language: Option<Language>,
    pub is_default: bool,
    pub name: String,
    pub url: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Language {
    pub code: String,
    pub name: String,
    /// Whether a player shows it without a choice.
    #[serde(default)]
    pub default: bool,
}

pub fn master_playlist(video: &str, keyframes: &str, subtitles: &[SubtitleLink]) -> String {
    let clip = &*CLIP;
    let largest = clip
        .keyframes
        .iter()
        .map(|frame| frame.length)
        .max()
        .unwrap_or(0);
    let group = if subtitles.is_empty() {
        ""
    } else {
        ",SUBTITLES=\"subs0\""
    };
    let mut text = format!(
        "#EXTM3U\n#EXT-X-STREAM-INF:PROGRAM-ID=1,BANDWIDTH={},RESOLUTION=640x360,\
         FRAME-RATE=24.000,CODECS=\"avc1.64001f,mp4a.40.2\",CLOSED-CAPTIONS=NONE{group}\n\
         {video}\n\n#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH={},RESOLUTION=640x360,\
         CODECS=\"avc1.64001f\",URI=\"{keyframes}\"\n",
        clip.video_bit_rate + clip.audio_bit_rate,
        largest * 8 / 2,
    );
    for link in subtitles {
        let (code, language) = link
            .language
            .as_ref()
            .map_or(("Unknown", "Unknown"), |known| (&known.code, &known.name));
        let is_default = if link.is_default { "YES" } else { "NO" };
        text += &format!(
            "\n#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs0\",LANGUAGE=\"{code}\",\
             NAME=\"{language} - {}\",AUTOSELECT={is_default},DEFAULT={is_default},URI=\"{}\"\n",
            link.name, link.url,
        );
    }
    text
}

pub fn video_playlist(segment_url: impl Fn(usize) -> String) -> String {
    let longest = CLIP
        .segments
        .iter()
        .map(|segment| segment.seconds)
        .fold(0.0, f64::max)
        .ceil();
    let mut text = format!("#EXTM3U\n#EXT-X-TARGETDURATION:{longest}\n{VOD_HEADER}");
    for (index, segment) in CLIP.segments.iter().enumerate() {
        text += &format!(
            "#EXTINF:{:.3},\n{}\n",
            segment.seconds,
            segment_url(index + 1)
        );
    }
    text + "#EXT-X-ENDLIST\n"
}

pub fn keyframe_playlist(segment_url: impl Fn(usize) -> String) -> String {
    let mut text = "#EXTM3U\n#EXT-X-TARGETDURATION:10\n#EXT-X-VERSION:4\n\
                    #EXT-X-MEDIA-SEQUENCE:1\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-I-FRAMES-ONLY\n"
        .to_owned();
    for frame in &CLIP.keyframes {
        text += &format!(
            "#EXTINF:{:.3},\n#EXT-X-BYTERANGE:{}@{}\n{}\n",
            frame.seconds,
            frame.length,
            frame.offset,
            segment_url(frame.segment + 1)
        );
    }
    text + "#EXT-X-ENDLIST\n"
}

pub fn subtitle_playlist(srt: &str, url: &str) -> String {
    format!(
        "#EXTM3U\n#EXT-X-TARGETDURATION:600\n{VOD_HEADER}#EXTINF:{:.3},\n{url}\n#EXT-X-ENDLIST\n",
        last_cue_end(srt)
    )
}

pub fn segment_count() -> usize {
    CLIP.segments.len()
}

pub fn segment(name: &str) -> Option<&'static [u8]> {
    let number: usize = name
        .strip_prefix("seg-")?
        .strip_suffix("-v1-a1.ts")?
        .parse()
        .ok()?;
    let segment = CLIP.segments.get(number.checked_sub(1)?)?;
    SEGMENTS.get(segment.offset..segment.offset + segment.length)
}

pub fn webvtt(srt: &str) -> String {
    let mut text = "WEBVTT\n\n".to_owned();
    for line in srt.lines() {
        if line.contains(" --> ") {
            text += &line.replace(',', ".");
        } else {
            text += line;
        }
        text.push('\n');
    }
    text
}

fn last_cue_end(srt: &str) -> f64 {
    srt.lines()
        .filter_map(|line| line.split_once(" --> "))
        .filter_map(|(_, end)| {
            let (clock, millis) = end.trim().split_once(',')?;
            let seconds = clock.split(':').try_fold(0, |total: u32, part| {
                Some(total * 60 + part.parse::<u32>().ok()?)
            })?;
            Some(f64::from(seconds) + f64::from(millis.parse::<u32>().ok()?) / 1000.0)
        })
        .fold(0.0, f64::max)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Range {
    Whole,
    Part { start: usize, end: usize },
    Impossible,
}

/// Reads a `Range` header. `end` is one past the last byte.
pub fn byte_range(header: Option<&str>, length: usize) -> Range {
    let Some((first, last)) = header
        .and_then(|value| value.strip_prefix("bytes="))
        .and_then(|value| value.split_once('-'))
    else {
        return Range::Whole;
    };
    let part = |start: usize, end: usize| {
        if start < end {
            Range::Part { start, end }
        } else {
            Range::Impossible
        }
    };
    match (first.trim().parse::<usize>(), last.trim().parse::<usize>()) {
        (Ok(start), Ok(end)) if end < start => Range::Whole,
        (Ok(start), Ok(end)) => part(start, end.saturating_add(1).min(length)),
        (Ok(start), Err(_)) if last.trim().is_empty() => part(start, length),
        (Err(_), Ok(count)) if first.trim().is_empty() => part(
            if count == 0 {
                length
            } else {
                length.saturating_sub(count)
            },
            length,
        ),
        _ => Range::Whole,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_byte_ranges() {
        let part = |start, end| Range::Part { start, end };
        for (header, expected) in [
            ("bytes=0-99", part(0, 100)),
            ("bytes=990-2000", part(990, 1000)),
            ("bytes=5-", part(5, 1000)),
            ("bytes=-10", part(990, 1000)),
            ("bytes=-5000", part(0, 1000)),
            ("bytes=1000-", Range::Impossible),
            ("bytes=-0", Range::Impossible),
            ("bytes=9-3", Range::Whole),
            ("bytes=0-1,4-5", Range::Whole),
            ("lines=0-1", Range::Whole),
        ] {
            assert_eq!(byte_range(Some(header), 1000), expected, "{header}");
        }
        assert_eq!(byte_range(None, 1000), Range::Whole);
    }

    #[test]
    fn segments_cover_the_whole_stream_and_start_with_a_sync_byte() {
        let mut total = 0;
        for number in 1..=CLIP.segments.len() {
            let bytes = segment(&format!("seg-{number}-v1-a1.ts")).unwrap();
            assert_eq!(bytes[0], 0x47);
            total += bytes.len();
        }
        assert_eq!(total, SEGMENTS.len());
        let seconds: f64 = CLIP.segments.iter().map(|segment| segment.seconds).sum();
        assert!((seconds - CLIP.seconds).abs() < 0.1, "{seconds}");
        assert!(segment("seg-0-v1-a1.ts").is_none());
        assert!(segment(&format!("seg-{}-v1-a1.ts", CLIP.segments.len() + 1)).is_none());
    }

    #[test]
    fn keyframes_point_at_transport_stream_packets() {
        for frame in &CLIP.keyframes {
            let bytes = segment(&format!("seg-{}-v1-a1.ts", frame.segment + 1)).unwrap();
            assert_eq!(bytes[frame.offset], 0x47);
            assert_eq!(frame.length % 188, 0);
        }
    }

    #[test]
    fn turns_subtitles_into_webvtt() {
        let vtt = webvtt("1\n00:00:01,000 --> 00:00:04,500\nHello, you.\n");
        assert_eq!(
            vtt,
            "WEBVTT\n\n1\n00:00:01.000 --> 00:00:04.500\nHello, you.\n"
        );
        assert!((last_cue_end(SUBTITLE) - 55.0).abs() < f64::EPSILON);
    }
}
