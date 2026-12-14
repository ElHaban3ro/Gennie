import { useState } from "react"
import { Archive, ArrowLeft, Braces, FileText, ListChecks, Play, Save, SlidersHorizontal } from "lucide-react"
import { ActionMenu } from "./row-actions"
import { Button } from "@/components/ui/button"
import { Select } from "@/components/ui/select"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Textarea } from "@/components/ui/textarea"
import { parseJson } from "./parse-json"
import { request, type Assignment, type AssignmentDocument, type DashboardAction, type Snapshot } from "./bridge"
import { date } from "./overview"

export function AssignmentEditor({ item, timezone, busy, onAction, onClose }: {
  item: Assignment | null; timezone: string; busy: boolean
  onAction: (command: DashboardAction) => Promise<Snapshot | null>; onClose: () => void
}) {
  const [draft, setDraft] = useState<AssignmentDocument>(item?.document ?? {
    title: "", description: "", context: null, reason: null, kind: "goal",
    priority: "normal", status: "active", timezone, notify_at: null, recurrence: null, applications: [],
  })
  const [key] = useState(() => item ? "" : crypto.randomUUID())
  const [error, setError] = useState("")
  const [technical, setTechnical] = useState<string | null>(null)
  return <Dialog open onOpenChange={open => { if (!open && !busy) onClose() }}>
    <DialogContent className="sm:max-w-xl" showCloseButton={!busy}>
      <DialogHeader><DialogTitle>{item ? "Editar encargo" : "Crear encargo"}</DialogTitle>
        <DialogDescription>Guarda el plan y sus datos para consultarlos desde Gennie.</DialogDescription></DialogHeader>
      <form className="grid gap-4" onSubmit={async event => {
        event.preventDefault()
        setError("")
        try {
          const parsed = technical === null ? draft : parseJson(technical, "los datos del plan") as AssignmentDocument
          if (await onAction({ action: "save_assignment", id: item?.id ?? null, revision: item?.revision ?? null, request_key: key, document: parsed })) onClose()
          else setError("El encargo no se guardó. Revisa el aviso de Gennie.")
        } catch (error) { setError((error as Error).message) }
      }}>
        {technical === null ? <>
          <div className="field">
            <Label htmlFor="assignment-title">Título</Label>
            <Input id="assignment-title" placeholder="Ej. Preparar el informe semanal" required value={draft.title} onChange={event => setDraft({ ...draft, title: event.target.value })} />
          </div>
          <div className="field">
            <Label htmlFor="assignment-description">Descripción</Label>
            <Textarea id="assignment-description" rows={4} placeholder="Describe qué debe hacer Gennie y el resultado que esperas." required value={draft.description} onChange={event => setDraft({ ...draft, description: event.target.value })} />
          </div>
          <div className="grid gap-3 min-[420px]:grid-cols-2">
            <div className="field">
              <Label htmlFor="assignment-status">Estado</Label>
              <Select id="assignment-status" value={draft.status} disabled={busy}
                options={[{ value: "active", label: "Activo" }, { value: "paused", label: "Pausado" }, { value: "completed", label: "Completado" }, { value: "cancelled", label: "Cancelado" }]}
                onValueChange={status => setDraft({ ...draft, status })} />
            </div>
            <div className="field">
              <Label htmlFor="assignment-priority">Prioridad</Label>
              <Select id="assignment-priority" value={draft.priority} disabled={busy}
                options={[{ value: "low", label: "Baja" }, { value: "normal", label: "Normal" }, { value: "high", label: "Alta" }, { value: "critical", label: "Crítica" }]}
                onValueChange={priority => setDraft({ ...draft, priority })} />
            </div>
          </div>
          {draft.monitoring?.guide_provider && <div className="grid gap-2">
            <p className="text-sm text-muted-foreground">Este encargo conserva un permiso limitado a {draft.monitoring.guide_provider === "openai_decisions" ? "OpenAI directo" : "OpenRouter"}. Puedes autorizar los mismos campos para el Guía configurado en Empleados.</p>
            <Button variant="outline" size="sm" type="button" className="w-fit" onClick={() => {
              if (draft.monitoring) setDraft({ ...draft, monitoring: { ...draft.monitoring, guide_provider: undefined } })
            }}>Usar el proveedor del Guía</Button>
          </div>}
          <Button variant="outline" size="sm" type="button" className="w-fit" onClick={() => setTechnical(JSON.stringify(draft, null, 2))}><Braces /> Editar datos del plan</Button>
        </> : <>
          <Label htmlFor="assignment-document">Datos del plan (JSON)</Label>
          <Textarea id="assignment-document" rows={14} className="font-mono" value={technical} onChange={event => setTechnical(event.target.value)} />
          <Button variant="outline" size="sm" type="button" className="w-fit" onClick={() => {
            try {
              const parsed = parseJson(technical, "los datos del plan")
              if (!parsed || Array.isArray(parsed) || typeof parsed !== "object") throw new Error("El plan debe ser un objeto JSON.")
              setDraft(parsed as AssignmentDocument)
              setTechnical(null)
              setError("")
            } catch (error) { setError((error as Error).message) }
          }}><ArrowLeft /> Volver al formulario</Button>
        </>}
        {error && <p role="alert" className="text-destructive">{error}</p>}
        <DialogFooter><Button variant="outline" type="button" disabled={busy} onClick={onClose}>Cancelar</Button>
          <Button disabled={busy}><Save /> {busy ? "Guardando…" : "Guardar encargo"}</Button></DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
}

