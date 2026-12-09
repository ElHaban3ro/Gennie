import { Activity, ChevronDown, X } from "lucide-react"
import { useEffect, useRef, useState } from "react"
import { createPortal } from "react-dom"
import { Button } from "@/components/ui/button"
import { request } from "./bridge"
import { date } from "./overview"

type ActivityEntry = { id: number; at: string; title: string; source: string }
type Assessment = {
  state: string
  action: string | null
  guide_state: string
  guide_model: string | null
  failed: boolean
}
type Review = ActivityEntry & { state: string; code: string | null; findings: number; assessment?: Assessment }
type GuideReview = ActivityEntry & {
  criterion: string | null
  state: string | null
  receipt: string | null
  provider: string | null
  model: string | null
  decision_status: string | null
  delivery: string | null
  draft_state?: string | null
  notice?: { state: string; reason: string | null; failure_code: string | null }
  shared_fields?: string[]
  input_fields?: string[]
  preview?: Record<string, string>
}
type Deadline = ActivityEntry & { count: number }
type Feed = { reviews: Review[]; guide: GuideReview[]; deadlines: Deadline[]; totals: { cost_usd: number | null } }
type Entry = (Review & { kind: "review" }) | (GuideReview & { kind: "guide" }) | (Deadline & { kind: "deadline" })

const dollars = new Intl.NumberFormat("en-US", {
  style: "currency", currency: "USD", maximumFractionDigits: 8,
})

function price(value: number) {
  return value > 0 && value < 0.00000001 ? "< $0.00000001" : dollars.format(value)
}

const reviewStates: Record<string, string> = {
  reserved: "Preparando revisión",
  running: "Revisando fuente",
  succeeded: "Revisión completada",
  cancelled: "Revisión cancelada",
  skipped: "Revisión omitida",
  uncertain: "Revisión sin confirmar",
  rejected: "Falló la revisión",
}
const reviewCodes: Record<string, string> = {
  page_recorded: "Página leída. Quedan páginas pendientes.",
  preflight_failed: "La fuente no pasó la comprobación previa.",
  preflight_unavailable: "La fuente no estuvo disponible para esta ejecución.",
  target_busy: "La fuente estaba ocupada.",
  reading_contract_unavailable: "La fuente no devolvió una lectura utilizable.",
  reading_limit: "La lectura superó el límite.",
  interrupted_read: "Gennie se cerró durante la lectura.",
  dispatch_not_permitted: "Cambió el permiso de lectura.",
}
const guideStates: Record<string, string> = {
  pending: "Valoración en cola",
  running: "Preparando consulta",
  without_guide: "Sin permiso para consultar al Guía",
  queue_full: "Cola de valoración llena",
  context_unavailable: "Contexto de valoración no disponible",
  cancelled: "Valoración cancelada",
  uncertain: "Consulta sin confirmar",
}
const guideReceipts: Record<string, string> = {
  record: "Registró sin avisar",
  notify_template: "Decidió avisar en el chat",
  escalate: "Decidió pedir un aviso al Asistente",
  action_selected: "Eligió una acción autorizada",
  action_scope_proposed: "Propuso ampliar el alcance",
  budget_exhausted: "Límite diario de consultas alcanzado",
  guide_unavailable: "Guía no disponible",
  guide_credential_missing: "Falta configurar la credencial del Guía",
  guide_provider_not_authorized: "Este encargo no autoriza al proveedor actual del Guía",
  authorization_changed: "Cambió el permiso de valoración",
  evaluation_interrupted: "La valoración se canceló antes de consultar",
  policy_changed: "Cambió el plan de seguimiento",
  destination_unavailable: "Destino no disponible",
  unsupported_choice: "La opción elegida no está disponible",
  no_choice: "Sin decisión",
  result_unconfirmed: "Valoración sin confirmar",
  interrupted_after_reservation: "Valoración interrumpida",
}
const deliveryStates: Record<string, string> = {
  pending: "Aviso pendiente",
  rendering: "El Asistente está preparando el aviso",
  ready: "Aviso listo para publicar",
  delivered: "Aviso publicado en el chat",
  discarded: "Aviso sin entregar",
  escalation_pending: "Pendiente de pasar al Asistente",
  escalation_queued: "Pasó al Asistente para redactar",
  escalation_grouped: "Agrupó la novedad con otras",
  covered_by_deadline: "Cubierto por el aviso de vencimiento",
  action_pending: "Acción pendiente",
  action_succeeded: "Acción confirmada",
  action_rejected: "Acción rechazada",
  action_unconfirmed: "Acción sin confirmar",
}
const decisionErrors: Record<string, string> = {
  refused: "El proveedor declinó la consulta",
  invalid_response: "Respuesta del proveedor no válida",
  rate_limited: "Límite de solicitudes del proveedor",
  quota_exceeded: "Cuota del proveedor agotada",
  provider_rejected: "El proveedor rechazó la solicitud",
  unavailable: "Proveedor no disponible",
}
const assistantDecisions: Record<string, string> = {
  record: "Asistente · Registró la revisión sin avisar",
  notify: "Asistente · Decidió avisar",
  ask: "Asistente · Decidió hacer una pregunta",
  offer_help: "Asistente · Decidió ofrecer ayuda",
}

