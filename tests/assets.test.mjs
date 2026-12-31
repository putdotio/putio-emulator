import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'

const asset = name => readFileSync(new URL(`../assets/${name}`, import.meta.url))
const clip = JSON.parse(asset('counter.json'))
const multi = JSON.parse(asset('counter-video.json'))

function checkStream(file, index) {
  const bytes = asset(file)
  let duration = 0
  let end = 0
  assert.equal(index.segments.length, clip.segments.length)
  for (const { offset, length, seconds } of index.segments) {
    assert.equal(offset, end)
    assert.equal(bytes[offset], 0x47)
    assert.ok(length > 0 && seconds > 0)
    assert.equal(length % 188, 0)
    end += length
    duration += seconds
  }
  assert.equal(end, bytes.length)
  assert.ok(Math.abs(duration - clip.seconds) < 0.1)
  return bytes
}

for (const [file, index] of [['counter.ts', clip], ['counter-video.ts', multi]]) {
  test(`${file}: each keyframe points to whole packets within one segment`, () => {
    const bytes = checkStream(file, index)
    assert.ok(index.keyframes.length)
    for (const frame of index.keyframes) {
      const segment = index.segments[frame.segment]
      assert.ok(frame.offset >= 0 && frame.length > 0 && frame.offset + frame.length <= segment.length)
      assert.equal(frame.length % 188, 0)
      assert.equal(bytes[segment.offset + frame.offset], 0x47)
    }
  })
}

test('both audio tracks cover the clip and have different first segments', () => {
  assert.equal(multi.audio.length, 2)
  assert.equal(multi.audio.filter(track => track.default).length, 1)
  const [first, second] = multi.audio.map((track, i) =>
    checkStream(`counter-a${i + 1}.ts`, track).subarray(0, track.segments[0].length))
  assert.ok(!first.equals(second))
})