type PolicyStatus = {
  id: string; revision: number; state: string; current: boolean; running: boolean
  last_review_at: string | null; next_at: string | null; block_reason: string | null
  next_deadline?: { due_at: string; due_on?: string | null; valid_until: string } | null
  processing: string | null; guide_authorized?: boolean; guide_provider?: "jev" | "openai_decisions" | null
  configuration: { trigger: "delivery" | "preparation" }
}
type PolicyList = { policies: PolicyStatus[]; runner_active?: boolean; storage_failed?: boolean }
type LocalFact = { id: number; fields: string[]; unchanged_since: string | null; message: string }
type InferenceUsage = {
  calls: number; input_tokens: number | null; output_tokens: number | null
  omitted: number; pending: number; budget_exhausted: number
}
type MonitoringUsage = {
  reads: number
  guide: InferenceUsage & { decisions: number }
  llm: InferenceUsage & { unconfirmed: number }
}
type MonitoringAction = {
  id: number; action_id: string | null; delivery_receipt: string | null; evaluation_receipt: string | null
  action_receipt?: { proposal_id?: number; web_attempt_id?: number | null; mcp_attempt_id?: number | null }
}

function ActionActivity({ events }: { events: MonitoringAction[] }) {
  const states: Record<string, string> = {
    action_pending: "Pendiente", action_succeeded: "Confirmada", action_rejected: "Rechazada",
    action_unconfirmed: "Pendiente de comprobación", interrupted_after_reservation: "Pendiente de comprobación",
    result_unconfirmed: "Pendiente de comprobación", authorization_changed: "Permiso retirado",
    destination_unavailable: "Chat no disponible", policy_changed: "El encargo cambió",
  }
  return <ul className="grid gap-1 rounded border p-2 text-sm">
    {events.map(event => <li key={event.id}>
      {event.action_id ? `Acción ${event.action_id} · ${states[event.delivery_receipt ?? ""] ?? "Registrada"}` : "Propuesta para ampliar el alcance"}
      {event.action_receipt?.proposal_id && ` · Propuesta ${event.action_receipt.proposal_id}`}
      {(event.action_receipt?.web_attempt_id ?? event.action_receipt?.mcp_attempt_id) &&
        ` · Intento de Plugins ${event.action_receipt?.web_attempt_id ?? event.action_receipt?.mcp_attempt_id}`}
    </li>)}
  </ul>
}

function MonitoringActivity({ usage }: { usage: MonitoringUsage }) {
  const { reads, guide, llm } = usage
  const tokens = (sample: InferenceUsage) => {
    const input = sample.input_tokens
    const output = sample.output_tokens
    return input === null && output === null ? "Sin datos reportados" :
      `Entrada ${input ?? "sin datos"} · Salida ${output ?? "sin datos"}`
  }
  return <dl className="grid grid-cols-[auto_1fr] gap-x-3 rounded border p-2 text-sm">
    <dt>Lecturas iniciadas</dt><dd>{reads}</dd>
    <dt>Consultas al Guía</dt><dd>{guide.calls} · {guide.decisions} decisiones</dd>
    <dt>Llamadas al LLM</dt><dd>{llm.calls}</dd>
    <dt>Tokens del Guía</dt><dd>{tokens(guide)}</dd>
    <dt>Tokens del LLM</dt><dd>{tokens(llm)}</dd>
    <dt>Valoraciones</dt><dd>{guide.omitted} omitidas · {guide.pending} pendientes{guide.budget_exhausted > 0 && ` · ${guide.budget_exhausted} por presupuesto diario agotado`}</dd>
    <dt>Escalamientos</dt><dd>{llm.omitted} omitidos · {llm.pending} pendientes · {llm.unconfirmed} sin confirmar{llm.budget_exhausted > 0 && ` · ${llm.budget_exhausted} por presupuesto diario agotado`}</dd>
  </dl>
}