function assessmentLabel(assessment: Assessment) {
  if (assessment.guide_state === "reserved") {
    return assessment.guide_model?.startsWith("typesafe/jev-") ? "Consultando a Jev" : "Consultando al Guía"
  }
  if (assessment.failed) return "Valoración sin confirmar"
  return assistantDecisions[assessment.action ?? ""] ?? {
    pending: "Valoración en cola",
    rendering: "Valoración en curso",
    discarded: "Valoración omitida",
  }[assessment.state as "pending" | "rendering" | "discarded"]
}

function guideLabel(entry: GuideReview) {
  const jev = entry.provider === "openrouter" && entry.model?.startsWith("typesafe/jev-")
  if (entry.state === "running" && entry.decision_status === "consulting") {
    return jev ? "Consultando a Jev" : "Consultando al Guía"
  }
  const error = decisionErrors[entry.decision_status ?? ""]
  if (error) return error
  const receipt = guideReceipts[entry.receipt ?? ""]
  if (receipt) return receipt
  return guideStates[entry.state ?? ""] ?? "Novedad registrada"
}

function working(entry: Entry) {
  return entry.kind !== "deadline" && (entry.state === "running" || entry.state === "reserved"
    || (entry.kind === "review" && entry.assessment?.state === "rendering"))
}

