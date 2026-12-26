use std::error::Error;
use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use crate::putemu::child;

const SECONDS: u32 = 60;
const SEGMENT_SECONDS: &str = "10";
/// Just above ten seconds, so that the audio makes six segments like the video.
const AUDIO_SEGMENT_SECONDS: &str = "10.005";
const FRAMES_PER_KEYFRAME: &str = "48";
const KEYFRAME_SECONDS: f64 = 2.0;

type Span = (f64, u64, u64);

struct Audio<'a> {
    default: bool,
    language: &'a str,
    name: &'a str,
    playlist: &'a Path,
}

pub fn generate(root: &Path) -> Result<(), Box<dyn Error>> {
    let assets = root.join("crates/putemu/assets");
    let work = root.join("target/clips");
    fs::create_dir_all(&assets)?;
    fs::create_dir_all(&work)?;
    let mp4 = assets.join("counter.mp4");
    let ts = assets.join("counter.ts");

    let video = format!("testsrc=size=640x360:rate=24:duration={SECONDS}");
    let audio = format!("sine=frequency=330:beep_factor=4:sample_rate=48000:duration={SECONDS}");
    ffmpeg(&[
        "-bitexact",
        "-f",
        "lavfi",
        "-i",
        &video,
        "-f",
        "lavfi",
        "-i",
        &audio,
        "-map_metadata",
        "-1",
        "-c:v",
        "libx264",
        "-preset",
        "veryslow",
        "-tune",
        "animation",
        "-crf",
        "34",
        "-profile:v",
        "high",
        "-level",
        "3.1",
        "-pix_fmt",
        "yuv420p",
        "-g",
        FRAMES_PER_KEYFRAME,
        "-keyint_min",
        FRAMES_PER_KEYFRAME,
        "-sc_threshold",
        "0",
        "-c:a",
        "aac",
        "-b:a",
        "32k",
        "-ac",
        "2",
        "-fflags",
        "+bitexact",
        "-flags:v",
        "+bitexact",
        "-flags:a",
        "+bitexact",
        "-movflags",
        "+faststart",
        path(&mp4)?,
    ])?;
    let playlist = work.join("counter.m3u8");
    ffmpeg(&[
        "-i",
        path(&mp4)?,
        "-c",
        "copy",
        "-f",
        "hls",
        "-hls_time",
        SEGMENT_SECONDS,
        "-hls_playlist_type",
        "vod",
        "-hls_flags",
        "single_file",
        "-hls_segment_filename",
        path(&ts)?,
        path(&playlist)?,
    ])?;

    let video_only = assets.join("counter-video.ts");
    let video_only_playlist = work.join("counter-video.m3u8");
    ffmpeg(&[
        "-i",
        path(&mp4)?,
        "-an",
        "-c",
        "copy",
        "-f",
        "hls",
        "-hls_time",
        SEGMENT_SECONDS,
        "-hls_playlist_type",
        "vod",
        "-hls_flags",
        "single_file",
        "-hls_segment_filename",
        path(&video_only)?,
        path(&video_only_playlist)?,
    ])?;

    let first_audio = work.join("counter-a1.m3u8");
    let first_audio_ts = assets.join("counter-a1.ts");
    let first_tone =
        format!("sine=frequency=330:beep_factor=4:sample_rate=48000:duration={SECONDS}");
    audio_clip(&first_tone, &first_audio_ts, &first_audio)?;

    let second_audio = work.join("counter-a2.m3u8");
    let second_audio_ts = assets.join("counter-a2.ts");
    let second_tone =
        format!("sine=frequency=660:beep_factor=4:sample_rate=48000:duration={SECONDS}");
    audio_clip(&second_tone, &second_audio_ts, &second_audio)?;

    ffmpeg(&[
        "-ss",
        "7",
        "-i",
        path(&mp4)?,
        "-frames:v",
        "1",
        "-q:v",
        "6",
        path(&assets.join("counter.jpg"))?,
    ])?;
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=0x808080:size=64x64",
        "-frames:v",
        "1",
        path(&assets.join("icon.png"))?,
    ])?;

    let index = index(&fs::read_to_string(&playlist)?, &mp4, &ts)?;
    let text = serde_json::to_string_pretty(&index)? + "\n";
    fs::write(assets.join("counter.json"), text)?;

    let audio = [
        Audio {
            default: true,
            language: "en",
            name: "English",
            playlist: &first_audio,
        },
        Audio {
            default: false,
            language: "tr",
            name: "Turkish",
            playlist: &second_audio,
        },
    ];
    let index = multi_index(
        &fs::read_to_string(&video_only_playlist)?,
        &video_only,
        &audio,
    )?;
    let text = serde_json::to_string_pretty(&index)? + "\n";
    fs::write(assets.join("counter-video.json"), text)?;
    Ok(())
}

