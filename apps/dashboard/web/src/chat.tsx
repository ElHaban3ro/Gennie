import { ArrowUp, ChevronRight, MessageSquareText, Plus, Reply, Search, Square, X } from "lucide-react"
import { useEffect, useLayoutEffect, useRef, useState } from "react"
import Markdown from "react-markdown"
import { Alert, AlertDescription } from "@/components/ui/alert"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { Input } from "@/components/ui/input"
import { Textarea } from "@/components/ui/textarea"
import { ConfirmAction } from "./confirm-action"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Label } from "@/components/ui/label"
import { date, Empty, Status } from "./overview"
import { type Cursor, type History, type Message, type DashboardAction, type Snapshot, request } from "./bridge"

type Draft = { text: string; quote: Message | null }
type Awaiting = { key: string; text: string; sequence: number }
const blank: Draft = { text: "", quote: null }

export function Chat({ snapshot, visible, busy, onAction, onSelect, onNew }: {
  snapshot: Snapshot; visible: boolean; busy: boolean
  onAction: (command: DashboardAction) => Promise<Snapshot | null>
  onSelect: (id: string) => void; onNew: () => void
}) {
  const [filter, setFilter] = useState("")
  const [confirmLive, setConfirmLive] = useState(false)
  const [rename, setRename] = useState<{ id: string; title: string } | null>(null)
  const [drafts, setDrafts] = useState<Record<string, Draft>>({})
  const [awaiting, setAwaiting] = useState<Awaiting | null>(null)
  const [latest, setLatest] = useState<History | null>(null)
  const [older, setOlder] = useState<History | null>(null)
  const [reading, setReading] = useState(false)
  const [readerError, setReaderError] = useState("")
  const [stopping, setStopping] = useState(false)
  const [historyAttempt, setHistoryAttempt] = useState(0)
  const viewport = useRef<HTMLDivElement>(null)
  const composer = useRef<HTMLTextAreaElement>(null)
  const stayAtBottom = useRef(true)
  const beforePrepend = useRef<number | null>(null)
  const chatEnabled = snapshot.chat_available
  const selected = snapshot.selected_id
  const active = selected === snapshot.active_id || (!snapshot.active_id && !selected)
  const conversation = snapshot.conversations.find(chat => chat.id === selected)
  const key = selected ?? "new"
  const draft = drafts[key] ?? blank
  const reply = active ? snapshot.reply : ""
  const edit = (next: Draft) => setDrafts(previous => ({ ...previous, [key]: next }))

  useEffect(() => {
    setOlder(null)
    setReading(false)
    stayAtBottom.current = true
    beforePrepend.current = null
  }, [selected])

  useEffect(() => {
    if (!visible) return
    if (!selected) {
      setLatest(null)
      setReaderError("")
      return
    }
    let relevant = true
    request<History>({ action: "history", before: null }).then(
      history => {
        if (relevant && history.selected === selected) {
          setLatest(history)
          setReaderError("")
        }
      },
      error => { if (relevant) setReaderError(String(error.message)) },
    )
    return () => { relevant = false }
  }, [selected, snapshot.history_revision, historyAttempt, visible])

  useEffect(() => {
    if (!awaiting) return
    if (snapshot.acknowledgement !== awaiting.sequence && snapshot.acknowledged_text === awaiting.text) {
      const { key, text } = awaiting
      setDrafts(previous => previous[key]?.text === text ? { ...previous, [key]: blank } : previous)
      setAwaiting(null)
    } else if (!snapshot.turn) {
      setAwaiting(null)
    }
  }, [awaiting, snapshot.acknowledgement, snapshot.acknowledged_text, snapshot.turn])

  useLayoutEffect(() => {
    const area = viewport.current
    if (!visible || !area) return
    if (beforePrepend.current !== null) {
      area.scrollTop += area.scrollHeight - beforePrepend.current
      beforePrepend.current = null
    } else if (stayAtBottom.current) {
      area.scrollTop = area.scrollHeight
    }
  }, [latest, older, reply, visible])

  const current = latest?.selected === selected ? latest : null
  const earlier = older?.selected === selected ? older : null
  const history = Array.from(new Map([...(earlier?.messages ?? []), ...(current?.messages ?? [])].map(message => [message.id, message])).values())
  const cursor = earlier ? earlier.before : current?.before

  async function loadOlder(before: Cursor) {
    setReading(true)
    setReaderError("")
    try {
      const history = await request<History>({ action: "history", before })
      if (history.selected !== selected) return
      beforePrepend.current = viewport.current?.scrollHeight ?? null
      setOlder({ ...history, messages: [...history.messages, ...(earlier?.messages ?? [])] })
    } catch (error) {
      setReaderError((error as Error).message)
    } finally {
      setReading(false)
    }
  }

  async function submit() {
    if (!active || snapshot.active_chat_deleted || busy || awaiting || snapshot.turn || snapshot.live_active || !draft.text.trim()) return
    const sequence = snapshot.acknowledgement
    const result = await onAction({ action: "send", text: draft.text, quote: draft.quote?.id ?? null, selected })
    if (result) {
      stayAtBottom.current = true
      setAwaiting({ key, text: draft.text, sequence })
    }
  }

  async function stop(turn: string) {
    setStopping(true)
    try {
      await request({ action: "stop", turn })
    } catch (error) {
      setReaderError((error as Error).message)
    } finally {
      setStopping(false)
    }
  }

  const filtered = snapshot.conversations.filter(chat => `${chat.title} ${chat.last_message ?? ""}`.toLocaleLowerCase().includes(filter.trim().toLocaleLowerCase()))
  return <div className="grid gap-4 lg:grid-cols-[230px_minmax(0,1fr)]">
    <Card className="surface h-fit">
      <div className="surface-header"><h2 className="section-title">Historial</h2>
        <Button variant="ghost" size="icon-sm" onClick={onNew} disabled={!chatEnabled || busy || !!snapshot.turn} aria-label="Nueva conversación"><Plus /></Button>
      </div>
      {!!snapshot.conversations.length && <div className="border-b p-3">
        <ConfirmAction label="Eliminar todos los chats" disabled={busy || snapshot.busy || snapshot.live_active}
          description="Se eliminará el historial local de las conversaciones de la lista, incluidas las de Telegram. El historial del proveedor se administra por separado."
          onConfirm={async () => {
            if (!await onAction({ action: "delete_all_chats", confirmed: true })) return false
            setDrafts({})
            setAwaiting(null)
            setLatest(null)
            setOlder(null)
            return true
          }} />
      </div>}
      <div className="relative border-b p-3">
        <Search size={14} className="subtle absolute top-5 left-5.5" />
        <Input aria-label="Filtrar conversaciones" className="h-8 pl-8 text-xs" placeholder="Filtrar chats…" value={filter} onChange={event => setFilter(event.target.value)} />
      </div>
      <div className="max-h-[55vh] overflow-y-auto p-1.5">
        {!filtered.length && <p className="subtle px-3 py-4 text-xs">{filter ? "Sin coincidencias" : "El historial está vacío."}</p>}
        {filtered.map(chat => <Button key={chat.id} variant={selected === chat.id ? "secondary" : "ghost"} aria-pressed={selected === chat.id}
          onClick={() => onSelect(chat.id)} disabled={busy || reading} className="h-auto min-h-10 w-full justify-start gap-2 px-2.5 text-left">
          <MessageSquareText className="subtle" />
          <span className="min-w-0 flex-1"><span className="block truncate">{chat.title || "Conversación"}</span>
            <span className="mono-data subtle block">{date(chat.updated_at, snapshot.timezone)}</span></span>
          {chat.id === snapshot.active_id && <span className="size-1.5 shrink-0 rounded-full bg-[#518363]" title="Activa" />}
          <ChevronRight className="subtle" />
        </Button>)}
      </div>
    </Card>

    <Card className="surface grid min-h-105 grid-rows-[auto_minmax(0,1fr)_auto] lg:h-[calc(100dvh-174px)]">
      <div className="surface-header">
        <h2 className="section-title min-w-0 truncate">{conversation?.title || "Conversación"}</h2>
        <div className="flex flex-wrap items-center justify-end gap-2">
          {(snapshot.live_available || snapshot.live_active) && <Button size="sm" variant="outline"
            disabled={busy || (!snapshot.live_active && (snapshot.busy || snapshot.active_chat_deleted))}
            onClick={() => {
              if (!snapshot.live_active && !snapshot.live_local) setConfirmLive(true)
              else void onAction({ action: "set_live", enabled: !snapshot.live_active })
            }}>
            {snapshot.live_active ? "Finalizar modo en vivo" : "Iniciar modo en vivo"}
          </Button>}
          {conversation && <>
            <Button size="sm" variant="outline" disabled={busy} onClick={() => setRename({ id: conversation.id, title: conversation.title })}>Renombrar</Button>
            <ConfirmAction key={conversation.id} label="Eliminar chat" disabled={busy || snapshot.busy || snapshot.live_active}
              description={`Se eliminará el historial local de «${conversation.title}».`}
              onConfirm={async () => !!await onAction({ action: "delete_chat", id: conversation.id })} />
          </>}
          {selected && <Status label={active ? "Activa" : "Historial"} tone={active ? "good" : "neutral"} />}
        </div>
      </div>
      <div ref={viewport} className="min-h-0 overflow-y-auto px-4 py-4" onScroll={event => {
        const area = event.currentTarget
        stayAtBottom.current = area.scrollHeight - area.scrollTop - area.clientHeight < 80
      }}>
        {readerError && <Alert variant="destructive" className="mb-3">
          <AlertDescription>{readerError}<Button variant="outline" size="sm" onClick={() => setHistoryAttempt(n => n + 1)}>Recargar historial</Button></AlertDescription>
        </Alert>}
        {cursor && <div className="mb-4 flex justify-center">
          <Button variant="outline" size="sm" disabled={reading} onClick={() => void loadOlder(cursor)}><ArrowUp /> {reading ? "Cargando…" : "Mensajes anteriores"}</Button>
        </div>}
        {!history.length && !reply && !readerError && <Empty icon={MessageSquareText}
          title={selected && !current ? "Cargando conversación…" : active && chatEnabled ? "¿En qué trabajamos?" : "Sin mensajes"}
          description={active && chatEnabled && (!selected || !!current) ? "Escribe un mensaje para empezar." : undefined} />}
        <div className="mx-auto grid max-w-180 gap-4">
          {history.map(message => <MessageRow key={message.id} message={message} snapshot={snapshot}
            onQuote={active ? () => { edit({ ...draft, quote: message }); composer.current?.focus() } : undefined} />)}
          {reply && <div className="message-content max-w-[88%] rounded-lg border bg-[#fafafa] p-3 leading-relaxed" aria-live="off"><SafeMarkdown text={reply} /></div>}
        </div>
      </div>
      <div className="border-t bg-[#fafafa] p-3">
        {snapshot.active_chat_deleted ? <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="subtle text-xs">Inicia un chat para abrir una sesión nueva.</span>
          <Button variant="outline" size="sm" disabled={busy || !chatEnabled || snapshot.busy} onClick={onNew}>Nueva conversación</Button>
        </div> : snapshot.live_active ? <p className="subtle text-xs">La sesión en vivo usa el audio de este equipo. Finalízala para volver al chat escrito.</p> : !active ? <div className="subtle flex items-center justify-between gap-2 text-xs">
          <span>Estás viendo el historial de una conversación anterior.</span>
          {snapshot.active_id && <Button variant="outline" size="sm" disabled={busy} onClick={() => onSelect(snapshot.active_id!)}>Volver al chat activo</Button>}
          {!snapshot.active_id && <Button variant="outline" size="sm" disabled={!chatEnabled || busy} onClick={onNew}>Nueva conversación</Button>}
        </div> : !chatEnabled ? <p className="subtle text-xs">El servicio de conversación está desactivado.</p> : <form className="grid gap-2" onSubmit={event => { event.preventDefault(); void submit() }}>
          {draft.quote && <div className="subtle flex items-center gap-2 rounded border bg-white px-2 py-1 text-xs">
            <Reply size={14} /><span className="min-w-0 flex-1 truncate">{draft.quote.text}</span>
            <Button variant="ghost" size="icon-xs" type="button" aria-label="Quitar cita" onClick={() => edit({ ...draft, quote: null })}><X /></Button>
          </div>}
          <Textarea ref={composer} value={draft.text} onChange={event => edit({ ...draft, text: event.target.value })}
            aria-label="Mensaje" placeholder="Escribe un mensaje…" className="min-h-16 max-h-36 resize-y bg-white"
            onKeyDown={event => {
              if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
                event.preventDefault()
                void submit()
              }
            }} />
          <div className="flex items-center justify-between gap-2">
            <span className="subtle text-xs">Mayús + Intro para una nueva línea</span>
            {snapshot.turn ? <Button type="button" variant="outline" size="sm" disabled={stopping || snapshot.turn.stopping} onClick={() => void stop(snapshot.turn!.id)}>
              <Square /> {snapshot.turn.stopping || stopping ? "Deteniendo…" : "Detener"}
            </Button> : <Button size="sm" type="submit" disabled={busy || !!awaiting || !draft.text.trim()}><ArrowUp /> Enviar</Button>}
          </div>
        </form>}
      </div>
    </Card>
    <Dialog open={confirmLive} onOpenChange={open => { if (!busy) setConfirmLive(open) }}>
      <DialogContent>
        <DialogHeader><DialogTitle>Iniciar Codex Live</DialogTitle>
          <DialogDescription>La sesión usa el micrófono del equipo y envía audio a OpenAI. Puede consumir cuota o generar cargos.</DialogDescription></DialogHeader>
        <DialogFooter>
          <Button variant="outline" disabled={busy} onClick={() => setConfirmLive(false)}>Cancelar</Button>
          <Button disabled={busy} onClick={async () => {
            if (await onAction({ action: "set_live", enabled: true })) setConfirmLive(false)
          }}>Iniciar voz</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
    <Dialog open={!!rename} onOpenChange={open => { if (!open && !busy) setRename(null) }}>
      {rename && <DialogContent>
        <DialogHeader><DialogTitle>Renombrar chat</DialogTitle><DialogDescription>Cambia el nombre en el historial local.</DialogDescription></DialogHeader>
        <form className="grid gap-3" onSubmit={async event => {
          event.preventDefault()
          if (await onAction({ action: "rename_chat", id: rename.id, title: rename.title })) setRename(null)
        }}>
          <Label htmlFor="chat-title">Nombre</Label>
          <Input id="chat-title" value={rename.title} maxLength={200} required onChange={event => setRename({ ...rename, title: event.target.value })} />
          <DialogFooter><Button disabled={busy || !rename.title.trim()}>Guardar</Button></DialogFooter>
        </form>
      </DialogContent>}
    </Dialog>
  </div>
}

