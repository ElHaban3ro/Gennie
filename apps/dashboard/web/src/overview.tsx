import Markdown from "react-markdown"
import {
  Activity, ArrowRight, ArrowUpRight, AudioLines, CalendarClock,
  ClipboardList, Clock3, Inbox, MessageSquareText, Mic, Radio, SquareTerminal,
  type LucideIcon,
} from "lucide-react"
import { RowActions, type RowAction } from "./row-actions"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import {
  Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle,
} from "@/components/ui/dialog"
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table"
import type { Assignment, Conversation, Snapshot } from "./bridge"

import { AssignmentIcon, assignmentLogo, SourceLogo } from "./source-logo"

export type Tone = "open" | "good" | "warn" | "error" | "neutral"

export const assignmentStates: Record<string, [string, Tone]> = {
  active: ["Activo", "open"],
  paused: ["Pausado", "warn"],
  completed: ["Completado", "good"],
  cancelled: ["Cancelado", "neutral"],
}
const methodStates: Record<string, string> = { ready: "Disponible", unresolved: "Pendiente", blocked: "Bloqueado" }
const priorities: Record<string, string> = { low: "Baja", normal: "Normal", high: "Alta", critical: "Crítica" }

export function date(value: string, zone: string) {
  const parsed = new Date(value)
  if (Number.isNaN(parsed.valueOf())) return value
  const options: Intl.DateTimeFormatOptions = { day: "2-digit", month: "short", hour: "2-digit", minute: "2-digit", hourCycle: "h23" }
  try {
    return new Intl.DateTimeFormat("es", { ...options, timeZone: zone || undefined }).format(parsed)
  } catch {
    return new Intl.DateTimeFormat("es", options).format(parsed)
  }
}

export function Status({ label, tone = "neutral" }: { label: string; tone?: Tone }) {
  return <Badge variant="outline" className={`tone-${tone} gap-1.5 rounded-md px-1.5 py-0.5 text-[11px] font-medium`}><span className="status-dot" aria-hidden />{label}</Badge>
}

export function Empty({ icon: Icon = Inbox, title, description, action }: {
  icon?: LucideIcon; title: string; description?: string; action?: React.ReactNode
}) {
  return <div className="flex min-h-36 flex-col items-center justify-center gap-2 px-5 py-6 text-center">
    <span className="icon-tile"><Icon size={16} /></span>
    <p className="font-medium">{title}</p>
    {description && <p className="subtle max-w-75 text-xs leading-relaxed">{description}</p>}
    {action && <div className="mt-1">{action}</div>}
  </div>
}

export function AssignmentTable({ items, zone, onOpen, actionsFor, empty }: {
  items: Assignment[]; zone: string; onOpen: (item: Assignment) => void; actionsFor: (item: Assignment) => RowAction[]; empty: React.ReactNode
}) {
  return <Table className="min-w-115 table-fixed">
    <colgroup><col /><col className="w-27" /><col className="w-39" /><col className="w-12" /></colgroup>
    <TableHeader className="bg-[#fafafa]">
      <TableRow className="hover:bg-transparent">
        <TableHead className="h-9 min-w-40 pl-4 text-xs text-muted-foreground">Encargo</TableHead>
        <TableHead className="h-9 text-xs text-muted-foreground">Estado</TableHead>
        <TableHead className="h-9 text-xs text-muted-foreground">Próxima ejecución</TableHead>
        <TableHead className="w-8"><span className="sr-only">Acciones</span></TableHead>
      </TableRow>
    </TableHeader>
    <TableBody>
      {!items.length && <TableRow className="hover:bg-transparent"><TableCell colSpan={4} className="p-0">{empty}</TableCell></TableRow>}
      {items.map(item => {
        const [label, tone] = assignmentStates[item.status ?? ""] ?? ["Sin estado", "neutral"]
        const open = () => onOpen(item)
        return <RowActions key={item.id} label={item.title || "Encargo"} actions={actionsFor(item)} onOpen={open}>{control =>
          <TableRow>
            <TableCell className="max-w-0 py-1.5 pl-2">
              <Button variant="ghost" size="sm" className="h-auto min-h-9 w-full justify-start gap-3 px-2 py-1 hover:bg-transparent" onClick={open} title={item.title || undefined}>
                <AssignmentIcon item={item} /><span className="truncate">{item.title || "Encargo sin título"}</span>
              </Button>
            </TableCell>
            <TableCell><Status label={label} tone={tone} /></TableCell>
            <TableCell className="mono-data subtle">{item.next ? date(item.next, zone) : "—"}</TableCell>
            <TableCell className="text-right">{control}</TableCell>
          </TableRow>
        }</RowActions>
      })}
    </TableBody>
  </Table>
}

