const telegram = window.Telegram?.WebApp
const page = new URL(location.href)
const id = page.searchParams.get('session')
const signaling = new URL(page.pathname === '/' ? 'api/peer' : 'peer', page)
const audio = document.getElementById('audio')
const start = document.getElementById('start')
const end = document.getElementById('end')
const mute = document.getElementById('mute')
const play = document.getElementById('play')
const status = document.getElementById('status')
const call = document.querySelector('.call')
const duration = document.getElementById('duration')
const back = document.getElementById('back')
const muteLabel = mute.querySelector('.button-label')
let current

function startRingback() {
  let context
  let timer
  let stopped = false

  const stop = () => {
    if (stopped) return
    stopped = true
    clearInterval(timer)
    if (context) void context.close().catch(() => {})
  }

  try {
    const AudioContext = window.AudioContext ?? window.webkitAudioContext
    if (!AudioContext) return stop
    context = new AudioContext()
    const pulse = () => {
      if (context.state !== 'running') return
      const now = context.currentTime
      const gain = context.createGain()
      gain.gain.setValueAtTime(0, now)
      gain.gain.linearRampToValueAtTime(0.065, now + 0.025)
      gain.gain.setValueAtTime(0.065, now + 0.75)
      gain.gain.linearRampToValueAtTime(0, now + 0.8)
      gain.connect(context.destination)
      for (const frequency of [440, 480]) {
        const oscillator = context.createOscillator()
        oscillator.frequency.value = frequency
        oscillator.connect(gain)
        oscillator.start(now)
        oscillator.stop(now + 0.8)
      }
    }
    // Reactiva Web Audio durante el gesto del usuario, antes de pedir el micrófono.
    void context.resume().then(() => {
      if (stopped) return
      pulse()
      timer = setInterval(pulse, 3000)
    }).catch(stop)
  } catch {
    stop()
  }
  return stop
}

async function post(body, keepalive = false) {
  const response = await fetch(signaling, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
    signal: AbortSignal.timeout(6500),
    keepalive,
  })
  if (response.status === 503) throw new Error('Gennie aún no está disponible. Abre Gennie y vuelve a abrir Live Mode.')
  if (response.status === 409) throw new Error('Ya hay una llamada en curso para esta cuenta.')
  if (!response.ok) throw new Error('Telegram no pudo validar esta sesión. Vuelve a abrir Live Mode desde el chat del bot.')
  return response.json()
}

function finish(session, message) {
  session.stopRingback()
  session.peer?.close()
  session.stream?.getTracks().forEach((track) => track.stop())
  if (session.token) {
    const peerToken = session.token
    session.token = undefined
    void post({ action: 'end', id: session.id, peerToken }, true).catch(() => {})
  }
  if (current !== session) return
  current = undefined
  audio.srcObject = null
  end.hidden = mute.hidden = play.hidden = duration.hidden = true
  call.dataset.state = 'ended'
  telegram?.disableClosingConfirmation()
  status.textContent = message
}

function gather(peer) {
  if (peer.iceGatheringState === 'complete') return Promise.resolve()
  return new Promise((resolve) => {
    const finish = () => {
      clearTimeout(timer)
      peer.removeEventListener('icegatheringstatechange', changed)
      resolve()
    }
    const changed = () => {
      if (peer.iceGatheringState === 'complete' || peer.signalingState === 'closed') finish()
    }
    const timer = setTimeout(finish, 7000)
    peer.addEventListener('icegatheringstatechange', changed)
  })
}

async function listen(session) {
  const { peer } = session
  let answered = false
  const deadline = Date.now() + 45000
  while (current === session) {
    const connected = peer.connectionState === 'connected'
    const reply = await post({ action: 'poll', id: session.id, peerToken: session.token, connected })
    if (current !== session) return
    if (reply.denied) throw new Error('Esta cuenta de Telegram necesita aprobación en Gennie.')
    if (reply.closed) throw new Error(reply.failed ? 'Se perdió la conexión con Gennie. Vuelve a abrir Live Mode desde el chat.' : 'La llamada terminó.')
    if (reply.answer && !answered) {
      await peer.setRemoteDescription({ type: 'answer', sdp: reply.answer })
      answered = true
    }
    if (connected) {
      session.stopRingback()
      if (call.dataset.state !== 'active') {
        call.dataset.state = 'active'
        status.textContent = 'En vivo'
        duration.hidden = mute.hidden = false
      }
      session.connectedAt ??= Date.now()
      const elapsed = Math.floor((Date.now() - session.connectedAt) / 1000)
      const clock = [Math.floor(elapsed / 60), elapsed % 60].map(part => String(part).padStart(2, '0')).join(':')
      duration.textContent = clock
      duration.dateTime = 'PT' + elapsed + 'S'
    } else if (Date.now() > deadline && peer.connectionState !== 'disconnected') {
      throw new Error('La llamada no conectó a tiempo. Vuelve a abrir Live Mode desde el chat.')
    }
    await new Promise((resolve) => setTimeout(resolve, 900))
  }
}

