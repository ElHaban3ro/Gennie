import assert from 'node:assert/strict'
import { generateKeyPairSync, sign } from 'node:crypto'
import { once } from 'node:events'
import { test } from 'node:test'
import { createRelay } from './server.mjs'

test('solo el usuario de Telegram autorizado conecta, intercambia SDP y finaliza', async () => {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519')
  const secret = 'fixture_secret_only_for_this_test_123'
  const relay = await createRelay(secret, publicKey)
  relay.listen(0, '127.0.0.1')
  await once(relay, 'listening')
  try {
    const root = 'http://127.0.0.1:' + relay.address().port
    const app = await fetch(root + '/?session=fixture')
    assert.equal(app.status, 200)
    const html = await app.text()
    assert.match(html, /<title>Llamada de voz · Gennie<\/title>/)
    assert.doesNotMatch(html, /GPT Live|el audio del micrófono se envía/)
    const icon = await fetch(root + '/gennie.png')
    assert.equal(icon.status, 200)
    assert.equal(icon.headers.get('content-type'), 'image/png')
    const post = async (side, body, token) => {
      const headers = { 'Content-Type': 'application/json' }
      if (token) headers.Authorization = 'Bearer ' + token
      const response = await fetch(root + '/api/' + side, { method: 'POST', headers, body: JSON.stringify(body) })
      return [response.status, await response.json()]
    }
    const sdp = 'v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n'
    const create = { action: 'create', bot: 123, user: 456 }
    assert.equal((await post('host', create))[0], 401)
    const [created, { id }] = await post('host', create, secret)
    assert.equal(created, 200)
    const host = (action, data) => post('host', { id, action, ...data }, secret)
    const peer = (action, data) => post('peer', { id, action, ...data })
    const signed = (user, age = 0, bot = 123) => {
      const fields = new URLSearchParams({
        auth_date: String(Math.floor(Date.now() / 1000) - age),
        user: JSON.stringify({ id: user }),
      })
      const data = bot + ':WebAppData\n' + [...fields].map(([k, v]) => k + '=' + v).join('\n')
      fields.set('signature', sign(null, Buffer.from(data), privateKey).toString('base64url'))
      fields.set('hash', 'unused')
      return fields.toString()
    }
    assert.deepEqual(await host('poll'), [200, { connected: false }])
    assert.equal((await peer('offer', { sdp }))[0], 403)
    assert.equal((await peer('offer', { sdp, initData: signed(777) }))[0], 403)
    assert.equal((await peer('offer', { sdp, initData: signed(456, 450) }))[0], 403)
    assert.equal((await peer('offer', { sdp, initData: signed(456, 0, 321) }))[0], 403)
    const proof = signed(456)
    const [offered, { peerToken }] = await peer('offer', { sdp, initData: proof })
    assert.equal(offered, 200)
    assert.equal((await peer('offer', { sdp, initData: signed(456) }))[0], 401)
    assert.equal((await peer('poll', {}))[0], 401)
    const [, { id: another }] = await post('host', create, secret)
    assert.equal((await post('peer', { id: another, action: 'offer', sdp, initData: proof }))[0], 403)
    assert.deepEqual(await host('poll'), [200, { offer: sdp, connected: false }])
    assert.equal((await host('answer', { sdp }))[0], 200)
    assert.deepEqual(await peer('poll', { peerToken, connected: true }), [200, { answer: sdp }])
    assert.deepEqual(await host('poll'), [200, { offer: sdp, connected: true }])
    assert.equal((await peer('end', { peerToken }))[0], 200)
    assert.deepEqual(await host('poll'), [200, { closed: true, failed: false }])
  } finally {
    relay.close()
    await once(relay, 'close')
  }
})

test('el menú acepta solo una identidad firmada y espera la decisión del Mac', async () => {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519')
  const secret = 'fixture_menu_only_for_this_test_123'
  const relay = await createRelay(secret, publicKey)
  relay.listen(0, '127.0.0.1')
  await once(relay, 'listening')
  try {
    const origin = 'http://127.0.0.1:' + relay.address().port
    const request = async (side, body, authenticated = false) => {
      const headers = { 'Content-Type': 'application/json' }
      if (authenticated) headers.Authorization = 'Bearer ' + secret
      const response = await fetch(origin + '/api/' + side, {
        method: 'POST', headers, body: JSON.stringify(body),
      })
      return [response.status, await response.json()]
    }
    const host = (action, args) => request('host', { action, ...args }, true)
    const peer = (action, args) => request('peer', { action, ...args })
    const signed = (bot, query, chat) => {
      const fields = new URLSearchParams({ auth_date: String(Math.floor(Date.now() / 1000)), user: '{"id":456}' })
      if (query) fields.set('query_id', query)
      if (chat) fields.set('chat_type', chat)
      fields.sort()
      const text = `${bot}:WebAppData\n` + [...fields].map(([k, v]) => k + '=' + v).join('\n')
      fields.set('signature', sign(null, Buffer.from(text), privateKey).toString('base64url'))
      return fields.toString()
    }
    const sdp = 'v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n'
    const initData = signed(123, 'first-launch')
    assert.equal((await request('host', { action: 'menu', bot: 123 }))[0], 401)
    assert.equal((await peer('menu-offer', { sdp, initData }))[0], 503)
    assert.deepEqual(await host('menu', { bot: 123 }), [200, {}])
    assert.equal((await peer('menu-offer', { sdp }))[0], 403)
    assert.equal((await peer('menu-offer', { sdp, initData: signed(321, 'wrong-bot') }))[0], 403)
    assert.equal((await peer('menu-offer', { sdp, initData: signed(123) }))[0], 403)
    assert.equal((await peer('menu-offer', { sdp, initData: signed(123, 'group', 'group') }))[0], 403)
    const [offered, { id, peerToken }] = await peer('menu-offer', { sdp, initData })
    assert.equal(offered, 200)
    assert.deepEqual(await peer('poll', { id, peerToken }), [200, {}])
    assert.deepEqual(await host('menu', { bot: 321 }), [200, {}])
    assert.deepEqual(await host('menu', { bot: 123 }), [200, { id, offer: sdp, initData }])
    assert.deepEqual(await host('menu', { bot: 123 }), [200, {}])
    assert.equal((await host('end', { id, denied: true }))[0], 200)
    assert.deepEqual(await peer('poll', { id, peerToken }), [200, { closed: true, failed: false, denied: true }])
    assert.equal((await peer('menu-offer', { sdp, initData }))[0], 403)

    const [, accepted] = await peer('menu-offer', { sdp, initData: signed(123, 'second-launch') })
    assert.equal((await host('menu', { bot: 123 }))[1].id, accepted.id)
    assert.equal((await host('answer', { id: accepted.id, sdp }))[0], 200)
    assert.deepEqual(await peer('poll', accepted), [200, { answer: sdp }])
    assert.equal((await peer('end', accepted))[0], 200)
    assert.deepEqual(await host('poll', { id: accepted.id }), [200, { closed: true, failed: false }])
  } finally {
    relay.close()
    await once(relay, 'close')
  }
})
