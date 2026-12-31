import assert from 'node:assert/strict'
import { test } from 'node:test'
import { start, VIDEO } from './harness.mjs'

test('folder names use context-sensitive lowercase for duplicates and natural order', async t => {
  const w = await start(t)
  const make = (name, parent_id) => w.post('/v2/files/create-folder', { name, parent_id })
  const parent = (await make('Examples', 0)).json.file.id
  for (const name of ['İzmir', 'izmir', 'Été 10', 'été 2', 'ΟΣ', 'οσ', 'ΟΣΑ', '中文 11', '中文 9']) {
    assert.equal((await make(name, parent)).status, 200, name)
  }
  assert.notEqual((await make('ος', parent)).status, 200)
  const list = await w.get(`/v2/files/list?parent_id=${parent}&sort_by=NAME_ASC`)
  assert.deepEqual(list.json.files.map(f => f.name),
    ['izmir', 'İzmir', 'été 2', 'Été 10', 'ΟΣ', 'οσ', 'ΟΣΑ', '中文 9', '中文 11'])
})

test('transfer list and details agree before and after fractional deadlines', async t => {
  const w = await start(t)
  const at = time => w.at(`2030-01-01T10:00:${time}Z`)
  await at('00.750000')
  const added = await w.post('/v2/transfers/add', { url: 'https://example.com/Tide.mkv', save_parent_id: 102 })
  const id = added.json.transfer.id
  for (const [time, status, percent, completion] of [
    ['02.749999', 'IN_QUEUE', 0, 0],
    ['02.850000', 'DOWNLOADING', 1, 0],
    ['12.749999', 'DOWNLOADING', 99, 0],
    ['12.750000', 'COMPLETING', 100, 0],
    ['12.770000', 'COMPLETING', 100, 1],
    ['14.749999', 'COMPLETING', 100, 99],
    ['14.750000', 'COMPLETED', 100, 100],
  ]) {
    await at(time)
    const { transfer } = (await w.get(`/v2/transfers/${id}`)).json
    assert.deepEqual([transfer.status, transfer.percent_done, transfer.completion_percent], [status, percent, completion], time)
    const { transfers } = (await w.get('/v2/transfers/list')).json
    assert.deepEqual(transfers.find(row => row.id === id), transfer)
  }
})

test('conversion progress and settlement use elapsed time across second boundaries', async t => {
  const w = await start(t)
  await w.at('2030-01-01T09:00:00Z')
  const added = await w.post('/v2/transfers/add', { url: 'https://example.com/Tide.mkv', save_parent_id: 102 })
  const at = time => w.at(`2030-01-01T10:00:${time}Z`)
  await at('00.750000')
  const { transfer } = (await w.get(`/v2/transfers/${added.json.transfer.id}`)).json
  const path = `/v2/files/${transfer.file_id}/mp4`
  assert.equal((await w.post(path, {})).json.mp4.status, 'IN_QUEUE')
  for (const [time, status, percent] of [
    ['02.749999', 'IN_QUEUE', undefined],
    ['02.750000', 'CONVERTING', 0],
    ['02.849999', 'CONVERTING', 0],
    ['02.850000', 'CONVERTING', 1],
    ['12.749999', 'CONVERTING', 99],
    ['12.750000', 'COMPLETED', 100],
    ['00.000000', 'COMPLETED', 100],
  ]) {
    await at(time)
    const { mp4 } = (await w.get(path)).json
    assert.deepEqual([mp4.status, mp4.percent_done], [status, percent], time)
    const { mp4s } = (await w.get('/v2/mp4/queue')).json
    if (status === 'COMPLETED') assert.deepEqual(mp4s, [])
    else assert.deepEqual([mp4s[0].status, mp4s[0].percent_done], [status, percent], time)
  }
})

test('video duration stays a decimal in both metadata objects', async t => {
  const w = await start(t)
  const reply = await w.get(`/v2/files/${VIDEO}?video_metadata=1&media_info=1`)
  assert.equal(reply.status, 200)
  const durations = []
  JSON.parse(reply.bytes.toString(), (key, value, context) => {
    if (key === 'duration') durations.push(context.source)
    return value
  })
  assert.deepEqual(durations, ['60.0', '60.0'])
})

test('newest first uses microseconds, with alphabetical order for exact ties', async t => {
  const w = await start(t)
  for (const [name, fraction] of [['Alpha', '000001'], ['Zulu', '000002'], ['Tide', '000002']]) {
    await w.at(`2030-01-01T12:00:00.${fraction}Z`)
    const created = await w.post('/v2/files/create-folder', { name, parent_id: 0 })
    assert.equal(created.status, 200)
    assert.equal(created.json.file.created_at, `2030-01-01T12:00:00.${fraction}`)
  }
  const list = await w.get('/v2/files/list?parent_id=0&sort_by=DATE_DESC')
  assert.deepEqual(list.json.files.slice(0, 3).map(f => f.name), ['Tide', 'Zulu', 'Alpha'])
})
