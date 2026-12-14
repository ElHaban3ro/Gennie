import { ArrowUp, ChevronDown, Ellipsis, MessageSquareText, Plus, RefreshCw, Reply, Search, Square, X } from "lucide-react"
import { Fragment, useEffect, useLayoutEffect, useRef, useState } from "react"
import Markdown from "react-markdown"
import { Alert, AlertDescription } from "@/components/ui/alert"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { Input } from "@/components/ui/input"
import { Textarea } from "@/components/ui/textarea"
import { ActionMenu, RowActions, type RowAction } from "./row-actions"
import { AssistantAvatar } from "./assistant-avatar"
import { date, Empty, Status } from "./overview"
import { type AssistantChat, type Conversation, type History, type Message, type DashboardAction, type Snapshot, request } from "./bridge"

type Draft = { text: string; quote: Message | null }
type Awaiting = { assistant: string; text: string; sequence: number }
const blank: Draft = { text: "", quote: null }

type ChatProps = {
  snapshot: Snapshot; assistant: AssistantChat | undefined; visible: boolean; busy: boolean
  onAction: (command: DashboardAction) => Promise<Snapshot | null>
  onSelect: (id: string) => void; onNew: () => void; conversationActions: (chat: Conversation) => RowAction[]
}

export function Chat({ snapshot, assistant, visible, busy, onAction, onSelect, onNew, conversationActions }: ChatProps) {
  const [expanded, setExpanded] = useState(false)
  const [filter, setFilter] = useState("")
  const [drafts, setDrafts] = useState<Record<string, Draft>>({})
  const [awaiting, setAwaiting] = useState<Awaiting | null>(null)
  const [historyReset, setHistoryReset] = useState(0)

  useEffect(() => {
    if (!awaiting) return
    if (snapshot.reply_assistant_id === awaiting.assistant && snapshot.acknowledgement !== awaiting.sequence &&
        snapshot.acknowledged_text === awaiting.text) {
      const { assistant, text } = awaiting
      setDrafts(previous => previous[assistant]?.text === text ? { ...previous, [assistant]: blank } : previous)
      setAwaiting(null)
    } else if (!snapshot.turn) {
      setAwaiting(null)
    }
  }, [awaiting, snapshot.reply_assistant_id, snapshot.acknowledgement, snapshot.acknowledged_text, snapshot.turn])

  const filtered = snapshot.assistant_chats.filter(item => item.name.toLocaleLowerCase().includes(filter.trim().toLocaleLowerCase()))
  const canStart = !!assistant?.enabled && snapshot.chat_available && !busy && !snapshot.busy
  async function send(draft: Draft) {
    if (!assistant || !canStart || assistant.active_chat_deleted || awaiting || !draft.text.trim()) return false
    const result = await onAction({ action: "send", assistant: assistant.id, text: draft.text, quote: draft.quote?.id ?? null, selected: assistant.active_id })
    if (!result) return false
    setAwaiting({ assistant: assistant.id, text: draft.text, sequence: snapshot.acknowledgement })
    return true
  }

  return <div className={`chat-layout ${assistant ? "with-assistant" : ""}`}>
    <Card className="surface assistant-panel" data-expanded={expanded || !assistant}>
      <div className="surface-header">
        <h2 className={`section-title ${assistant ? "hidden md:flex" : ""}`}>Asistentes</h2>
        {assistant && <Button variant="ghost" className="min-w-0 flex-1 justify-start px-1 md:hidden"
          aria-expanded={expanded} aria-controls="assistant-options" onClick={() => setExpanded(value => !value)}>
          <AssistantAvatar assistant={assistant} /><span className="truncate">{assistant.name}</span>
          <ChevronDown className={expanded ? "rotate-180" : ""} />
          {!assistant.enabled && <Status label="Desactivado" />}
        </Button>}
        {!!snapshot.conversations.length && <ActionMenu label="Acciones del historial" icon={Ellipsis} iconOnly align="end" actions={[{
          label: "Eliminar todo el historial", disabled: busy || snapshot.busy, confirm: {
            description: "Se eliminarán los mensajes locales de todos los asistentes, incluidos los de Telegram. El historial del proveedor se administra por separado.",
            run: async () => {
              if (!await onAction({ action: "delete_all_chats", confirmed: true })) return false
              setDrafts({})
              setAwaiting(null)
              setHistoryReset(value => value + 1)
              return true
            },
          },
        }]} />}
      </div>
      <div id="assistant-options" className="assistant-options">
        <div className="relative px-3 pb-3">
          <Search size={14} className="subtle absolute top-2.5 left-5.5" />
          <Input aria-label="Filtrar asistentes" className="h-8 pl-8 text-xs" placeholder="Filtrar asistentes…" value={filter} onChange={event => setFilter(event.target.value)} />
        </div>
        <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-2">
          {!filtered.length && <div className="subtle grid justify-items-center gap-2 py-4 text-xs">
            {filter ? <>Sin coincidencias<Button size="sm" variant="ghost" onClick={() => setFilter("")}>Limpiar filtro</Button></> : "Sin asistentes disponibles"}
          </div>}
          {filtered.map(item =>
            <Button key={item.id} variant={assistant?.id === item.id ? "secondary" : "ghost"} aria-pressed={assistant?.id === item.id}
              onClick={() => { onSelect(item.id); setExpanded(false) }} className="h-auto min-h-14 w-full justify-start gap-2.5 px-2 text-left text-[13px] aria-pressed:bg-highlight aria-pressed:text-primary">
              <AssistantAvatar assistant={item} />
              <span className="min-w-0 flex-1">
                <span className="block truncate">{item.name}</span>
                {item.last_message && <span className="subtle block truncate text-xs font-normal">{item.last_message}</span>}
              </span>
            </Button>)}
        </div>
      </div>
    </Card>

    {assistant && <Timeline key={`${assistant.id}:${historyReset}`} snapshot={snapshot} assistant={assistant}
      visible={visible} canStart={canStart} busy={busy || snapshot.busy} awaiting={!!awaiting} onNew={onNew}
      draft={drafts[assistant.id] ?? blank} onEdit={draft => setDrafts(previous => ({ ...previous, [assistant.id]: draft }))}
      onSend={send} conversationActions={conversationActions} />}
  </div>
}