fn index(playlist: &str, mp4: &Path, ts: &Path) -> Result<Value, Box<dyn Error>> {
    let segments = ranges(playlist)?;
    let probe = ffprobe(&["-show_format", "-show_streams", path(mp4)?])?;
    let number = |value: &Value| value.as_str().and_then(|text| text.parse::<u64>().ok());
    Ok(json!({
        "seconds": SECONDS,
        "bit_rate": number(&probe["format"]["bit_rate"]).ok_or("no bit rate")?,
        "video_bit_rate": number(&probe["streams"][0]["bit_rate"]).ok_or("no video bit rate")?,
        "audio_bit_rate": number(&probe["streams"][1]["bit_rate"]).ok_or("no audio bit rate")?,
        "segments": segment_json(&segments),
        "keyframes": keyframes(&segments, ts)?,
    }))
}

fn multi_index(
    video_playlist: &str,
    video_ts: &Path,
    audio: &[Audio<'_>],
) -> Result<Value, Box<dyn Error>> {
    let segments = ranges(video_playlist)?;
    let audio = audio
        .iter()
        .map(|track| -> Result<Value, Box<dyn Error>> {
            let segments = ranges(&fs::read_to_string(track.playlist)?)?;
            Ok(json!({
                "default": track.default,
                "language": track.language,
                "name": track.name,
                "segments": segment_json(&segments),
            }))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(json!({
        "segments": segment_json(&segments),
        "keyframes": keyframes(&segments, video_ts)?,
        "audio": audio,
    }))
}

fn keyframes(segments: &[Span], ts: &Path) -> Result<Vec<Value>, Box<dyn Error>> {
    let packets = ffprobe(&["-show_packets", path(ts)?])?;
    let mut starts = Vec::new();
    let mut positions = Vec::new();
    for packet in packets["packets"].as_array().ok_or("no packets")? {
        let Some(position) = packet["pos"]
            .as_str()
            .and_then(|text| text.parse::<u64>().ok())
        else {
            continue;
        };
        starts.push(position);
        let is_key = packet["flags"]
            .as_str()
            .is_some_and(|flags| flags.starts_with('K'));
        if packet["codec_type"] == "video" && is_key {
            positions.push(position);
        }
    }
    starts.sort_unstable();
    let mut frames = Vec::new();
    for position in positions {
        let (number, (_, offset, length)) = segments
            .iter()
            .enumerate()
            .find(|(_, (_, offset, length))| (*offset..offset + length).contains(&position))
            .ok_or("keyframe outside the segments")?;
        let end = starts
            .iter()
            .copied()
            .find(|start| *start > position)
            .unwrap_or(offset + length)
            .min(offset + length);
        frames.push(json!({
            "segment": number,
            "seconds": KEYFRAME_SECONDS,
            "offset": position - offset,
            "length": end - position,
        }));
    }
    Ok(frames)
}

fn audio_clip(tone: &str, ts: &Path, playlist: &Path) -> Result<(), Box<dyn Error>> {
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        tone,
        "-map_metadata",
        "-1",
        "-c:a",
        "aac",
        "-b:a",
        "32k",
        "-ac",
        "2",
        "-fflags",
        "+bitexact",
        "-flags:a",
        "+bitexact",
        "-f",
        "hls",
        "-hls_time",
        AUDIO_SEGMENT_SECONDS,
        "-hls_playlist_type",
        "vod",
        "-hls_flags",
        "single_file",
        "-hls_segment_filename",
        path(ts)?,
        path(playlist)?,
    ])
}

fn ranges(playlist: &str) -> Result<Vec<Span>, Box<dyn Error>> {
    let mut segments = Vec::new();
    let mut seconds = None;
    for line in playlist.lines() {
        if let Some(value) = line.strip_prefix("#EXTINF:") {
            seconds = Some(value.trim_end_matches(',').parse::<f64>()?);
        } else if let Some(value) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            let (length, offset) = value.split_once('@').ok_or("byte range without offset")?;
            let seconds = seconds.take().ok_or("byte range without duration")?;
            segments.push((seconds, offset.parse::<u64>()?, length.parse::<u64>()?));
        }
    }
    if segments.is_empty() {
        return Err("ffmpeg made no segments".into());
    }
    Ok(segments)
}

fn segment_json(segments: &[Span]) -> Vec<Value> {
    segments
        .iter()
        .map(|(seconds, offset, length)| {
            json!({
                "seconds": seconds, "offset": offset, "length": length,
            })
        })
        .collect()
}

fn path(path: &Path) -> Result<&str, Box<dyn Error>> {
    path.to_str().ok_or_else(|| "path is not UTF-8".into())
}

fn ffmpeg(args: &[&str]) -> Result<(), Box<dyn Error>> {
    let status = child("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(args)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("ffmpeg failed: {status}").into())
    }
}

fn ffprobe(args: &[&str]) -> Result<Value, Box<dyn Error>> {
    let output = child("ffprobe")
        .args(["-v", "error", "-of", "json"])
        .args(args)
        .output()?;
    if !output.status.success() {
        return Err(format!("ffprobe failed: {}", output.status).into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}