async function open(session) {
  try {
    session.stream = await navigator.mediaDevices.getUserMedia({
      audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    })
    if (current !== session) return finish(session, '')
    const peer = new RTCPeerConnection({ iceServers: [{ urls: 'stun:stun.l.google.com:19302' }] })
    session.peer = peer
    peer.ontrack = ({ track, streams }) => {
      if (current !== session) return
      audio.srcObject = streams[0] ?? new MediaStream([track])
      void audio.play().catch(() => { if (current === session) play.hidden = false })
    }
    peer.onconnectionstatechange = () => {
      if (current !== session) return
      if (peer.connectionState === 'connected') session.stopRingback()
      if (peer.connectionState === 'failed') finish(session, 'Se interrumpió el audio. Vuelve a abrir Live Mode desde el chat.')
      if (peer.connectionState === 'disconnected') {
        call.dataset.state = 'connecting'
        status.textContent = 'Reconectando…'
        setTimeout(() => {
          if (peer.connectionState === 'disconnected') finish(session, 'Se interrumpió el audio. Vuelve a abrir Live Mode desde el chat.')
        }, 8000)
      }
    }
    const [microphone] = session.stream.getAudioTracks()
    session.sender = peer.addTrack(microphone, session.stream)
    peer.createDataChannel('oai-events')
    await peer.setLocalDescription(await peer.createOffer())
    await gather(peer)
    if (current !== session) return
    const result = await post({ action: id ? 'offer' : 'menu-offer', id: id || undefined, sdp: peer.localDescription.sdp, initData: telegram.initData })
    session.id = id || result.id
    session.token = result.peerToken
    if (current !== session) return finish(session, '')
    if (!session.id || !session.token) throw new Error('La invitación expiró. Vuelve a abrir Live Mode desde el chat.')
    await listen(session)
  } catch (error) {
    const message = error.name === 'NotAllowedError' ? 'Telegram necesita permiso para usar el micrófono.' :
      error.name === 'NotFoundError' ? 'No se encontró un micrófono disponible.' :
      error.name === 'Error' ? error.message : 'No se pudo conectar el audio. Vuelve a abrir Live Mode desde el chat.'
    finish(session, message)
  }
}

start.addEventListener('click', () => {
  start.hidden = true
  end.hidden = false
  call.dataset.state = 'connecting'
  end.focus()
  status.textContent = 'Conectando…'
  telegram.enableClosingConfirmation()
  current = { stopRingback: startRingback() }
  void open(current)
})
end.addEventListener('click', () => {
  if (current) finish(current, 'Sesión finalizada. Vuelve a abrir Live Mode para empezar otra.')
})
mute.addEventListener('click', () => {
  const track = current?.sender?.track
  if (!track) return
  track.enabled = !track.enabled
  muteLabel.textContent = track.enabled ? 'Silenciar micrófono' : 'Reactivar micrófono'
  mute.setAttribute('aria-pressed', String(!track.enabled))
})
play.addEventListener('click', () => { void audio.play().then(() => { play.hidden = true }).catch(() => {}) })
window.addEventListener('pagehide', () => { if (current) finish(current, '') })
telegram?.onEvent('deactivated', () => { if (current) finish(current, 'Sesión finalizada al minimizar Telegram.') })
back.addEventListener('click', () => {
  if (current) finish(current, '')
  telegram?.close()
})
telegram?.ready()
if (telegram?.initData) back.hidden = false

if (!telegram?.initData) status.textContent = 'Abre Live Mode desde el chat de Gennie en Telegram.'
else if (!navigator.mediaDevices?.getUserMedia || !window.RTCPeerConnection) status.textContent = 'Esta versión de Telegram no ofrece acceso al micrófono y WebRTC.'
else {
  status.textContent = 'Llamada de voz'
  start.disabled = false
}
