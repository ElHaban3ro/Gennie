import { createPublicKey, randomBytes, timingSafeEqual, verify } from 'node:crypto'
import { createServer } from 'node:http'
import { readFile } from 'node:fs/promises'
import { pathToFileURL } from 'node:url'

const telegramKey = createPublicKey({
  key: Buffer.from('302a300506032b6570032100e7bf03a2fa4602af4580703d88dda5bb59f32ed8b02a56c187fe7d34caed242d', 'hex'),
  type: 'spki',
  format: 'der',
})

function telegramProof(raw, { bot, user }, key, now) {
  if (typeof raw !== 'string' || raw.length > 16384) return false
  const fields = new URLSearchParams(raw)
  if (new Set(fields.keys()).size !== [...fields].length) return false
  const signature = fields.get('signature')
  const age = now / 1000 - Number(fields.get('auth_date'))
  if (!signature || !Number.isFinite(age) || age < -30 || age > 360) return false
  fields.delete('hash')
  fields.delete('signature')
  fields.sort()
  const signed = bot + ':WebAppData\n' + [...fields].map(([name, value]) => name + '=' + value).join('\n')
  try {
    const proof = Buffer.from(signature, 'base64url')
    if (verify(null, Buffer.from(signed), key, proof)) {
      const verifiedUser = JSON.parse(fields.get('user')).id
      if (!Number.isSafeInteger(verifiedUser) || verifiedUser <= 0 || (user && user !== verifiedUser)) return false
      return { id: proof.toString('hex'), user: verifiedUser, expires: (Number(fields.get('auth_date')) + 360) * 1000 }

    }
    return false
  } catch {
    return false
  }
}

const validSdp = (sdp) => typeof sdp === 'string' && Buffer.byteLength(sdp) <= 131072 &&
  sdp.startsWith('v=0') && /^m=audio /m.test(sdp)

