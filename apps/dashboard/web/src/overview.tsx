import Markdown from "react-markdown"
import {
  Activity, ArrowRight, ArrowUpRight, AudioLines, CalendarClock, Users,
  ClipboardList, Clock3, Inbox, MessageSquareText, Radio, SquareTerminal,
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
import type { Assignment, AssistantChat, Snapshot } from "./bridge"
import { AssistantAvatar } from "./assistant-avatar"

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
  if (!items.length) return empty

  return <Table className="assignment-table min-w-115 table-fixed">
    <colgroup><col /><col className="w-27" /><col className="w-39" /><col className="w-12" /></colgroup>
    <TableHeader className="bg-muted">
      <TableRow className="hover:bg-transparent">
        <TableHead className="h-9 min-w-40 pl-4 text-xs text-muted-foreground">Encargo</TableHead>
        <TableHead className="h-9 text-xs text-muted-foreground">Estado</TableHead>
        <TableHead className="h-9 text-xs text-muted-foreground">Próxima ejecución</TableHead>
        <TableHead className="w-8"><span className="sr-only">Acciones</span></TableHead>
      </TableRow>
    </TableHeader>
    <TableBody>
      {items.map(item => {
        const [label, tone] = assignmentStates[item.status ?? ""] ?? ["Sin estado", "neutral"]
        const open = () => onOpen(item)
        return <RowActions key={item.id} label={item.title || "Encargo"} actions={actionsFor(item)} onOpen={open}>{control =>
          <TableRow>
            <TableCell className="max-w-0 py-1.5 pl-3">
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
    {item && <DialogContent className="sm:max-w-xl">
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
  const narration = (enabled: boolean | null, fallback: string): [string, Tone] => {
    if (enabled === false) return modelLabels.disabled
    const local = snapshot.models.find(item => item.kind === "voice")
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
    { title: "Narración", detail: snapshot.voice_provider === "inworld" ? "Inworld" : "Kokoro", icon: AudioLines, status: narration(integrations?.tts === false ? false : snapshot.voice_enabled, snapshot.voice_status) },
    { title: "Telegram", detail: snapshot.telegram.username ? `@${snapshot.telegram.username}` : "Canal privado", icon: Radio,
      status: telegramStatus },
  ]
  return <Card className="surface">
    <div className="surface-header"><h2 className="section-title"><Activity size={15} className="subtle" /> Servicios</h2>
      {onSettings && <Button variant="ghost" size="icon-xs" aria-label="Ir a ajustes" onClick={onSettings}><ArrowUpRight /></Button>}
    </div>
    <div className="divide-y">
      {rows.map(({ title, detail, icon: Icon, status: [label, tone] }) => <div key={title} className="flex min-h-16 items-center gap-3 px-5 py-3 max-sm:px-4">
        <span className="icon-tile"><Icon size={15} /></span>
        <div className="min-w-0 flex-1"><p className="font-medium">{title}</p><p className="subtle truncate text-xs" title={title === "Telegram" ? telegram : detail}>{detail}</p></div>
        <Status label={label} tone={tone} />
      </div>)}
    </div>
    {hasConversation && snapshot.connection === "Sin conectar" && <div className="border-t px-3.5 py-2.5">
      <Button size="sm" variant="outline" className="w-full" disabled={busy} onClick={onConnect}>Conectar Codex <ArrowRight /></Button>
    </div>}
  </Card>
}

function AssistantChats({ assistants, zone, onOpen, onAll }: {
  assistants: AssistantChat[]; zone: string; onOpen: (id: string) => void; onAll: () => void
}) {
  const ordered = [...assistants].sort((a, b) => (b.updated_at ?? "").localeCompare(a.updated_at ?? ""))
  return <Card className="surface">
    <div className="surface-header"><h2 className="section-title"><MessageSquareText size={15} className="subtle" /> Conversaciones</h2>
      <Button variant="ghost" size="sm" className="subtle" onClick={onAll}>Abrir chats <ArrowRight /></Button>
    </div>
    {!ordered.length && <Empty icon={MessageSquareText} title="Sin asistentes" action={<Button size="sm" variant="outline" onClick={onAll}>Ir a Chats</Button>} />}
    <div className="divide-y">{ordered.slice(0, 4).map(assistant =>
      <Button key={assistant.id} variant="ghost" onClick={() => onOpen(assistant.id)}
        className="h-auto min-h-15 w-full justify-start gap-3 rounded-none px-5 py-2.5 text-[13px] max-sm:px-4 text-left">
        <AssistantAvatar assistant={assistant} />
        <span className="min-w-0 flex-1"><span className="block truncate">{assistant.name}</span>
          {assistant.last_message && <span className="subtle block truncate text-xs font-normal">
            <Markdown skipHtml unwrapDisallowed allowedElements={["p", "strong", "em", "code"]}
              components={{ p: ({ children }) => <span>{children}</span> }}>
              {assistant.last_message.trim().split(/\r?\n/, 1)[0]}
            </Markdown>
          </span>}{!assistant.last_message && <span className="subtle block text-xs font-normal">Sin mensajes</span>}</span>
        {assistant.updated_at && <span className="mono-data subtle">{date(assistant.updated_at, zone)}</span>}
      </Button>)}</div>
  </Card>
}

// La esfera representa la hora de la ejecución en la misma zona que el texto.
function ExecutionClock({ value, zone }: { value?: string | null; zone: string }) {
  const parsed = value ? new Date(value) : null
  let time: string | undefined
  if (parsed && !Number.isNaN(parsed.valueOf())) {
    const options = { hour: "2-digit", minute: "2-digit", hourCycle: "h23" } as const
    try {
      time = new Intl.DateTimeFormat("es", { ...options, timeZone: zone || undefined }).format(parsed)
    } catch {
      time = new Intl.DateTimeFormat("es", options).format(parsed)
    }
  }
  const [hour, minute] = time?.split(":").map(Number) ?? [0, 0]
  return <svg viewBox="0 0 112 112" aria-hidden className="execution-clock">
    <circle cx="56" cy="56" r="54" fill="none" stroke="currentColor" opacity=".12" />
    {Array.from({ length: 60 }, (_, tick) =>
      <path key={tick} transform={`rotate(${tick * 6} 56 56)`} d={tick % 5 ? "M56 8v4" : "M56 8v9"}
        stroke="currentColor" strokeWidth={tick % 5 ? 1 : 2} opacity={tick % 5 ? .4 : 1} />)}
    {time && <g stroke="currentColor" strokeLinecap="round">
      <path d="M56 56V32" strokeWidth="3.5" transform={`rotate(${hour * 30 + minute / 2} 56 56)`} />
      <path d="M56 62V20" strokeWidth="2" transform={`rotate(${minute * 6} 56 56)`} />
      <circle cx="56" cy="56" r="3" fill="currentColor" />
    </g>}
    {!time && <path d="M44 56H68" stroke="currentColor" strokeWidth="2" />}
  </svg>
}

export function Overview({ snapshot, assignmentActions, onOpenAssignment, onOpenChat, onAssignments, onChats, onSettings, onConnect, busy }: {
  snapshot: Snapshot; assignmentActions: (item: Assignment) => RowAction[]
  onOpenAssignment: (item: Assignment) => void; onOpenChat: (id: string) => void
  onAssignments: () => void; onChats: () => void; onSettings: () => void
  onConnect: () => void; busy: boolean
}) {
  const active = snapshot.assignments.filter(item => item.status === "active")
  const scheduled = [...snapshot.assignments].filter(item => item.next).sort((a, b) => (a.next ?? "").localeCompare(b.next ?? ""))
  const upcoming = scheduled[0]
  const priority = [...snapshot.assignments].sort((a, b) =>
    Number(b.status === "active") - Number(a.status === "active") || b.updated_at.localeCompare(a.updated_at))
  return <div className="grid min-w-0 gap-5">
    <section className="overview-metrics" aria-label="Resumen del espacio">
      <Button variant="ghost" className="metric next-execution" onClick={upcoming ? () => onOpenAssignment(upcoming) : onAssignments}>
        <span className="metric-label"><CalendarClock /> Próxima ejecución</span>
        <span className="metric-value">{upcoming?.next ? date(upcoming.next, snapshot.timezone) : "Sin programar"}</span>
        <span className="metric-caption">{upcoming?.title || "Encargos"}</span>
        <ExecutionClock value={upcoming?.next} zone={snapshot.timezone} />
      </Button>
      <Button variant="ghost" className="metric" onClick={onAssignments}>
        <span className="metric-label"><ClipboardList /> Encargos activos <ArrowUpRight /></span>
        <span className="metric-value">{snapshot.assignments_enabled ? active.length : "—"}</span>
        <span className="metric-caption">{snapshot.assignments_enabled
          ? snapshot.assignments.length === 1 ? "1 registrado" : `${snapshot.assignments.length} registrados`
          : "Módulo desactivado"}</span>
        {snapshot.assignments_enabled && snapshot.assignments.length > 0 &&
          <span aria-hidden className="active-ratio"><span style={{ width: `${100 * active.length / snapshot.assignments.length}%` }} /></span>}
      </Button>
      <Button variant="ghost" className="metric" onClick={onChats}>
        <span className="metric-label"><Users /> Asistentes <ArrowUpRight /></span>
        <span className="metric-value">{snapshot.assistant_chats.length}</span>
        <span className="metric-caption">Conversaciones</span>
        <span className="metric-avatars" aria-hidden>
          {snapshot.assistant_chats.slice(0, 3).map(assistant => <span key={assistant.id}>{Array.from(assistant.name)[0]}</span>)}
        </span>
      </Button>
    </section>
    <div className="work-grid">
      <div className="grid min-w-0 content-start gap-5">
        <Card className="surface">
          <div className="surface-header"><h2 className="section-title"><ClipboardList size={15} className="subtle" /> Encargos</h2>
            <Button variant="ghost" size="sm" className="subtle" onClick={onAssignments}>Ver todos <ArrowRight /></Button>
          </div>
          <AssignmentTable actionsFor={assignmentActions} items={priority.slice(0, 5)} zone={snapshot.timezone} onOpen={onOpenAssignment}
            empty={<Empty icon={Inbox} title={snapshot.assignments_enabled ? "Aún no hay encargos" : "Encargos desactivados"}
              description={snapshot.assignments_enabled ? "Puedes convertir una petición del chat en un encargo para seguirlo aquí." : "Consulta el estado del módulo en Ajustes."}
              action={<Button variant="outline" size="sm" onClick={snapshot.assignments_enabled ? onChats : onSettings}>{snapshot.assignments_enabled ? "Ir a Chats" : "Ir a Ajustes"} <ArrowRight /></Button>} />} />
        </Card>
        <AssistantChats assistants={snapshot.assistant_chats} zone={snapshot.timezone} onOpen={onOpenChat} onAll={onChats} />
      </div>
      <div className="grid min-w-0 content-start gap-5">
        <Card className="surface">
          <div className="surface-header"><h2 className="section-title"><Clock3 size={15} className="subtle" /> Agenda</h2></div>
          {scheduled.length ? <div className="agenda">{scheduled.slice(0, 3).map(item =>
            <RowActions key={item.id} label={item.title || "Encargo"} actions={assignmentActions(item)} onOpen={() => onOpenAssignment(item)}>{control =>
              <div className="flex items-center gap-1 pr-2">
                <Button variant="ghost" className="h-auto min-w-0 flex-1 justify-start gap-3 px-2 py-2.5 text-left" onClick={() => onOpenAssignment(item)}>
                  <span className="agenda-dot" aria-hidden />
                  <span className="grid min-w-0 flex-1 gap-1">
                    <span className="mono-data subtle">{item.next && date(item.next, snapshot.timezone)}</span>
                    <span className="truncate text-[13px]" title={item.title || undefined}>{item.title || "Encargo"}</span>
                  </span>
                  <AssignmentIcon item={item} />
                </Button>
                {control}
              </div>
            }</RowActions>)}</div>
            : <div className="subtle flex items-center gap-2.5 px-4 py-4 text-xs"><CalendarClock size={15} /> No hay ejecuciones programadas.</div>}
        </Card>
        <Services snapshot={snapshot} onConnect={onConnect} onSettings={onSettings} busy={busy} />
      </div>
    </div>
  </div>
}