function SafeMarkdown({ text }: { text: string }) {
  return <Markdown skipHtml disallowedElements={["img"]} components={{ a: ({ children }) => <span className="underline">{children}</span> }}>{text}</Markdown>
}

function MessageRow({ message, snapshot, onQuote }: { message: Message; snapshot: Snapshot; onQuote?: () => void }) {
  const user = message.speaker === "user"
  const label = user ? "Tú" : message.speaker === "system" ? "Sistema" : snapshot.assistant || "Gennie"
  return <div className={`grid gap-1.5 ${user ? "justify-items-end" : "justify-items-start"}`}>
    {message.starts_session && <div className="subtle mb-1 w-full border-b pb-2 text-center text-xs">Inicio de sesión</div>}
    <div className="flex items-center gap-2 text-xs"><span className="font-medium">{label}</span><span className="mono-data subtle">{date(message.created_at, snapshot.timezone)}</span>
      {onQuote && <Button variant="ghost" size="icon-xs" aria-label="Citar mensaje" onClick={onQuote}><Reply /></Button>}</div>
    <div className={`message-content min-w-0 max-w-[88%] rounded-lg border p-3 leading-relaxed break-words ${user ? "bg-[#eff5ff]" : "bg-[#fafafa]"}`}>
      {message.quote && <blockquote className="line-clamp-3">{message.quote.text}</blockquote>}
      {user ? <p className="whitespace-pre-wrap">{message.text}</p> : <SafeMarkdown text={message.text} />}
      {message.interruption && <div className="mt-2"><Status label={message.interruption === "cancelled" ? "Detenida" : "Interrumpida"} tone={message.interruption === "failed" ? "error" : "neutral"} /></div>}
      {!!message.tools.length && <div className="mt-2 flex flex-wrap gap-1">{message.tools.map(tool =>
        <Status key={tool.id} label={tool.name} tone={tool.outcome === "completed" ? "good" : tool.outcome === "failed" ? "error" : "neutral"} />,
      )}</div>}
    </div>
  </div>
}