export async function createRelay(secret, key = telegramKey) {
  if (!/^[A-Za-z0-9_-]{32,128}$/.test(secret ?? '')) throw new Error('Configura GENNIE_TELEGRAM_LIVE_SECRET')
  const hostAuth = Buffer.from('Bearer ' + secret)
  const pages = new Map(await Promise.all([
    ['/', 'index.html', 'text/html; charset=utf-8'],
    ['/voice.mjs', 'voice.mjs', 'text/javascript; charset=utf-8'],
    ['/voice.css', 'voice.css', 'text/css; charset=utf-8'],
    ['/gennie.png', 'gennie.png', 'image/png'],
  ].map(async ([path, file, type]) => [path, { bytes: await readFile(new URL(file, import.meta.url)), type }])))
  const sessions = new Map()
  const usedProofs = new Map()
  const menuHosts = new Map()

  function consume(proof) {
    if (usedProofs.has(proof.id) || usedProofs.size >= 4096) return false
    usedProofs.set(proof.id, proof.expires)
    return true
  }

  function startOffer(session, sdp, now) {
    session.offer = sdp
    session.peerToken = randomBytes(24).toString('hex')
    session.peerSeen = now
  }

  function state(session, now) {
    if (session.closed) return 'closed'
    if (now > session.expires || now - session.hostSeen > (session.connected ? 15000 : 50000)) return 'expired'
    if (session.peerSeen && now - session.peerSeen > 12000) return 'expired'
    return 'open'
  }

  const server = createServer({ requestTimeout: 8000, headersTimeout: 5000 }, async (req, res) => {
    res.setHeader('Cache-Control', 'no-store')
    res.setHeader('Referrer-Policy', 'no-referrer')
    res.setHeader('X-Content-Type-Options', 'nosniff')
    res.setHeader('Content-Security-Policy', "default-src 'none'; script-src 'self' https://telegram.org; style-src 'self'; img-src 'self'; connect-src 'self'; media-src 'self' blob:; base-uri 'none'; form-action 'none'")
    const send = (code, data) => {
      res.writeHead(code, { 'Content-Type': 'application/json' })
      res.end(JSON.stringify(data))
    }
    const path = req.url.split('?')[0]
    const page = pages.get(path)
    if (req.method === 'GET' && page) {
      res.writeHead(200, { 'Content-Type': page.type })
      res.end(page.bytes)
      return
    }
    const host = path === '/api/host'
    if (req.method !== 'POST' || (!host && path !== '/api/peer')) return send(404, {})
    if (host) {
      const auth = Buffer.from(req.headers.authorization ?? '')
      if (auth.length !== hostAuth.length || !timingSafeEqual(auth, hostAuth)) return send(401, {})
    }
    if (req.headers['content-type'] !== 'application/json') return send(415, {})
    let body
    try {
      const chunks = []
      let length = 0
      for await (const chunk of req.iterator({ destroyOnReturn: false })) {
        length += chunk.length
        if (length > 285000) {
          res.setHeader('Connection', 'close')
          return send(413, {})
        }
        chunks.push(chunk)
      }
      body = JSON.parse(Buffer.concat(chunks))
      if (!body || typeof body !== 'object') return send(400, {})
    } catch {
      if (!res.destroyed) send(400, {})
      return
    }
    const now = Date.now()
    const { id, action, sdp } = body
    if (host && action === 'menu') {
      if (!Number.isSafeInteger(body.bot) || body.bot <= 0) return send(400, {})
      if (!menuHosts.has(body.bot) && menuHosts.size >= 16) return send(503, {})
      menuHosts.set(body.bot, now)
      for (const [id, candidate] of sessions) {
        if (candidate.bot === body.bot && candidate.proof && state(candidate, now) === 'open') {
          const initData = candidate.proof
          delete candidate.proof
          candidate.hostSeen = now
          return send(200, { id, offer: candidate.offer, initData })
        }
      }
      return send(200, {})
    }
    if (!host && action === 'menu-offer') {
      if (!validSdp(sdp)) return send(400, {})
      const activeBots = [...menuHosts.entries()].filter(([, seen]) => now - seen <= 20000)
      if (!activeBots.length || sessions.size >= 64) return send(503, {})
      if (typeof body.initData !== 'string' || body.initData.length > 16384) return send(403, {})
      const launch = new URLSearchParams(body.initData)
      const query = launch.get('query_id')
      const kind = launch.get('chat_type')
      if (!query || query.length > 512 || (kind && !['private', 'sender'].includes(kind))) return send(403, {})
      for (const [bot] of activeBots) {
        const proof = telegramProof(body.initData, { bot }, key, now)
        if (!proof) continue
        if (Array.from(sessions.values()).some((call) =>
          call.bot === bot && call.user === proof.user && call.peerToken && state(call, now) === 'open'
        )) return send(409, {})
        if (!consume(proof)) return send(403, {})
        const id = randomBytes(24).toString('hex')
        const candidate = {
          bot, user: proof.user, proof: body.initData, hostSeen: now, expires: now + 45000,
        }
        startOffer(candidate, sdp, now)
        sessions.set(id, candidate)
        return send(200, { id, peerToken: candidate.peerToken })
      }
      return send(403, {})
    }
    if (host && action === 'create') {
      if (![body.bot, body.user].every((value) => Number.isSafeInteger(value) && value > 0)) return send(400, {})
      if (sessions.size >= 64) return send(503, {})
      const newId = randomBytes(24).toString('hex')
      sessions.set(newId, { bot: body.bot, user: body.user, expires: now + 180000, hostSeen: now })
      return send(200, { id: newId })
    }
    const session = sessions.get(id)
    if (!session) return send(404, {})
    if (!host && session.peerToken !== body.peerToken) return send(401, {})
    if (!host && action !== 'offer' && !session.peerToken) return send(401, {})
    const status = state(session, now)
    if (status !== 'open') return send(200, { closed: true, failed: status === 'expired' || session.failed, denied: session.denied || undefined })
    if (host) {
      session.hostSeen = now
      switch (action) {
        case 'poll': return send(200, { offer: session.offer, connected: session.connected === true })
        case 'answer':
          if (!session.offer || session.answer || !validSdp(sdp)) return send(409, {})
          session.answer = sdp
          session.expires = now + 15 * 60000
          return send(200, {})
        case 'end':
          session.denied = body.denied === true
          close(session, now, body.failed === true)
          return send(200, {})
        default: return send(400, {})
      }
    }
    switch (action) {
      case 'offer': {
        if (session.offer || !validSdp(sdp)) return send(403, {})
        const proof = telegramProof(body.initData, session, key, now)
        if (!proof || !consume(proof)) return send(403, {})
        startOffer(session, sdp, now)
        session.expires = now + 15 * 60000
        return send(200, { peerToken: session.peerToken })
      }
      case 'poll':
        session.peerSeen = now
        if (body.connected === true && session.answer) session.connected = true
        return send(200, { answer: session.answer })
      case 'end':
        close(session, now, false)
        return send(200, {})
      default: return send(400, {})
    }
  })

  function close(session, now, failed) {
    session.closed = true
    session.failed = failed
    session.expires = now
    delete session.proof
    delete session.offer
    delete session.answer
  }

  const cleanup = setInterval(() => {
    const now = Date.now()
    for (const [bot, seen] of menuHosts) {
      if (now - seen > 20000) menuHosts.delete(bot)
    }
    for (const [proof, expires] of usedProofs) {
      if (expires < now) usedProofs.delete(proof)
    }
    for (const [id, session] of sessions) {
      if (state(session, now) === 'expired') close(session, now, true)
      if (session.closed && now - session.expires > 12000) sessions.delete(id)
    }
  }, 2000)
  cleanup.unref()
  server.once('close', () => clearInterval(cleanup))
  return server
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const port = Number(process.env.PORT ?? 8787)
  const server = await createRelay(process.env.GENNIE_TELEGRAM_LIVE_SECRET)
  server.listen(port, '127.0.0.1', () => process.stdout.write('Señalización GPT Live en localhost, puerto ' + port + '\n'))
}