function PolicyStatusList({ list, timezone }: { list: PolicyList; timezone: string }) {
  const runnerIssue = list.storage_failed ? "El diario del ejecutor no está disponible." :
    list.runner_active === false ? "El ejecutor periódico está desactivado." : null
  const states: Record<string, string> = {
    active: "Programada", paused: "Pausada", completed: "Completada",
    stale: "Desactualizada", review_required: "Pendiente de revisión",
  }
  return <div className="grid gap-2 text-sm">
    {runnerIssue && <p>{runnerIssue}</p>}
    {list.policies.length === 0 && <p>Sin políticas configuradas.</p>}
    {list.policies.map(policy => <div key={policy.id} className="grid gap-1 rounded border p-2">
      <p className="font-medium">{policy.configuration.trigger === "preparation" ? "Seguimiento" : "Entrega"} · {policy.running ? "En curso" : policy.current ? states[policy.state] ?? policy.state : "Desactualizada"}</p>
      <dl className="grid grid-cols-[auto_1fr] gap-x-3 text-muted-foreground">
        <dt>Última revisión registrada</dt><dd>{policy.last_review_at ? date(policy.last_review_at, timezone) : "Sin revisiones"}</dd>
        <dt>Próxima ejecución</dt><dd>{policy.current && !runnerIssue && policy.next_at ? date(policy.next_at, timezone) : "Sin programar"}</dd>
        {policy.current && policy.processing === "observing" && <>
          <dt>Guía autorizado</dt><dd>{policy.guide_authorized ? "Perfil Guía de Empleados" : "Sin guía"}</dd>
          {policy.guide_provider && <><dt>Permiso anterior</dt><dd>{policy.guide_provider === "openai_decisions" ? "OpenAI directo" : "OpenRouter"}</dd></>}
        </>}
        {policy.current && !runnerIssue && policy.next_deadline && <>
          <dt>Próximo vencimiento observado</dt><dd>{policy.next_deadline.due_on
            ? new Intl.DateTimeFormat("es", { dateStyle: "medium", timeZone: "UTC" }).format(new Date(policy.next_deadline.due_on))
            : date(policy.next_deadline.due_at, timezone)}</dd>
        </>}
      </dl>
      {policy.block_reason && <p>{policy.block_reason}</p>}
      {policy.processing === "observing" && <p className="text-muted-foreground">Las novedades se registran en Actividad y se avisan al chat si el plan lo autoriza.</p>}
    </div>)}
  </div>
}

