import { useEffect, useId, useRef, useState } from "react"
import { Bug, Camera, CircleAlert, CircleCheck, CircleDot, CircleMinus, Radio } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { Label } from "@/components/ui/label"
import { Select } from "@/components/ui/select"
import { request } from "./bridge"

type Step = {
  id: string
  step: number
  at: string
  action: string
  operation: string
  status: "running" | "ok" | "failed" | "cancelled"
  code: string | null
  candidate: string | null
  function: string | null
  attempt: number | null
  image: boolean
  previous_image?: boolean
  phase?: string
  recipe_step?: number
  url?: string
  requested_url?: string
  recent_urls?: string[]
  revision?: number
  elapsed_ms?: number
  detail?: Record<string, unknown>
  page_state?: Record<string, unknown>
}
const time = new Intl.DateTimeFormat("es", { timeStyle: "medium" })
const labels: Record<string, string> = {
  navigate: "Navegar", goto: "Navegar", click: "Hacer clic", fill: "Rellenar campo", press: "Pulsar tecla",
  wait_for: "Esperar", waitFor: "Esperar elemento", waitForURL: "Esperar dirección",
  waitForFunction: "Esperar condición", waitForLoadState: "Esperar carga",
  verify: "Verificar receta", run: "Ejecutar receta", snapshot: "Observar página", find: "Buscar elemento",
  read: "Leer página", evaluate: "Consultar página", evaluateAll: "Consultar elementos", isVisible: "Comprobar visibilidad",
  request: "Consultar servicio", count: "Contar elementos", scroll: "Desplazar", wheel: "Desplazar",
  hover: "Situar puntero", selectOption: "Elegir opción", textContent: "Leer texto",
  task_tab_opened: "Pestaña de exploración abierta",
  task_tab_close_requested: "Cierre de pestaña solicitado",
  task_tab_closed: "Pestaña de exploración cerrada",
  task_tab_crashed: "Fallo de la pestaña de exploración",
  task_browser_closed: "Sesión del navegador cerrada",
}
const lifecycleCauses: Record<string, string> = {
  constructor: "Gennie abrió la pestaña para el constructor.",
  task_cleanup: "Gennie solicitó cerrar la pestaña al limpiar el trabajo.",
  browser_tool_close: "Gennie solicitó el cierre mediante una herramienta del navegador.",
  renderer_crash: "Chromium notificó un fallo de la pestaña.",
  close_unattributed: "Chromium notificó el cierre. El registro no identifica quién lo inició.",
  context_close_unattributed: "Chromium notificó el cierre de la sesión. El motivo no quedó registrado.",
  mode_change: "Gennie cerró la sesión para cambiar el modo del navegador.",
  worker_shutdown: "La sesión se cerró durante el apagado de Gennie Web.",
}
const statuses = {
  running: { label: "En curso", icon: CircleDot, color: "text-primary" },
  ok: { label: "Completado", icon: CircleCheck, color: "text-emerald-400" },
  failed: { label: "Falló", icon: CircleAlert, color: "text-destructive" },
  cancelled: { label: "Cancelado", icon: CircleMinus, color: "subtle" },
}

const modes = [
  { value: "off", label: "Sin captura continua" },
  { value: "all", label: "Todos los pasos" },
  { value: "failures", label: "Solo fallos" },
]

function httpAddress(value?: string) {
  if (!value) return undefined
  try {
    const address = new URL(value)
    if (["http:", "https:"].includes(address.protocol) && !address.username && !address.password) return address.href
  } catch { /* La dirección puede faltar en registros históricos. */ }
}