export function ProactivityActivity({ timezone }: { timezone: string }) {
  const [open, setOpen] = useState(false)
  const [feed, setFeed] = useState<Feed>()
  const [offline, setOffline] = useState(false)
  const [includeRoutine, setIncludeRoutine] = useState(false)
  const trigger = useRef<HTMLButtonElement>(null)
  const dismiss = useRef<HTMLButtonElement>(null)

  useEffect(() => {
    if (!open) return
    dismiss.current?.focus({ preventScroll: true })
    const scope = new AbortController()
    let timer: number
    async function refresh() {
      try {
        const activity = await request<Feed>({ action: "proactivity_activity" }, scope.signal)
        if (scope.signal.aborted) return
        setFeed(activity)
        setOffline(false)
      } catch {
        if (scope.signal.aborted) return
        setFeed(previous => previous && {
          ...previous,
          guide: previous.guide.map(entry => ({ ...entry, preview: undefined })),
        })
        setOffline(true)
      }
      timer = window.setTimeout(refresh, 750)
    }
    void refresh()
    return () => {
      scope.abort()
      window.clearTimeout(timer)
    }
  }, [open])

  function close() {
    setOpen(false)
    setFeed(undefined)
    setOffline(false)
    setIncludeRoutine(false)
    trigger.current?.focus({ preventScroll: true })
  }

  const allEntries: Entry[] = feed ? [
    ...feed.guide.map(entry => ({ ...entry, kind: "guide" as const })),
    ...feed.reviews.map(entry => ({ ...entry, kind: "review" as const })),
    ...feed.deadlines.map(entry => ({ ...entry, kind: "deadline" as const })),
  ].sort((a, b) => Number(working(b)) - Number(working(a)) || b.at.localeCompare(a.at)) : []
  const entries = includeRoutine ? allEntries : allEntries.filter(entry =>
    entry.kind !== "review" || entry.state !== "succeeded" || entry.assessment || entry.findings > 0
    || entry.code === "page_recorded")
  const active = allEntries.some(working)
  const connection = offline ? "Sin conexión" : !feed ? "Cargando" : active ? "En curso" : "Al día"

  return <>
    <Button ref={trigger} variant="outline" size="sm" aria-expanded={open}
      aria-controls={open ? "proactivity-activity" : undefined} onClick={open ? close : () => setOpen(true)}>
      <Activity /> Proactividad
    </Button>
    {open && createPortal(
      <aside id="proactivity-activity" aria-labelledby="proactivity-title"
        onKeyDown={event => {
          if (event.key !== "Escape") return
          event.stopPropagation()
          close()
        }}
        className="fixed right-3 bottom-3 z-40 flex max-h-[min(32rem,65dvh)] w-[min(27rem,calc(100vw-1.5rem))] flex-col overflow-hidden rounded-xl border border-input bg-card shadow-2xl sm:right-6 sm:bottom-6">
        <header className="shrink-0 border-b bg-muted px-2.5 py-2.5 sm:pr-3 sm:pl-4">
          <div className="flex items-center gap-1 sm:gap-2">
            <h2 id="proactivity-title" className="mr-auto flex min-w-0 items-center gap-1.5 text-xs font-semibold sm:gap-2 sm:text-sm">
              <Activity size={15} className="shrink-0 text-primary" aria-hidden="true" />
              <span className="truncate">Actividad de proactividad</span>
            </h2>
            <span role="status" className="flex shrink-0 items-center gap-1.5 text-[11px] text-muted-foreground">
              <span className={`size-1.5 rounded-full ${active && !offline ? "bg-primary" : "bg-current opacity-55"}`} />
              {connection}
            </span>
            <Button ref={dismiss} variant="ghost" size="icon-xs" aria-label="Cerrar proactividad" onClick={close}><X /></Button>
          </div>
          {feed && <p className="mono-data mt-1 truncate pl-[23px] text-[10px] leading-snug text-muted-foreground"
            title="Suma en USD de los importes registrados, incluidas las estimaciones disponibles.">
            <span className="font-medium text-foreground">Total spent</span>{" "}{price(feed.totals.cost_usd ?? 0)}
          </p>}
          <label className="mt-2 flex w-fit cursor-pointer items-center gap-2 pl-[23px] text-[11px] text-muted-foreground">
            <input type="checkbox" className="size-3 accent-primary" checked={includeRoutine}
              onChange={event => setIncludeRoutine(event.currentTarget.checked)} />
            Mostrar revisiones sin hallazgos
          </label>
        </header>
        <div className="overflow-y-auto overscroll-contain">
          {entries.length === 0 ? <p className="px-4 py-5 text-sm text-muted-foreground">
            {offline ? "No se pudo leer la actividad de Encargos." : !feed ? "Leyendo actividad de Encargos…"
              : allEntries.length ? "Aún no hay decisiones ni hallazgos recientes." : "Aún no hay actividad de seguimiento."}
          </p> : <ol className="divide-y">
            {entries.map(entry => <ActivityRow key={`${entry.kind}-${entry.id}-${entry.at}`} entry={entry} timezone={timezone} />)}
          </ol>}
        </div>
      </aside>,
      document.body,
    )}
  </>
}

