// Regenerate the sample streams and their indexes together. No network inputs.
import { execFileSync } from 'node:child_process'
import { copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

const seconds = 60
const tone = hz => `sine=frequency=${hz}:beep_factor=4:sample_rate=48000:duration=${seconds}`
const work = mkdtempSync(join(tmpdir(), 'putilator-clips-'))
const options = { cwd: work, env: { PATH: process.env.PATH }, maxBuffer: 16 * 1024 * 1024 }
const encode = (...args) => execFileSync('ffmpeg', ['-v', 'error', '-y', ...args], options)
const probe = (...args) => JSON.parse(execFileSync('ffprobe', ['-v', 'error', '-of', 'json', ...args], options))
const audio = ['-c:a', 'aac', '-b:a', '32k', '-ac', '2', '-fflags', '+bitexact']
const number = value => {
  if (!/^\d+$/.test(value) || !Number.isSafeInteger(Number(value))) throw new Error(`Invalid number: ${value}`)
  return Number(value)
}

function segments(name, duration, ...input) {
  encode(...input, '-f', 'hls', '-hls_time', duration, '-hls_playlist_type', 'vod',
    '-hls_flags', 'single_file', '-hls_segment_filename', `${name}.ts`, `${name}.m3u8`)
  const spans = []
  let time
  for (const line of readFileSync(join(work, `${name}.m3u8`), 'utf8').split(/\r?\n/)) {
    if (line.startsWith('#EXTINF:')) time = Number(line.slice(8).replace(/,$/, ''))
    if (!line.startsWith('#EXT-X-BYTERANGE:')) continue
    const match = /^#EXT-X-BYTERANGE:(\d+)@(\d+)$/.exec(line)
    if (!match || !Number.isFinite(time) || time <= 0) throw new Error(`Invalid segment: ${line}`)
    spans.push({ length: number(match[1]), offset: number(match[2]), seconds: time })
    time = undefined
  }
  if (!spans.length) throw new Error(`No segments in ${name}`)
  return spans
}

function keyframes(name, spans) {
  const packets = probe('-show_packets', `${name}.ts`).packets.filter(p => /^\d+$/.test(p.pos))
  const starts = packets.map(p => number(p.pos)).sort((a, b) => a - b)
  return packets.filter(p => p.codec_type === 'video' && p.flags.startsWith('K')).map(p => {
    const start = number(p.pos)
    const segment = spans.findIndex(s => s.offset <= start && start < s.offset + s.length)
    if (segment < 0) throw new Error(`Keyframe outside ${name}`)
    const { offset, length } = spans[segment]
    const limit = offset + length
    const end = Math.min(limit, starts.find(n => n > start) ?? limit)
    return { length: end - start, offset: start - offset, seconds: 2, segment }
  })
}

try {
  encode('-bitexact', '-f', 'lavfi', '-i', `testsrc=size=640x360:rate=24:duration=${seconds}`,
    '-f', 'lavfi', '-i', tone(330), '-map_metadata', '-1', '-c:v', 'libx264', '-preset', 'veryslow',
    '-tune', 'animation', '-crf', '34', '-profile:v', 'high', '-level', '3.1', '-pix_fmt', 'yuv420p',
    '-g', '48', '-keyint_min', '48', '-sc_threshold', '0', ...audio, '-flags:v', '+bitexact',
    '-flags:a', '+bitexact', '-movflags', '+faststart', 'counter.mp4')
  const full = segments('counter', '10', '-i', 'counter.mp4', '-c', 'copy')
  const video = segments('counter-video', '10', '-i', 'counter.mp4', '-an', '-c', 'copy')
  encode('-ss', '7', '-i', 'counter.mp4', '-frames:v', '1', '-q:v', '6', 'counter.jpg')
  encode('-f', 'lavfi', '-i', 'color=c=0x808080:size=64x64', '-frames:v', '1', 'icon.png')
  const { streams, format } = probe('-show_format', '-show_streams', 'counter.mp4')
  const tracks = [['en', 'English', 330], ['tr', 'Turkish', 660]].map(([language, name, hz], i) => ({
    default: i === 0, language, name,
    segments: segments(`counter-a${i + 1}`, '10.005', '-f', 'lavfi', '-i', tone(hz),
      '-map_metadata', '-1', ...audio, '-flags:a', '+bitexact'),
  }))
  const index = (name, data) => writeFileSync(join(work, `${name}.json`), JSON.stringify(data, null, 2) + '\n')
  index('counter', { audio_bit_rate: number(streams[1].bit_rate), bit_rate: number(format.bit_rate),
    keyframes: keyframes('counter', full), seconds, segments: full, video_bit_rate: number(streams[0].bit_rate) })
  index('counter-video', { audio: tracks, keyframes: keyframes('counter-video', video), segments: video })
  for (const file of ['counter.mp4', 'counter.ts', 'counter-video.ts', 'counter-a1.ts', 'counter-a2.ts',
    'counter.json', 'counter-video.json', 'counter.jpg', 'icon.png']) {
    copyFileSync(join(work, file), new URL(`../assets/${file}`, import.meta.url))
  }
} finally {
  rmSync(work, { recursive: true, force: true })
}
