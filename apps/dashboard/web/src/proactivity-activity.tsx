import { Activity, X } from "lucide-react"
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
  record: "Registrar la novedad",
  notify_template: "Avisar con plantilla",
  escalate: "Escalar al Asistente",
  action_selected: "Ejecutar una acción autorizada",
  action_scope_proposed: "Proponer una ampliación de alcance",
  budget_exhausted: "Límite diario de consultas alcanzado",
  guide_unavailable: "Guía no disponible",
  authorization_changed: "Cambió el permiso de valoración",
  policy_changed: "Cambió el plan de seguimiento",
  destination_unavailable: "Destino no disponible",
  unsupported_choice: "La opción elegida no está disponible",
  no_choice: "Sin decisión",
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
  if (receipt) return entry.decision_status === "chosen" ? `Decisión · ${receipt}` : receipt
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
    trigger.current?.focus({ preventScroll: true })
  }

  const entries: Entry[] = feed ? [
    ...feed.guide.map(entry => ({ ...entry, kind: "guide" as const })),
    ...feed.reviews.map(entry => ({ ...entry, kind: "review" as const })),
    ...feed.deadlines.map(entry => ({ ...entry, kind: "deadline" as const })),
  ].sort((a, b) => Number(working(b)) - Number(working(a)) || b.at.localeCompare(a.at)) : []
  const active = entries.some(working)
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
        </header>
        <div className="overflow-y-auto overscroll-contain">
          {entries.length === 0 ? <p className="px-4 py-5 text-sm text-muted-foreground">
            {offline ? "No se pudo leer la actividad de Encargos." : feed ? "Aún no hay actividad de seguimiento." : "Leyendo actividad de Encargos…"}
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
  const provider = entry.kind === "guide"
    ? { openrouter: "OpenRouter", openai: "OpenAI directo" }[entry.provider as "openrouter" | "openai"] : null
  const assessment = entry.kind === "review" && entry.assessment && assessmentLabel(entry.assessment)
  return <li className="grid min-w-0 gap-1 px-4 py-3">
    <div className="flex flex-wrap items-baseline justify-between gap-x-2 gap-y-0.5">
      <p className={`text-sm font-semibold ${working(entry) ? "text-primary" : ""}`}>{label}</p>
      <time dateTime={entry.at} title="Hora de la revisión o detección" className="mono-data shrink-0 text-[10px] text-muted-foreground">
        {date(entry.at, timezone)}
      </time>
    </div>
    <p className="text-xs wrap-anywhere text-muted-foreground">{entry.title} · {entry.source}</p>
    {entry.kind === "guide" && <>
      {entry.criterion && <p className="text-xs wrap-anywhere whitespace-pre-wrap"><span className="font-medium text-muted-foreground">Criterio</span> {entry.criterion}</p>}
      {provider && <p className="mono-data text-[11px] wrap-anywhere text-muted-foreground">{provider} · {entry.model}</p>}
      {entry.preview && <dl className="mt-1 space-y-2 border-l border-highlight bg-muted/70 px-2.5 py-2 text-xs">
        {Object.entries(entry.preview).map(([field, text]) => <div key={field}>
          <dt className="mono-data font-medium wrap-anywhere text-muted-foreground">{field}</dt>
          <dd className="mt-0.5 wrap-anywhere whitespace-pre-wrap">{text}</dd>
        </div>)}
      </dl>}
    </>}
    {entry.kind === "review" && <>
      {entry.code && reviewCodes[entry.code] && <p className="text-xs text-muted-foreground">{reviewCodes[entry.code]}</p>}
      {entry.findings > 0 && <p className="text-xs">{entry.findings === 1 ? "1 hallazgo local" : `${entry.findings} hallazgos locales`}</p>}
      {assessment && <p className="text-xs">{assessment}</p>}
    </>}
  </li>
}