function ActivityRow({ entry, timezone }: { entry: Entry; timezone: string }) {
  const label = entry.kind === "guide" ? guideLabel(entry)
    : entry.kind === "deadline" ? (entry.count === 1 ? "Vencimiento detectado" : `${entry.count} vencimientos detectados`)
      : entry.code === "page_recorded" ? "Lectura parcial" : reviewStates[entry.state] ?? "Revisión de fuente"
  const assessment = entry.kind === "review" && entry.assessment ? assessmentLabel(entry.assessment) : undefined
  const source = entry.title === entry.source ? entry.title : `${entry.title} · ${entry.source}`
  const heading = <span className="grid min-w-0 flex-1 gap-0.5">
    <span className="flex justify-between gap-2">
      <span className={`text-sm font-semibold ${working(entry) ? "text-primary" : ""}`}>{assessment ?? label}</span>
      <time dateTime={entry.at} title="Hora de la revisión o detección" className="mono-data mt-0.5 shrink-0 text-[10px] text-muted-foreground">
        {date(entry.at, timezone)}
      </time>
    </span>
    <span className="truncate text-xs text-muted-foreground" title={source}>{source}</span>
  </span>
  if (entry.kind === "guide") {
    return <li>
      <details className="group/decision">
        <summary className="flex cursor-pointer list-none items-center gap-2 px-4 py-2.5 hover:bg-muted/50 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring [&::-webkit-details-marker]:hidden">
          {heading}
          <ChevronDown aria-hidden="true" className="size-4 shrink-0 text-muted-foreground group-open/decision:rotate-180" />
        </summary>
        <DecisionDetails entry={entry} />
      </details>
    </li>
  }
  return <li className="grid min-w-0 gap-1 px-4 py-2.5">
    {heading}
    {entry.kind === "review" && <>
      {entry.code && reviewCodes[entry.code] && <p className="text-xs text-muted-foreground">{reviewCodes[entry.code]}</p>}
      {entry.findings > 0 && <p className="text-xs">{entry.findings === 1 ? "1 hallazgo local" : `${entry.findings} hallazgos locales`}</p>}
    </>}
  </li>
}

function DecisionDetails({ entry }: { entry: GuideReview }) {
  const fields = entry.input_fields ?? entry.shared_fields
  const provider = entry.provider === "openai" ? "OpenAI directo"
    : entry.provider === "openrouter" ? "OpenRouter" : entry.provider
  const delivery = deliveryStates[entry.notice?.state ?? entry.delivery ?? ""]
  const draftReason = entry.notice?.reason ?? (entry.notice?.failure_code === "render_failed"
    ? "Falló la redacción. El hallazgo quedó en Actividad." : null)
  const preview = Object.entries(entry.preview ?? {})
  const parameters = [
    { label: "Modelo", value: [provider, entry.model].filter(Boolean).join(" · ") },
    { label: entry.input_fields ? "Campos de la consulta" : "Campos autorizados", value: fields?.join(", ") },
    { label: "Estado tras la decisión", value: delivery },
    { label: "Redacción", value: entry.draft_state === "budget_exhausted" ? "Cupo diario agotado" : null },
    { label: "Motivo", value: draftReason },
    ...preview.map(([field, value]) => ({ label: field, value })),
  ].filter(parameter => parameter.value)
  return <div className="mx-4 mb-2.5 space-y-2 border-l border-highlight bg-muted/45 px-3 py-2 text-xs">
    {parameters.length > 0 && <dl className="grid gap-1.5">
      {parameters.map(({ label, value }) => <div key={label} className="grid grid-cols-[minmax(0,7rem)_minmax(0,1fr)] gap-2">
        <dt className="wrap-anywhere text-muted-foreground">{label}</dt>
        <dd className="wrap-anywhere whitespace-pre-wrap">{value}</dd>
      </div>)}
    </dl>}
    {entry.criterion && <details>
      <summary className="w-fit cursor-pointer text-muted-foreground hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring">
        Criterio del encargo
      </summary>
      <p className="mt-1 wrap-anywhere whitespace-pre-wrap">{entry.criterion}</p>
    </details>}
    {!parameters.length && !entry.criterion && <p className="text-muted-foreground">Sin detalles disponibles.</p>}
  </div>
}