function mergeMessages(first: Message[], second: Message[]) {
  return Array.from(new Map([...first, ...second].map(message => [message.id, message])).values())
    .sort((a, b) => a.created_at < b.created_at ? -1 : a.created_at > b.created_at ? 1 : a.id.length - b.id.length || a.id.localeCompare(b.id))
}

function Timeline({ snapshot, assistant, visible, canStart, busy, awaiting, draft, onEdit, onSend, onNew, conversationActions }: {
  snapshot: Snapshot; assistant: AssistantChat; visible: boolean; canStart: boolean
  busy: boolean; awaiting: boolean; draft: Draft
  onEdit: (draft: Draft) => void; onSend: (draft: Draft) => Promise<boolean>; onNew: () => void
  conversationActions: ChatProps["conversationActions"]
}) {
  const [timeline, setTimeline] = useState<History | null>(null)
  const [reading, setReading] = useState(false)
  const [readerError, setReaderError] = useState("")
  const [stopping, setStopping] = useState(false)
  const [historyAttempt, setHistoryAttempt] = useState(0)
  const viewport = useRef<HTMLDivElement>(null)
  const composer = useRef<HTMLTextAreaElement>(null)
  const reader = useRef<AbortController | null>(null)
  const stickToBottom = useRef(true)
  const previousSession = useRef(assistant.active_id)
  const beforePrepend = useRef<{ height: number; top: number } | null>(null)
  const sessionActions = new Map(snapshot.conversations.map(chat => [chat.id, chat]))
  const messages = timeline?.messages.filter(message => sessionActions.has(message.conversation_id)) ?? []
  const cursorVisible = messages.some(message => message.id === timeline?.before?.message_id)
  const turn = snapshot.reply_assistant_id === assistant.id ? snapshot.turn : null
  const reply = snapshot.reply_assistant_id === assistant.id ? snapshot.reply : ""
  const emptySession = assistant.active_session_empty && !messages.some(message => message.conversation_id === assistant.active_id)

  useEffect(() => {
    if (!visible) return
    const controller = new AbortController()
    request<History>({ action: "history", assistant: assistant.id, before: null }, controller.signal).then(
      head => {
        if (controller.signal.aborted || head.assistant !== assistant.id) return
        setTimeline(previous => {
          if (!previous || !head.before) return head
          const headIds = new Set(head.messages.map(message => message.id))
          if (!previous.messages.some(message => headIds.has(message.id))) return head
          return { ...head, before: previous.before, messages: mergeMessages(previous.messages, head.messages) }
        })
        setReaderError("")
      },
      error => { if (!controller.signal.aborted) setReaderError(String(error.message)) },
    )
    return () => controller.abort()
  }, [assistant.id, snapshot.history_revision, historyAttempt, visible])

  useEffect(() => () => reader.current?.abort(), [])

  useLayoutEffect(() => {
    const area = viewport.current
    if (!visible || !area) return
    if (assistant.active_id !== previousSession.current) {
      if (assistant.active_id) {
        stickToBottom.current = true
        beforePrepend.current = null
      }
      previousSession.current = assistant.active_id
    }
    if (beforePrepend.current) {
      const { height, top } = beforePrepend.current
      area.scrollTop = top + area.scrollHeight - height
      beforePrepend.current = null
    } else if (stickToBottom.current) {
      area.scrollTop = area.scrollHeight
    }
  }, [timeline, reply, assistant.active_id, emptySession, visible])

  function reload() {
    reader.current?.abort()
    setTimeline(null)
    setReaderError("")
    stickToBottom.current = true
    setHistoryAttempt(n => n + 1)
  }

  async function loadOlder() {
    const before = timeline?.before
    if (!before || reader.current) return
    const controller = new AbortController()
    reader.current = controller
    setReading(true)
    try {
      const page = await request<History>({ action: "history", assistant: assistant.id, before }, controller.signal)
      if (controller.signal.aborted || page.assistant !== assistant.id) return
      const area = viewport.current
      if (area) beforePrepend.current = { height: area.scrollHeight, top: area.scrollTop }
      setTimeline(previous => previous ? { ...page, messages: mergeMessages(page.messages, previous.messages) } : previous)
      setReaderError("")
    } catch (error) {
      if (!controller.signal.aborted) setReaderError((error as Error).message)
    } finally {
      if (reader.current === controller) {
        reader.current = null
        setReading(false)
      }
    }
  }

  async function submit() {
    if (await onSend(draft)) {
      stickToBottom.current = true
      const area = viewport.current
      if (area) area.scrollTop = area.scrollHeight
    }
  }

  async function stop(id: string) {
    setStopping(true)
    try {
      await request({ action: "stop", turn: id })
    } catch (error) {
      setReaderError((error as Error).message)
    } finally {
      setStopping(false)
    }
  }

  function divider(id: string, startedAt: string, external = false) {
    const chat = sessionActions.get(id)
    const label = chat?.title && chat.title !== "Nuevo chat" ? chat.title : null
    return <RowActions label={chat?.title || "la sesión"} actions={chat ? conversationActions(chat) : []}>{control =>
      <div className="my-1 flex items-center gap-2.5 text-xs text-muted-foreground">
      <span className="h-px flex-1 bg-border" />
      <span className="max-w-[65%] truncate">
        <span className="font-medium">Nueva sesión</span>
        <span className="mono-data ml-2">{date(startedAt, snapshot.timezone)}</span>
        {external && <span className="ml-2">Telegram</span>}
        {label && <span className="ml-2">{label}</span>}
      </span>
      {control}
      <span className="h-px flex-1 bg-border" />
    </div>}</RowActions>
  }

  return <Card className="surface chat-reader">
    <div className="surface-header hidden border-b md:flex">
      <div className="flex min-w-0 items-center gap-2.5">
        <AssistantAvatar assistant={assistant} />
        <h2 className="section-title min-w-0 truncate">{assistant.name}</h2>
      </div>
      {!assistant.enabled && <Status label="Desactivado" tone="neutral" />}
    </div>
    <div ref={viewport} aria-label="Historial de mensajes" className="min-h-0 overflow-y-auto px-4 py-4 [overflow-anchor:none]" onScroll={event => {
      const area = event.currentTarget
      stickToBottom.current = area.scrollHeight - area.scrollTop - area.clientHeight < 80
      if (!stickToBottom.current && area.scrollTop < 96 && cursorVisible && !readerError) void loadOlder()
    }}>
      {readerError && <Alert variant="destructive" className="mb-3">
        <AlertDescription>{readerError}<Button variant="outline" size="sm" onClick={reload}><RefreshCw /> Recargar historial</Button></AlertDescription>
      </Alert>}
      {timeline?.before && <div className="mb-4 flex justify-center">
        <Button variant="outline" size="sm" disabled={reading} onClick={() => cursorVisible ? void loadOlder() : reload()}>
          <ArrowUp /> {reading ? "Cargando…" : cursorVisible ? "Mensajes anteriores" : "Recargar historial"}
        </Button>
      </div>}
      {!messages.length && !reply && !readerError && <Empty icon={MessageSquareText}
        title={timeline ? "El historial está vacío." : "Cargando historial…"}
        description={timeline && canStart && !assistant.active_chat_deleted ? "Escribe un mensaje para empezar." : undefined} />}
      <div className="mx-auto grid max-w-180 grid-cols-[minmax(0,1fr)] gap-4">
        {messages.map(message => <Fragment key={message.id}>
          {message.starts_session && divider(message.conversation_id, message.session_started_at, message.external_channel)}
          <MessageRow message={message} assistant={assistant.name} zone={snapshot.timezone}
            onQuote={snapshot.chat_available && assistant.enabled && !assistant.active_chat_deleted
              ? () => { onEdit({ ...draft, quote: message }); composer.current?.focus() } : undefined} />
        </Fragment>)}
        {emptySession && assistant.active_id && assistant.active_session_started_at &&
          divider(assistant.active_id, assistant.active_session_started_at)}
        {reply && <div className="message-content min-w-0" aria-live="off"><SafeMarkdown text={reply} /></div>}
      </div>
    </div>
    <div className="px-3 pb-3 sm:px-5 sm:pb-5">
      {!assistant.enabled || !snapshot.chat_available ? <p className="subtle text-xs">{assistant.enabled ? "El servicio de conversación está desactivado." : "Este asistente está desactivado."}</p>
        : assistant.active_chat_deleted ? <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="subtle text-xs">Abre una sesión para volver a escribirle a {assistant.name}.</span>
          <Button variant="outline" size="sm" disabled={busy} onClick={onNew}><Plus /> Nuevo chat</Button>
        </div> : <form className="composer" onSubmit={event => { event.preventDefault(); void submit() }}>
          {draft.quote && <div className="subtle flex items-center gap-2 rounded border bg-background px-2 py-1 text-xs">
            <Reply size={14} /><span className="min-w-0 flex-1 truncate">{draft.quote.text}</span>
            <Button variant="ghost" size="icon-xs" type="button" aria-label="Quitar cita" onClick={() => onEdit({ ...draft, quote: null })}><X /></Button>
          </div>}
          <Textarea ref={composer} value={draft.text} onChange={event => onEdit({ ...draft, text: event.target.value })}
            aria-label="Mensaje" placeholder={`Escribe a ${assistant.name}…`} rows={2} className="min-h-12 max-h-36 resize-y border-0 bg-transparent px-1 py-0 shadow-none focus-visible:ring-0"
            onKeyDown={event => {
              if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
                event.preventDefault()
                void submit()
              }
            }} />
          <div className="flex items-center justify-between gap-2">
            <span className="subtle text-[11px]">Mayús + Intro para una nueva línea</span>
            {turn ? <Button type="button" variant="outline" size="sm" disabled={stopping || turn.stopping} onClick={() => void stop(turn.id)}>
              <Square /> {turn.stopping || stopping ? "Deteniendo…" : "Detener"}
            </Button> : <Button size="sm" type="submit" disabled={!canStart || awaiting || !draft.text.trim()}><ArrowUp /> Enviar</Button>}
          </div>
        </form>}
    </div>
  </Card>
}

