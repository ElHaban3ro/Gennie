import { useEffect, useRef, useState } from "react"
import { Terminal } from "lucide-react"
import { Alert, AlertDescription } from "@/components/ui/alert"
import { CheckboxField } from "@/components/ui/checkbox"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Select } from "@/components/ui/select"
import { request } from "./bridge"
import { Status, type Tone } from "./overview"

type TraceEvent = {
  sequence: number; elapsed_ms: number; source: string; message: string
  detail?: { text: string; truncated: boolean }
}
type TraceStatus = "running" | "completed" | "blocked" | "failed" | "interrupted"
type Trace = {
  id: number
  operation: string
  status: TraceStatus
  elapsed_ms: number
  omitted: number
  events: TraceEvent[]
}

const statuses: Record<TraceStatus, { label: string; tone: Tone }> = {
  running: { label: "En curso", tone: "open" },
  completed: { label: "Completada", tone: "good" },
  blocked: { label: "Bloqueada", tone: "warn" },
  failed: { label: "Fallida", tone: "error" },
  interrupted: { label: "Interrumpida", tone: "warn" },
}

function timecode(ms: number) {
  const seconds = Math.floor(ms / 1000)
  const minutes = String(Math.floor(seconds / 60)).padStart(2, "0")
  return minutes + ":" + String(seconds % 60).padStart(2, "0") + "." + Math.floor((ms % 1000) / 100)
}

export function EmployeeTraces({ id, name, onClose }: { id: string; name: string; onClose: () => void }) {
  const [runs, setRuns] = useState<Trace[] | null>(null)
  const [error, setError] = useState("")
  const [choice, setChoice] = useState("latest")
  const [follow, setFollow] = useState(true)
  const viewport = useRef<HTMLDivElement>(null)
  const latest = runs?.find(run => run.status === "running") ?? runs?.[0]
  const selected = runs?.find(run => String(run.id) === choice) ?? latest
  const tail = selected?.events.at(-1)?.sequence
  const selectedId = selected?.id

  useEffect(() => {
    let closed = false
    let timer: number | undefined
    async function update() {
      try {
        const next = await request<{ runs: Trace[] }>({ action: "employee_traces", id })
        if (!closed) {
          setRuns(next.runs)
          setError("")
        }
      } catch (problem) {
        if (!closed) setError((problem as Error).message)
      } finally {
        if (!closed) timer = window.setTimeout(update, 1000)
      }
    }
    void update()
    return () => {
      closed = true
      window.clearTimeout(timer)
    }
  }, [id])

  useEffect(() => {
    if (follow && viewport.current) viewport.current.scrollTop = viewport.current.scrollHeight
  }, [follow, selectedId, tail])

  return <Dialog open onOpenChange={open => { if (!open) onClose() }}>
    <DialogContent className="max-h-[92dvh] min-w-0 overflow-y-auto sm:max-w-3xl">
      <DialogHeader>
        <DialogTitle className="flex items-center gap-2 pr-5">
          <Terminal className="size-4 shrink-0 text-primary" />
          <span className="break-words">Trazas de {name}</span>
        </DialogTitle>
        <DialogDescription>Actividad operativa en directo y ejecuciones recientes de esta sesión.</DialogDescription>
      </DialogHeader>
      {error && <Alert variant="destructive"><AlertDescription>{error}</AlertDescription></Alert>}
      {selected ? <>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <span className="text-sm font-medium">{selected.operation}</span>
            <Status label={statuses[selected.status].label} tone={statuses[selected.status].tone} />
            <span className="mono-data text-xs tabular-nums text-muted-foreground" aria-label="Tiempo transcurrido">{timecode(selected.elapsed_ms)}</span>
          </div>
          {runs && runs.length > 1 && <Select aria-label="Ejecución" value={runs.some(run => String(run.id) === choice) ? choice : "latest"}
            onValueChange={setChoice} options={[
              { value: "latest", label: "Seguir actividad reciente" },
              ...runs.map(run => ({ value: String(run.id), label: "#" + run.id + " · " + run.operation + " · " + statuses[run.status].label })),
            ]} />}
        </div>
        <div className="overflow-hidden rounded-lg border bg-muted/30">
          <div ref={viewport} tabIndex={0} aria-label="Eventos de la ejecución" className="max-h-[52dvh] min-h-36 overflow-y-auto focus-visible:outline-2 focus-visible:outline-ring">
            {!!selected.omitted && <p className="border-b px-3 py-2 text-xs text-muted-foreground">
              {selected.omitted} {selected.omitted === 1 ? "evento anterior omitido" : "eventos anteriores omitidos"}
            </p>}
            {selected.events.length ? <ol className="divide-y divide-border/50">
              {selected.events.map(event => <li key={event.sequence}
                className="grid grid-cols-[8ch_minmax(0,1fr)] gap-x-3 px-3 py-2 text-xs sm:grid-cols-[8ch_15ch_minmax(0,1fr)]">
                <span className="mono-data row-span-2 tabular-nums text-muted-foreground sm:row-span-1">{timecode(event.elapsed_ms)}</span>
                <span className="font-medium break-words text-primary">{event.source}</span>
                <div className="col-start-2 min-w-0 break-words text-foreground sm:col-start-3">
                  {event.detail ? <details onToggle={toggle => { if (toggle.currentTarget.open) setFollow(false) }}>
                    <summary className="cursor-pointer rounded-sm hover:text-primary focus-visible:outline-2 focus-visible:outline-ring">
                      {event.message}
                    </summary>
                    <pre className="mt-2 wrap-anywhere whitespace-pre-wrap rounded-md border bg-background/60 p-2 font-sans text-xs leading-relaxed">{event.detail.text}</pre>
                    {event.detail.truncated && <p className="mt-1 text-muted-foreground">Texto recortado.</p>}
                  </details> : event.message}
                </div>
              </li>)}
            </ol> : <p className="px-3 py-3 text-sm text-muted-foreground">Esperando el primer evento…</p>}
          </div>
        </div>
        <CheckboxField label="Desplazar al último evento" checked={follow} onCheckedChange={setFollow} />
      </> : !error && <p className="rounded-lg border bg-muted/30 px-4 py-8 text-sm text-muted-foreground" role="status">
        {runs ? "Este empleado aún no tiene ejecuciones registradas en esta sesión." : "Cargando trazas…"}
      </p>}
    </DialogContent>
  </Dialog>
}