export function AssignmentDetails({ item, zone, onClose, children }: { item: Assignment | null; zone: string; onClose: () => void; children?: React.ReactNode }) {
  const logo = item ? assignmentLogo(item) : null
  const fields = item ? [
    ["Estado", assignmentStates[item.status ?? ""]?.[0]],
    ["Prioridad", priorities[item.priority ?? ""]],
    ["Método", methodStates[item.method_status ?? ""] ?? item.method_status],
    ["Próxima ejecución", item.next ? date(item.next, zone) : "Sin fecha"],
    ["Aplicaciones", item.applications.join(", ")],
    ["Actualizado", date(item.updated_at, zone)],
  ].filter(([, value]) => value) : []
  return <Dialog open={!!item} onOpenChange={open => { if (!open) onClose() }}>
    {item && <DialogContent className="max-h-[85vh] overflow-auto">
      <DialogHeader className="flex-row items-start gap-3 pr-6 text-left">
        {logo && <SourceLogo {...logo} size="size-16 rounded-xl text-xl" />}
        <div className="grid min-w-0 gap-2">
          <DialogTitle>{item.title || "Encargo"}</DialogTitle>
          <DialogDescription className="max-h-42 overflow-y-auto whitespace-pre-wrap">{item.description || "Detalle del encargo registrado."}</DialogDescription>
        </div>
      </DialogHeader>
      <dl className="divide-y rounded-md border">
        {fields.map(([label, value]) => <div key={label} className="grid grid-cols-[1fr_auto] gap-3 px-3 py-2"><dt className="subtle">{label}</dt><dd className="text-right">{value}</dd></div>)}
      </dl>
      {children}
    </DialogContent>}
  </Dialog>
}

export function connectionTone(label: string): Tone {
  if (label === "Conectado") return "good"
  if (label.startsWith("Conectando")) return "open"
  return "neutral"
}

const modelLabels: Record<string, [string, Tone]> = {
  ready: ["Listo", "good"], unavailable: ["No disponible", "neutral"], disabled: ["Desactivado", "neutral"],
  unloaded: ["En espera", "neutral"], downloading: ["Descargando", "open"], loading: ["Cargando", "open"], failed: ["Error", "error"],
}

export function modelStatus(status: string, fallback = status || "No disponible"): [string, Tone] {
  return modelLabels[status.toLowerCase()] ?? [fallback, "neutral"]
}

export function Services({ snapshot, onConnect, onSettings, showConversationModel = true, busy }: {
  snapshot: Snapshot; onConnect: () => void; onSettings?: () => void; showConversationModel?: boolean; busy: boolean
}) {
  const model = (kind: string, enabled: boolean | null, fallback: string): [string, Tone] => {
    if (enabled === false) return modelLabels.disabled
    const local = snapshot.models.find(item => item.kind === kind)
    return local ? modelStatus(local.state, fallback || "No disponible") : modelStatus(fallback)
  }
  const integrations = snapshot.general?.integrations
  const hasConversation = integrations?.llm !== false
  const telegram = snapshot.telegram.status
  const telegramStatus: [string, Tone] = integrations?.telegram === false ? ["Desactivado", "neutral"]
    : !telegram || telegram.startsWith("Falta ") ? ["Sin configurar", "neutral"]
    : telegram === "Conectado" ? ["Conectado", "good"]
    : telegram.startsWith("Conectando") ? ["Conectando…", "open"]
    : [telegram.length <= 23 ? telegram : "Revisar", connectionTone(telegram)]
  const rows: { title: string; detail: string; icon: LucideIcon; status: [string, Tone] }[] = [
    { title: "Conversación", detail: showConversationModel ? snapshot.model || "Codex" : "Codex", icon: SquareTerminal, status: hasConversation ? [snapshot.connection, connectionTone(snapshot.connection)] : modelLabels.disabled },
    { title: "Dictado", detail: "Nemotron", icon: Mic, status: model("dictation", integrations?.transcription === false ? false : snapshot.dictation_enabled, snapshot.dictation_status) },
    { title: "Narración", detail: snapshot.voice_provider === "inworld" ? "Inworld" : "Kokoro", icon: AudioLines, status: model("voice", integrations?.tts === false ? false : snapshot.voice_enabled, snapshot.voice_status) },
    { title: "Telegram", detail: snapshot.telegram.username ? `@${snapshot.telegram.username}` : "Canal privado", icon: Radio,
      status: telegramStatus },
  ]
  return <Card className="surface">
    <div className="surface-header"><h2 className="section-title"><Activity size={15} className="subtle" /> Servicios</h2>
      {onSettings && <Button variant="ghost" size="icon-xs" aria-label="Ir a ajustes" onClick={onSettings}><ArrowUpRight /></Button>}
    </div>
    <div className="divide-y">
      {rows.map(({ title, detail, icon: Icon, status: [label, tone] }) => <div key={title} className="flex min-h-14 items-center gap-2.5 px-3.5 py-2">
        <span className="icon-tile"><Icon size={15} /></span>
        <div className="min-w-0 flex-1"><p className="font-medium">{title}</p><p className="subtle truncate text-xs" title={title === "Telegram" ? telegram : detail}>{detail}</p></div>
        <Status label={label} tone={tone} />
      </div>)}
    </div>
    {hasConversation && snapshot.connection === "Sin conectar" && <div className="border-t px-3.5 py-2.5">
      <Button size="sm" variant="outline" className="w-full bg-white" disabled={busy} onClick={onConnect}>Conectar Codex <ArrowRight /></Button>
    </div>}
  </Card>
}