export function BrowserDebug({ plugin, job, attempt }: { plugin?: string; job?: number; attempt?: number }) {
  const modeId = useId()
  const [enabled, setEnabled] = useState<boolean | null>(null)
  const [saving, setSaving] = useState(false)
  const [failures, setFailures] = useState(attempt !== undefined)
  const [steps, setSteps] = useState<Step[]>([])
  const [selection, setSelection] = useState<string | null>(null)
  const [preview, setPreview] = useState<{ id: string; image?: string; error?: string }>()
  const [error, setError] = useState("")
  const [saveError, setSaveError] = useState("")
  const timeline = useRef<HTMLOListElement>(null)

  const latest = failures && attempt !== undefined
    ? steps.find(step => step.attempt === attempt && step.detail) ?? steps.find(step => step.attempt === attempt)
    : steps[0]
  const selected = selection ? steps.find(step => step.id === selection) ?? latest : latest
  const frame = selected?.image ? selected : !selection && selected?.status === "running" ? steps.find(step => step.image) : undefined
  const imageId = frame?.id
  const image = preview?.id === imageId ? preview : undefined
  const awaitingImage = !!imageId && !image
  const displayedImage = image?.image ?? (awaitingImage && !selection ? preview?.image : undefined)
  const pageAddress = httpAddress(selected?.url)
  const address = pageAddress ?? httpAddress(selected?.requested_url)
  const previousAddress = selected?.recent_urls?.map(httpAddress).filter(url => url && url !== address).at(-1)
  const lifecycle = selected?.operation === "task_page" && typeof selected.detail?.tab_id === "string"
  const lifecycleCause = lifecycle && typeof selected.detail?.cause === "string" ? lifecycleCauses[selected.detail.cause] : undefined
  const retained = selected?.detail?.page_retained === true

  useEffect(() => {
    if (saving) return
    const controller = new AbortController()
    let timer: ReturnType<typeof setTimeout>
    async function refresh() {
      try {
        const result = await request<{ enabled: boolean; steps: Step[] }>(
          { action: "browser_debug", request: { action: "list", failures, plugin, job } }, controller.signal,
        )
        if (controller.signal.aborted) return
        setEnabled(result.enabled)
        setSteps(result.steps)
        setError("")
      } catch (failure) {
        if (controller.signal.aborted) return
        setError((failure as Error).message)
      }
      timer = setTimeout(refresh, plugin ? 900 : 2000)
    }
    void refresh()
    return () => {
      controller.abort()
      clearTimeout(timer)
    }
  }, [failures, job, plugin, saving])

  useEffect(() => {
    if (!imageId) return
    const controller = new AbortController()
    request<{ image: string }>({ action: "browser_debug", request: { action: "image", id: imageId } }, controller.signal).then(
      result => { if (!controller.signal.aborted) setPreview({ id: imageId, image: result.image }) },
      failure => { if (!controller.signal.aborted) setPreview({ id: imageId, error: failure.message }) },
    )
    return () => controller.abort()
  }, [imageId])

  useEffect(() => {
    if (selection === null && timeline.current) timeline.current.scrollTop = timeline.current.scrollHeight
  }, [latest?.id, selection])

  async function change(mode: string) {
    if (enabled === null || saving) return
    setSaveError("")
    const nextEnabled = mode === "all" || (mode === "failures" && enabled)
    const nextFailures = mode === "failures"

    if (nextEnabled !== enabled) {
      setSaving(true)
      try {
        const result = await request<{ enabled: boolean }>({
          action: "browser_debug", request: { action: "set", enabled: nextEnabled },
        })
        setEnabled(result.enabled)
        if (result.enabled !== nextEnabled) return
      } catch (failure) {
        setSaveError((failure as Error).message)
        return
      } finally {
        setSaving(false)
      }
    }

    if (nextFailures !== failures) {
      setSelection(null)
      setSteps([])
      setPreview(undefined)
      setFailures(nextFailures)
    }
  }

  return <Card className="surface min-w-0">
    <header className="surface-header flex-wrap gap-2">
      <h2 className="section-title"><Bug size={15} className="subtle" /> {plugin ? "Actividad de Playwright" : "Diagnóstico de Gennie Web"}</h2>
      {enabled && (!failures || selection) && <span className="inline-flex items-center gap-1.5 text-xs text-primary"><Radio size={14} /> {selection ? "En revisión" : "En directo"}</span>}
    </header>
    <div className="grid gap-4 border-t p-4 sm:p-5">
      <div className="flex flex-wrap items-center gap-x-5 gap-y-2">
        <div className="flex w-full min-w-0 flex-wrap items-center gap-x-3 gap-y-2 sm:w-auto">
          <Label htmlFor={modeId} className="text-muted-foreground">Captura</Label>
          <Select id={modeId} className="w-full sm:w-56"
            value={enabled === null ? "loading" : failures ? "failures" : !enabled ? "off" : "all"}
            options={enabled === null ? [{ value: "loading", label: "Consultando estado…" }] : modes}
            disabled={enabled === null || saving}
            aria-describedby={failures ? `${modeId}-hint` : undefined}
            onValueChange={mode => void change(mode)} />
        </div>
        {!failures && <Button size="sm" variant="outline" onClick={() => void change("failures")}>Ver fallos guardados</Button>}
        {selection && <Button size="sm" variant="outline" className="ml-auto" onClick={() => setSelection(null)}><Radio /> Seguir el último paso</Button>}
      </div>
      {failures && <p id={`${modeId}-hint`} className="subtle text-xs">Aquí se muestran los fallos guardados.</p>}
      {!plugin && <p className="subtle text-xs">Gennie guarda los fallos de recetas aunque la captura continua esté desactivada. Las capturas pueden mostrar datos de las páginas visitadas.</p>}
      {(saveError || error) && <p role="alert" className="text-sm text-destructive">{saveError || error}</p>}
      {!steps.length && <p className="subtle rounded-md border border-dashed px-3 py-5 text-sm">{failures
        ? "Todavía no hay fallos registrados."
                : enabled ? "Esperando el siguiente paso del navegador." : "Los fallos de recetas aparecerán aquí. Activa la captura continua para seguir todos los pasos."}</p>}
      {!!steps.length && <div className="grid min-w-0 gap-3 md:grid-cols-[minmax(12rem,0.7fr)_minmax(0,1.55fr)]">
        <div className="min-w-0 overflow-hidden rounded-lg border">
          <h3 className="border-b px-3 py-2 text-xs font-semibold">Secuencia de pasos</h3>
          <ol ref={timeline} className="max-h-64 divide-y overflow-auto md:max-h-96" aria-label="Secuencia de pasos">
            {[...steps].reverse().map(step => {
              const state = statuses[step.status] ?? statuses.cancelled
              const Icon = state.icon
              return <li key={step.id}>
                <Button type="button" variant="ghost" aria-pressed={selected?.id === step.id}
                  aria-label={`${labels[step.action] ?? step.action}, ${state.label}${step.code ? `, ${step.code}` : ""}`}
                  className="h-auto min-h-11 w-full justify-start gap-2 rounded-none px-3 py-2 text-left whitespace-normal aria-pressed:bg-primary/10"
                  onClick={() => setSelection(step.id)}>
                  <Icon size={15} className={state.color} />
                  <span className="grid min-w-0 flex-1 gap-0.5">
                    <span className="truncate text-xs font-semibold">{labels[step.action] ?? step.action}</span>
                    {step.code && <span className={`truncate font-mono text-[11px] ${state.color}`}>{step.code}</span>}
                  </span>
                  {step.image && <Camera size={13} className="subtle" />}
                  <time className="subtle shrink-0 font-mono text-[10px]" dateTime={step.at}>{time.format(new Date(step.at))}</time>
                </Button>
              </li>
            })}
          </ol>
        </div>
        {!selected && attempt !== undefined && <p className="subtle p-3 text-xs">El intento {attempt} no tiene evidencia disponible.</p>}
        {selected && <section className="min-w-0 overflow-hidden rounded-lg border">
          <header className="grid grid-cols-[minmax(0,1fr)_auto] items-start gap-x-3 gap-y-1 border-b px-3 py-2.5">
            <h3 className="break-words text-sm font-semibold">{labels[selected.action] ?? selected.action}</h3>
            <span className={`text-xs ${statuses[selected.status]?.color ?? ""}`}>{statuses[selected.status]?.label}</span>
            <p className="subtle col-span-2 break-words text-xs">{lifecycle ? `Pestaña ${selected.detail?.tab_id}`
              : `${selected.function ?? selected.operation} · Paso ${selected.recipe_step ?? selected.step}`}
              {selected.attempt !== null && <> · Intento {selected.attempt}</>}
              {selected.phase && <> · {selected.phase}</>}
              {selected.code && <span className="ml-2 font-mono text-destructive">{selected.code}</span>}
            </p>
          </header>
          {lifecycleCause && <p className="px-3 py-2.5 text-xs">{lifecycleCause}</p>}
          {retained && <p className="px-3 py-2.5 text-xs">La pestaña retenida bloquea nuevas solicitudes para que puedas inspeccionar la vista del fallo. Para volver a cargarla, abre la URL en otra pestaña.</p>}
          {typeof selected.detail?.blocked_since_action === "number" && <p className="px-3 py-2.5 text-xs">El filtro bloqueó {selected.detail.blocked_since_action} solicitudes desde la última navegación o interacción. Puedes ver las rutas en <strong>Detalles técnicos</strong>.</p>}
          {!lifecycle && <div className="relative grid aspect-video max-h-[45vh] min-h-36 place-items-center bg-black/30">
            {displayedImage ? <img className="absolute inset-0 h-full w-full object-contain" src={`data:image/jpeg;base64,${displayedImage}`}
              alt={awaitingImage ? "Captura anterior de Gennie Web" : `Captura de Gennie Web en ${labels[frame?.action ?? ""] ?? frame?.action}`} />
              : <p className="subtle p-5 text-center text-xs">{image?.error ?? (awaitingImage ? "Cargando captura…" : "El paso todavía no tiene una captura.")}</p>}
            {displayedImage && awaitingImage && <span className="absolute bottom-2 right-2 rounded bg-background px-2 py-1 text-xs">Actualizando captura…</span>}
          </div>}
          {(selected.previous_image || (frame && frame.id !== selected.id)) && <p className="subtle border-t px-3 py-2 text-xs">Última captura disponible, tomada antes de este paso.</p>}
          {(address || selected.detail) && <div className="grid gap-2 border-t px-3 py-2.5 text-xs">
            {address && <a className="break-all text-primary underline" href={address} target="_blank" rel="noreferrer">{retained ? "Abrir URL en otra pestaña" : lifecycle ? "Abrir última URL" : pageAddress ? "Abrir página del fallo" : "Abrir dirección solicitada"}</a>}
            {address && <p className="break-all font-mono subtle">{address}</p>}
            {previousAddress && <a className="text-primary underline" href={previousAddress} target="_blank" rel="noreferrer">Abrir vista anterior</a>}
            {selected.detail && <details>
              <summary className="cursor-pointer">Detalles técnicos</summary>
              <pre className="mt-2 max-h-64 overflow-auto whitespace-pre-wrap break-all font-mono">{JSON.stringify({
                revision: selected.revision,
                elapsed_ms: selected.elapsed_ms,
                ...selected.detail,
                page_state: selected.page_state,
                recent_urls: selected.recent_urls,
              }, null, 2)}</pre>
            </details>}
          </div>}
        </section>}
      </div>}
    </div>
  </Card>
}