function SafeMarkdown({ text }: { text: string }) {
  return <Markdown skipHtml disallowedElements={["img"]} components={{ a: ({ children }) => <span className="underline">{children}</span> }}>{text}</Markdown>
}

function MessageRow({ message, assistant, zone, onQuote }: { message: Message; assistant: string; zone: string; onQuote?: () => void }) {
  const user = message.speaker === "user"
  const label = user ? "Tú" : message.speaker === "system" ? "Sistema" : assistant
  return <RowActions label="Mensaje" direct={{ icon: <Reply /> }}
    actions={onQuote ? [{ label: "Citar mensaje", run: onQuote }] : []}>{control =>
    <div className={`grid min-w-0 grid-cols-[minmax(0,1fr)] gap-1 ${user ? "justify-items-end" : "justify-items-start"}`}>
      <div className="flex max-w-full items-center gap-2 text-xs"><span className={`truncate font-semibold ${user ? "text-nav" : "text-primary"}`}>{label}</span><span className="mono-data subtle shrink-0 text-[11px]">{date(message.created_at, zone)}</span>
        {control}</div>
      <div onContextMenu={event => { if (window.getSelection()?.toString()) event.stopPropagation() }} className={`message-content min-w-0 max-w-[94%] ${user ? "rounded-2xl rounded-tr-sm bg-accent px-4 py-2.5" : "pb-1"}`}>
        {message.quote && <blockquote className="line-clamp-3">{message.quote.text}</blockquote>}
        {user ? <p className="whitespace-pre-wrap">{message.text}</p> : <SafeMarkdown text={message.text} />}
        {message.assignment_notice && <p className="mt-2 text-xs text-muted-foreground">
          {message.assignment_notice.asked ? "Pregunta de Encargos" : "Aviso de Encargos"}
        </p>}
        {message.interruption && <div className="mt-2"><Status label={message.interruption === "cancelled" ? "Detenida" : "Interrumpida"} tone={message.interruption === "failed" ? "error" : "neutral"} /></div>}
        {!!message.tools.length && <div className="mt-2 flex flex-wrap gap-1">{message.tools.map(tool =>
          <Status key={tool.id} label={tool.name} tone={tool.outcome === "completed" ? "good" : tool.outcome === "failed" ? "error" : "neutral"} />,
        )}</div>}
      </div>
    </div>
  }</RowActions>
}