export function RecentChats({ conversations, zone, onOpen, onAll, onNew, actionsFor, busy }: {
  conversations: Conversation[]; zone: string; onOpen: (id: string) => void; onAll: () => void; onNew: () => void; actionsFor: (chat: Conversation) => RowAction[]; busy: boolean
}) {
  return <Card className="surface">
    <div className="surface-header"><h2 className="section-title"><MessageSquareText size={15} className="subtle" /> Conversaciones recientes</h2>
      <Button variant="ghost" size="sm" className="subtle" onClick={onAll}>Ver todas <ArrowRight /></Button>
    </div>
    {!conversations.length
      ? <Empty icon={MessageSquareText} title="Aún no hay conversaciones" description="Abre un chat para empezar a trabajar con Gennie."
          action={<Button variant="outline" size="sm" disabled={busy} onClick={onNew}>Abrir chat <ArrowRight /></Button>} />
      : <div className="divide-y">{conversations.slice(0, 4).map(chat =>
        <RowActions key={chat.id} label={chat.title || "Conversación"} actions={actionsFor(chat)} onOpen={busy ? undefined : () => onOpen(chat.id)}>{control =>
          <div className="flex items-center gap-1 pr-2">
            <Button variant="ghost" disabled={busy} onClick={() => onOpen(chat.id)} className="h-auto min-h-13 min-w-0 flex-1 justify-start gap-3 rounded-none px-4 py-2 text-left">
              <MessageSquareText className="subtle" />
              <span className="min-w-0 flex-1"><span className="block truncate">{chat.title || "Conversación"}</span>
                {chat.last_message && <span className="subtle block truncate text-xs font-normal">
                  <Markdown skipHtml unwrapDisallowed allowedElements={["p", "strong", "em", "code"]}
                    components={{ p: ({ children }) => <span>{children}</span> }}>
                    {chat.last_message.trim().split(/\r?\n/, 1)[0]}
                  </Markdown>
                </span>}</span>
              <span className="mono-data subtle">{date(chat.updated_at, zone)}</span>
            </Button>
            {control}
          </div>
        }</RowActions>
      )}</div>}
  </Card>
}