export function AssignmentRecords({ item }: { item: Assignment }) {
  const id = item.id
  const [advanced, setAdvanced] = useState(false)
  const [operation, setOperation] = useState<string | null>(null)
  const [payload, setPayload] = useState("")
  const reference = { id: Number(id), instance_id: item.instance_id, revision: item.revision }
  const operations = {
    configure: ["Configurar política", { configuration: {
      assignment: reference, expected_policy_revision: 0, trigger: item.document.monitoring ? "preparation" : "delivery",
      dst: { repeated: "earlier", missing: "skip" }, target: item.script_target ?? { kind: "web", plugin_id: "", function: "", revision: 1 },
      arguments: item.document.monitoring?.source.arguments ?? {}, misfire: "skip_missed", max_lateness_minutes: 30, until: null, enabled: false,
    } }],
    pause: ["Pausar política", { policy_id: "", expected_revision: 0 }],
    revoke_guide: ["Retirar permiso del Guía", { policy_id: "", expected_revision: 0 }],
    runs: ["Consultar diario", { policy_id: "", before: null }],
    run_details: ["Consultar ejecución", { run_id: 0 }],
    reconcile: ["Registrar resolución de ejecución", { run_id: 0, resolution: "" }],
    notice_origin: ["Consultar sesión de entrega", {}],
    availability: ["Consultar disponibilidad de propuestas", {}],
    begin: ["Preparar propuesta", { request_key: "", assignments: [reference], instructions: "", use_guide: false }],
    get: ["Consultar revisión", { review_id: "" }],
    resolve: ["Aplicar o rechazar propuesta", { proposal_id: 0, apply: false }],
    cancel: ["Cancelar revisión", { review_id: "" }],
    archive: ["Archivar revisión", { review_id: "" }],
  } satisfies Record<string, [string, Record<string, unknown>]>
  const proposalActions = ["availability", "begin", "get", "resolve", "cancel", "archive"]
  const selected = operation === null ? null : operations[operation as keyof typeof operations]
  const [result, setResult] = useState<{ title: string; value: unknown; execution?: PolicyList; facts?: LocalFact[]; usage?: MonitoringUsage; actions?: MonitoringAction[] } | null>(null)
  const [pending, setPending] = useState(false)
  const [error, setError] = useState("")
  async function read(title: string, group: "policies" | "proposals" | "archived") {
    setPending(true)
    setError("")
    try {
      if (group === "policies") {
        const value = await request<PolicyList>({ action: "assignment_policies", id })
        setResult({ title, value, execution: value })
      } else {
        const value = await request({ action: "assignment_proposals", id, archived: group === "archived" })
        setResult({ title, value })
      }
    } catch (error) {
      setError((error as Error).message)
    } finally {
      setPending(false)
    }
  }
  return <div className="grid gap-3">
    <div className="flex flex-wrap items-center gap-2">
      <ActionMenu label="Políticas y propuestas" icon={ListChecks} actions={[
        { label: "Ver políticas", icon: ListChecks, disabled: pending, run: () => void read("Políticas", "policies") },
        { label: "Ver propuestas", icon: FileText, disabled: pending, run: () => void read("Propuestas", "proposals") },
        { label: "Ver archivadas", icon: Archive, disabled: pending, run: () => void read("Archivadas", "archived") },
        { label: advanced ? "Ocultar gestión avanzada" : "Gestionar políticas y propuestas", icon: SlidersHorizontal, run: () => setAdvanced(!advanced) },
      ]} />
      {pending && <span role="status" className="subtle text-xs">Consultando…</span>}
    </div>
    {advanced && <form className="grid gap-3 rounded-xl bg-muted p-3" onSubmit={async event => {
      event.preventDefault()
      if (!operation || !selected) return
      setPending(true)
      setError("")
      try {
        const data = parseJson(payload, "los parámetros de la operación")
        if (!data || typeof data !== "object" || Array.isArray(data)) throw new Error("Escribe un objeto JSON.")
        const value = await request({
          action: proposalActions.includes(operation) ? "assignment_proposal_change" : "assignment_policy_change",
          change: { ...data, action: operation },
        })
        const execution = operation === "configure" || operation === "pause" || operation === "revoke_guide" ? { policies: [value as PolicyStatus] } : undefined
        const activity = operation === "run_details" ? value as { monitoring_local_facts?: LocalFact[]; monitoring_usage?: MonitoringUsage; monitoring_events?: MonitoringAction[] } : undefined
        const actions = activity?.monitoring_events?.filter(event => event.action_id || event.evaluation_receipt === "action_scope_proposed")
        setResult({ title: selected[0], value, execution, facts: activity?.monitoring_local_facts, usage: activity?.monitoring_usage, actions })
      } catch (error) {
        setError((error as Error).message)
      } finally {
        setPending(false)
      }
    }}>
      <Label htmlFor="assignment-operation">Operación</Label>
      <Select id="assignment-operation" value={operation ?? ""} disabled={pending}
        options={[{ value: "", label: "Seleccionar" }, ...Object.entries(operations).map(([value, [label]]) => ({ value, label }))]}
        onValueChange={value => {
          const name = value as keyof typeof operations
          setOperation(name || null)
          const initial = operations[name]?.[1]
          setPayload(initial ? JSON.stringify(name === "begin" ? { ...initial, request_key: crypto.randomUUID() } : initial, null, 2) : "")
          setError("")
        }} />
      {selected && <>
        <Label htmlFor="assignment-operation-parameters">Parámetros (JSON)</Label>
        <Textarea id="assignment-operation-parameters" rows={6} required value={payload} onChange={event => setPayload(event.target.value)} className="font-mono" />
        <Button type="submit" size="sm" className="h-auto min-h-8 whitespace-normal" disabled={pending}><Play /> {selected[0]}</Button>
      </>}
    </form>}
    {error && <p role="alert" className="text-destructive">{error}</p>}
    {result && <div><h3 className="mb-1 font-medium">{result.title}</h3>
      {result.execution ? <>
        <PolicyStatusList list={result.execution} timezone={item.document.timezone} />
        <details className="mt-2"><summary className="cursor-pointer text-sm">Datos de la política</summary>
          <pre className="max-h-40 overflow-auto whitespace-pre-wrap rounded border p-2 text-xs">{JSON.stringify(result.value, null, 2)}</pre>
        </details>
      </> : result.facts?.length || result.usage ? <>
        {result.usage && <MonitoringActivity usage={result.usage} />}
        {!!result.actions?.length && <ActionActivity events={result.actions} />}
        {!!result.facts?.length && <ul className="grid gap-1 rounded border p-2 text-sm">
          {result.facts.map(fact => <li key={fact.id}>
            {fact.unchanged_since ? `Sin cambios observados desde ${date(fact.unchanged_since, item.document.timezone)}` : fact.message}
            <span className="text-muted-foreground"> · {fact.fields.join(", ")}</span>
          </li>)}
        </ul>}
        <details className="mt-2"><summary className="cursor-pointer text-sm">Datos de la ejecución</summary>
          <pre className="max-h-40 overflow-auto whitespace-pre-wrap rounded border p-2 text-xs">{JSON.stringify(result.value, null, 2)}</pre>
        </details>
      </> : <pre className="max-h-40 overflow-auto whitespace-pre-wrap rounded border p-2 text-xs">{JSON.stringify(result.value, null, 2)}</pre>}
    </div>}
  </div>
}
