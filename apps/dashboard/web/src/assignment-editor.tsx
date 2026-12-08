import { useState } from "react"
import { Archive, ArrowLeft, Braces, FileText, ListChecks, Play, Save, SlidersHorizontal } from "lucide-react"
import { ActionMenu } from "./row-actions"
import { Button } from "@/components/ui/button"
import { Select } from "@/components/ui/select"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Textarea } from "@/components/ui/textarea"
import { request, type Assignment, type AssignmentDocument, type DashboardAction, type Snapshot } from "./bridge"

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
    <DialogContent className="max-h-[85vh] overflow-auto">
      <DialogHeader><DialogTitle>{item ? "Editar encargo" : "Crear encargo"}</DialogTitle>
        <DialogDescription>Guarda el plan y sus datos para consultarlos desde Gennie.</DialogDescription></DialogHeader>
      <form className="grid gap-3" onSubmit={async event => {
        event.preventDefault()
        setError("")
        try {
          const parsed = technical === null ? draft : JSON.parse(technical) as AssignmentDocument
          if (await onAction({ action: "save_assignment", id: item?.id ?? null, revision: item?.revision ?? null, request_key: key, document: parsed })) onClose()
          else setError("El encargo no se guardó. Revisa el aviso de Gennie.")
        } catch (error) { setError((error as Error).message) }
      }}>
        {technical === null ? <>
          <Label htmlFor="assignment-title">Título</Label>
          <Input id="assignment-title" required value={draft.title} onChange={event => setDraft({ ...draft, title: event.target.value })} />
          <Label htmlFor="assignment-description">Descripción</Label>
          <Textarea id="assignment-description" required value={draft.description} onChange={event => setDraft({ ...draft, description: event.target.value })} />
          <Label htmlFor="assignment-status">Estado</Label>
          <Select id="assignment-status" value={draft.status} disabled={busy}
            options={[{ value: "active", label: "Activo" }, { value: "paused", label: "Pausado" }, { value: "completed", label: "Completado" }, { value: "cancelled", label: "Cancelado" }]}
            onValueChange={status => setDraft({ ...draft, status })} />
          <Label htmlFor="assignment-priority">Prioridad</Label>
          <Select id="assignment-priority" value={draft.priority} disabled={busy}
            options={[{ value: "low", label: "Baja" }, { value: "normal", label: "Normal" }, { value: "high", label: "Alta" }, { value: "critical", label: "Crítica" }]}
            onValueChange={priority => setDraft({ ...draft, priority })} />
          <Button variant="outline" size="sm" type="button" className="w-fit" onClick={() => setTechnical(JSON.stringify(draft, null, 2))}><Braces /> Editar datos del plan</Button>
        </> : <>
          <Label htmlFor="assignment-document">Datos del plan (JSON)</Label>
          <Textarea id="assignment-document" rows={14} className="font-mono" value={technical} onChange={event => setTechnical(event.target.value)} />
          <Button variant="outline" size="sm" type="button" className="w-fit" onClick={() => {
            try {
              const parsed = JSON.parse(technical)
              if (!parsed || Array.isArray(parsed) || typeof parsed !== "object") throw new Error("El plan debe ser un objeto JSON.")
              setDraft(parsed)
              setTechnical(null)
              setError("")
            } catch (error) { setError((error as Error).message) }
          }}><ArrowLeft /> Volver al formulario</Button>
        </>}
        {error && <p role="alert" className="text-destructive">{error}</p>}
        <DialogFooter><Button disabled={busy}><Save /> {busy ? "Guardando…" : "Guardar encargo"}</Button></DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
}

export function AssignmentRecords({ item }: { item: Assignment }) {
  const id = item.id
  const [advanced, setAdvanced] = useState(false)
  const [operation, setOperation] = useState<string | null>(null)
  const [payload, setPayload] = useState("")
  const reference = { id: Number(id), instance_id: item.instance_id, revision: item.revision }
  const operations = {
    configure: ["Configurar política", { configuration: {
      assignment: reference, expected_policy_revision: 0, trigger: "delivery",
      dst: { repeated: "earlier", missing: "skip" }, target: { kind: "web", plugin_id: "", function: "", revision: 1 },
      arguments: {}, misfire: "skip_missed", max_lateness_minutes: 30, until: null, enabled: false,
    } }],
    pause: ["Pausar política", { policy_id: "", expected_revision: 0 }],
    revoke_guide: ["Retirar valoración contextual", { policy_id: "", expected_revision: 0 }],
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
  const [result, setResult] = useState<{ title: string; value: unknown } | null>(null)
  const [pending, setPending] = useState(false)
  const [error, setError] = useState("")
  async function read(title: string, group: "policies" | "proposals" | "archived") {
    setPending(true)
    setError("")
    try {
      const value = await request(group === "policies" ? { action: "assignment_policies", id } :
        { action: "assignment_proposals", id, archived: group === "archived" })
      setResult({ title, value })
    } catch (error) {
      setError((error as Error).message)
    } finally {
      setPending(false)
    }
  }
  return <div className="grid gap-2">
    <div className="flex flex-wrap gap-2">
      <ActionMenu label="Políticas y propuestas" icon={ListChecks} actions={[
        { label: "Ver políticas", icon: ListChecks, disabled: pending, run: () => void read("Políticas", "policies") },
        { label: "Ver propuestas", icon: FileText, disabled: pending, run: () => void read("Propuestas", "proposals") },
        { label: "Ver archivadas", icon: Archive, disabled: pending, run: () => void read("Archivadas", "archived") },
        { label: advanced ? "Ocultar gestión avanzada" : "Gestionar políticas y propuestas", icon: SlidersHorizontal, run: () => setAdvanced(!advanced) },
      ]} />
    </div>
    {advanced && <form className="grid gap-2" onSubmit={async event => {
      event.preventDefault()
      if (!operation || !selected) return
      setPending(true)
      setError("")
      try {
        const data = JSON.parse(payload)
        if (!data || typeof data !== "object" || Array.isArray(data)) throw new Error("Escribe un objeto JSON.")
        const value = await request({
          action: proposalActions.includes(operation) ? "assignment_proposal_change" : "assignment_policy_change",
          change: { ...data, action: operation },
        })
        setResult({ title: selected[0], value })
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
        <Button type="submit" size="sm" disabled={pending}><Play /> {selected[0]}</Button>
      </>}
    </form>}
    {error && <p role="alert" className="text-destructive">{error}</p>}
    {result && <div><h3 className="mb-1 font-medium">{result.title}</h3>
      <pre className="max-h-40 overflow-auto whitespace-pre-wrap rounded border p-2 text-xs">{JSON.stringify(result.value, null, 2)}</pre>
    </div>}
  </div>
}