export function Overview({ snapshot, assignmentActions, conversationActions, onOpenAssignment, onOpenChat, onAssignments, onChats, onSettings, onNew, onConnect, busy }: {
  snapshot: Snapshot; assignmentActions: (item: Assignment) => RowAction[]; conversationActions: (chat: Conversation) => RowAction[]
  onOpenAssignment: (item: Assignment) => void; onOpenChat: (id: string) => void
  onAssignments: () => void; onChats: () => void; onSettings: () => void; onNew: () => void
  onConnect: () => void; busy: boolean
}) {
  const active = snapshot.assignments.filter(item => item.status === "active")
  const scheduled = [...snapshot.assignments].filter(item => item.next).sort((a, b) => (a.next ?? "").localeCompare(b.next ?? ""))
  const upcoming = scheduled[0]
  const priority = [...snapshot.assignments].sort((a, b) =>
    Number(b.status === "active") - Number(a.status === "active") || b.updated_at.localeCompare(a.updated_at))
  return <div className="grid gap-5">
    <Card className="surface grid grid-cols-3 divide-x" aria-label="Resumen del espacio">
      {[
        { name: "Encargos activos", icon: ClipboardList, value: snapshot.assignments_enabled ? String(active.length) : "—", detail: snapshot.assignments_enabled ? `${snapshot.assignments.length} registrados` : "Módulo desactivado", action: onAssignments },
        { name: "Próxima ejecución", icon: CalendarClock, value: upcoming?.next ? date(upcoming.next, snapshot.timezone) : "Sin programar", detail: upcoming?.title || "Encargos", action: upcoming ? () => onOpenAssignment(upcoming) : onAssignments },
        { name: "Conversaciones", icon: MessageSquareText, value: String(snapshot.conversations.length), detail: snapshot.active_id ? "Sesión activa" : "Sin sesión activa", action: onChats },
      ].map(({ name, icon: Icon, value, detail, action }) => <Button key={name} variant="ghost" className="group h-auto min-w-0 flex-col items-start gap-2 rounded-none px-4 py-3.5 text-left hover:bg-[#fafafa]" onClick={action}>
        <span className="subtle flex w-full items-center gap-2 text-xs font-medium"><Icon size={14} /><span className="truncate">{name}</span><ArrowUpRight size={13} className="ml-auto shrink-0 opacity-50 group-hover:opacity-100" /></span>
        <span className="max-w-full truncate text-xl leading-6 font-semibold tracking-tight tabular-nums">{value}</span>
        <span className="subtle max-w-full truncate text-xs font-normal">{detail}</span>
      </Button>)}
    </Card>
    <div className="work-grid">
      <div className="grid min-w-0 gap-5">
        <Card className="surface">
          <div className="surface-header"><h2 className="section-title"><ClipboardList size={15} className="subtle" /> Encargos</h2>
            <Button variant="ghost" size="sm" className="subtle" onClick={onAssignments}>Ver todos <ArrowRight /></Button>
          </div>
          <AssignmentTable actionsFor={assignmentActions} items={priority.slice(0, 5)} zone={snapshot.timezone} onOpen={onOpenAssignment}
            empty={<Empty icon={Inbox} title={snapshot.assignments_enabled ? "Aún no hay encargos" : "Encargos desactivados"}
              description={snapshot.assignments_enabled ? "Puedes convertir una petición del chat en un encargo para seguirlo aquí." : "Consulta el estado del módulo en Ajustes."}
              action={<Button variant="outline" size="sm" onClick={snapshot.assignments_enabled ? onChats : onSettings}>{snapshot.assignments_enabled ? "Ir a Chats" : "Ir a Ajustes"} <ArrowRight /></Button>} />} />
        </Card>
        <RecentChats actionsFor={conversationActions} conversations={snapshot.conversations} zone={snapshot.timezone} onOpen={onOpenChat} onAll={onChats} onNew={onNew} busy={busy} />
      </div>
      <div className="grid min-w-0 gap-5">
        <Services snapshot={snapshot} onConnect={onConnect} onSettings={onSettings} busy={busy} />
        <Card className="surface">
          <div className="surface-header"><h2 className="section-title"><Clock3 size={15} className="subtle" /> Agenda</h2></div>
          {scheduled.length ? <div className="divide-y">{scheduled.slice(0, 3).map(item =>
            <RowActions key={item.id} label={item.title || "Encargo"} actions={assignmentActions(item)} onOpen={() => onOpenAssignment(item)}>{control =>
              <div className="flex items-center gap-1 pr-2">
                <Button variant="ghost" className="h-auto min-w-0 flex-1 justify-start gap-3 rounded-none px-4 py-2.5 text-left" onClick={() => onOpenAssignment(item)}>
                  <AssignmentIcon item={item} /><span className="min-w-0 flex-1"><span className="block truncate">{item.title || "Encargo"}</span>
                    <span className="mono-data subtle block">{item.next && date(item.next, snapshot.timezone)}</span></span>
                </Button>
                {control}
              </div>
            }</RowActions>)}</div>
            : <div className="subtle flex items-center gap-2.5 px-4 py-4 text-xs"><CalendarClock size={15} /> No hay ejecuciones programadas.</div>}
        </Card>
      </div>
    </div>
  </div>
}
