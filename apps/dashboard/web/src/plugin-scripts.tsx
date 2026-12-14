import { useEffect, useRef, useState } from "react"
import { ArrowLeft, Camera, ChevronRight, Download, Globe2, Hammer, Play, Plug, Plus, Save, Search, Terminal, Trash2, Upload } from "lucide-react"
import { request, type ToolPlugin } from "./bridge"
import { Button } from "@/components/ui/button"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Select } from "@/components/ui/select"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Textarea } from "@/components/ui/textarea"
import { parseJson } from "./parse-json"
import { Alert, AlertDescription } from "@/components/ui/alert"
import { Empty, Status } from "./overview"
import { EmployeeTraces } from "./employee-traces"

type Routine = { name: string; description: string; parameters: Record<string, unknown>; monitoring?: { fields: string[]; identity_field: string }; source: string }
type Bundle = { format: "lab-js-v1"; id: string; name: string; description: string; origin: string; functions: Routine[] }
type Entry = { id: string; name: string; origin: string; function_count: number }
type Run = { id: number; revision: number; function: string; status: string; duration_ms: number | null; started_at: string }
type Check = { status: string; detail: string }
type Trial = { id: number; status: string; selected: boolean }
type Generation = {
  model: string; duration_ms: number; check: Check; analysis: { analysis: string }
  builder?: "ca2web_boss"
  trials?: Trial[]
  functions?: { name: string; included: boolean; check: Check; trials?: Trial[] | null }[]
}
type Detail = { bundle: Bundle; key: number; revision: number; history: Run[]; generation?: Generation | null }
type Catalogue = { scripts: Entry[]; can_generate: boolean; can_generate_boss: boolean }
type Builder = "ca2web" | "ca2web_boss"
const builderNames = { ca2web: "Ca2Web", ca2web_boss: "Ca2Web Boss" }
const builderPurpose: Record<Builder, string> = {
  ca2web: "Úsalo para construir una función concreta, como listar los recordatorios de una lista. Ca2Web explora el sitio, escribe la rutina JavaScript y la prueba.",
  ca2web_boss: "Úsalo cuando un objetivo requiera varias funciones, como listar y buscar recordatorios. El Boss define las funciones, se las delega a Ca2Web y reúne las rutinas en un solo plugin.",
}
type RunResult = { status: string; truncated?: boolean; revision: number; duration_ms: number; data?: unknown; error?: string; activity: string[] }

function BuilderTraceButtons({ builder, onTrace }: { builder: Builder; onTrace: (builder: Builder) => void }) {
  const employees: Builder[] = builder === "ca2web_boss" ? ["ca2web_boss", "ca2web"] : ["ca2web"]
  return <>{employees.map(id => <Button key={id} type="button" size="sm" variant="outline" onClick={() => onTrace(id)}>
    <Terminal /> Ver trazas · {builderNames[id]}
  </Button>)}</>
}

function plugin<T>(action: string, data: Record<string, unknown> = {}) {
  return request<T>({ action: "plugin_change", change: { action, ...data } })
}
const newRoutine = (name = "consultar"): Routine => ({ name, description: "", parameters: {}, source: "" })
const newBundle = (): Bundle => ({ format: "lab-js-v1", name: "", id: "", origin: "", description: "", functions: [newRoutine()] })

function importedBundle(raw: unknown): Bundle {
  const value = raw as Bundle | null
  if (!value || value.format !== "lab-js-v1" || typeof value.id !== "string" || typeof value.name !== "string"
    || typeof value.origin !== "string" || typeof value.description !== "string" || !Array.isArray(value.functions)
    || !value.functions.length
    || value.functions.some(fn => !fn || typeof fn.name !== "string" || typeof fn.source !== "string"
      || typeof fn.description !== "string" || !fn.parameters || Array.isArray(fn.parameters) || typeof fn.parameters !== "object")) {
    throw new Error("El archivo debe contener un manifiesto lab-js-v1 con el JavaScript de cada función.")
  }
  return value
}

function download(bundle: Bundle) {
  const url = URL.createObjectURL(new Blob([JSON.stringify(bundle, null, 2)], { type: "application/json" }))
  const link = document.createElement("a")
  link.href = url
  link.download = bundle.id + ".json"
  link.click()
  window.setTimeout(() => URL.revokeObjectURL(url), 1000)
}

const runLabels: Record<string, string> = { running: "En ejecución", ok: "Ejecutado", incomplete: "Lectura incompleta", failed: "Fallido", interrupted: "Interrumpido" }
const checkLabels: Record<string, string> = {
  match: "Coincide con la muestra", mismatch: "Discrepancia", inconclusive: "No concluyente", not_run: "Sin comprobar",
  execution_failed: "Falló la prueba", build_failed: "Falló la construcción", blocked: "Bloqueada", partial: "Parcial",
  timed_out: "Tiempo agotado", interrupted: "Interrumpida",
}
const duration = (ms: number | null) => ms === null ? "—" : (ms / 1000).toFixed(1) + " s"

function TrialResults({ trials }: { trials?: Trial[] | null }) {
  if (!trials?.length) return null
  return <ul className="mt-1 space-y-1 text-xs text-muted-foreground">
    {trials.map(trial => <li key={trial.id}>
      Prueba {trial.id} · {checkLabels[trial.status] ?? trial.status}{trial.selected ? " · Entregada" : ""}
    </li>)}
  </ul>
}

function FunctionResults({ functions }: { functions: Generation["functions"] }) {
  return functions?.map(fn => <div key={fn.name} className="mt-2 border-t pt-2 text-sm">
    <p className="wrap-anywhere"><span className="mono-data">{fn.name}</span> · {checkLabels[fn.check.status] ?? fn.check.status}</p>
    <p className="wrap-anywhere whitespace-pre-wrap text-muted-foreground">{fn.check.detail}</p>
    <TrialResults trials={fn.trials} />
  </div>)
}

export function PluginScripts({ browserEnabled, refreshKey, tools }: {
  browserEnabled: boolean; refreshKey: number; tools: ToolPlugin[]
}) {
  const [entries, setEntries] = useState<Entry[]>([])
  const [toolId, setToolId] = useState<string | null>(null)
  const [detail, setDetail] = useState<Detail | null>(null)
  const [draft, setDraft] = useState<Bundle | null>(null)
  const [functionIndex, setFunctionIndex] = useState(0)
  const [args, setArgs] = useState("{}")
  const [parameters, setParameters] = useState<Record<number, string>>({})
  const [run, setRun] = useState<RunResult | null>(null)
  const [search, setSearch] = useState("")
  const [tab, setTab] = useState("code")
  const [pending, setPending] = useState("")
  const [error, setError] = useState("")
  const [confirmDelete, setConfirmDelete] = useState(false)
  const [canGenerate, setCanGenerate] = useState(false)
  const [canUseBoss, setCanUseBoss] = useState(false)
  const [build, setBuild] = useState<{ id: string; objective: string; builder: Builder } | null>(null)
  const [blocked, setBlocked] = useState<Generation | null>(null)
  const [traceBuilder, setTraceBuilder] = useState<Builder | null>(null)

  const bundle = draft ?? detail?.bundle
  const routine = bundle?.functions[functionIndex]
  const canBuild = build?.builder === "ca2web_boss" ? canUseBoss : canGenerate
  const selectedTool = tools.find(tool => tool.id === toolId)
  const showDetail = Boolean(bundle || selectedTool || build)
  const backButton = useRef<HTMLButtonElement>(null)
  const detailPanel = useRef<HTMLElement>(null)
  const searchInput = useRef<HTMLInputElement>(null)
  const wasInDetail = useRef(false)
  const catalogue = [
    ...tools.map(tool => ({ kind: "tool" as const, ...tool, subtitle: "Herramienta integrada" })),
    ...entries.map(entry => ({ kind: "script" as const, ...entry, subtitle: entry.origin })),
  ]
  const query = search.trim().toLowerCase()
  const visible = catalogue.filter(item => [item.name, item.subtitle, item.id].some(text => text.toLowerCase().includes(query)))

  useEffect(() => {
    if (showDetail) (backButton.current ?? detailPanel.current)?.focus()
    else if (wasInDetail.current) searchInput.current?.focus()
    wasInDetail.current = showDetail
  }, [showDetail])

  async function refresh() {
    const result = await plugin<Catalogue>("script_list")
    setEntries(result.scripts)
    setCanGenerate(result.can_generate)
    setCanUseBoss(result.can_generate_boss)
  }

  useEffect(() => {
    let live = true
    plugin<Catalogue>("script_list").then(
      result => { if (live) { setEntries(result.scripts); setCanGenerate(result.can_generate); setCanUseBoss(result.can_generate_boss) } },
      problem => { if (live) setError((problem as Error).message) },
    )
    return () => { live = false }
  }, [refreshKey])

  async function perform(label: string, operation: () => Promise<void>) {
    setPending(label)
    setError("")
    try {
      await operation()
    } catch (problem) {
      setError((problem as Error).message)
    } finally {
      setPending("")
    }
  }

  function select(next: Detail | null, editing: Bundle | null) {
    setToolId(null)
    setDetail(next)
    setDraft(editing)
    setFunctionIndex(0)
    setParameters({})
    setArgs("{}")
    setRun(null)
    setConfirmDelete(false)
    setBuild(null)
    setBlocked(null)
    setTab("code")
  }

  function updateRoutine(change: Partial<Routine>) {
    if (!draft) return
    setDraft({ ...draft, functions: draft.functions.map((fn, index) => index === functionIndex ? { ...fn, ...change } : fn) })
  }

  async function save() {
    if (!draft) return
    const updated = { ...draft, functions: draft.functions.map((fn, index) => ({
      ...fn, parameters: parameters[index] === undefined ? fn.parameters : parseJson(parameters[index], `los parámetros de «${fn.name || index + 1}»`) as Routine["parameters"],
    })) }
    const saved = await plugin<Omit<Detail, "history">>("script_save", {
      id: detail?.bundle.id, key: detail?.key, expected_revision: detail?.revision ?? 0, bundle: updated,
    })
    setDetail({ ...saved, history: detail?.history ?? [] })
    setDraft(null)
    setParameters({})
    setRun(null)
    await refresh()
  }

  return <div className="flex min-w-0 grow flex-col">
    {!showDetail && <>
    <section aria-label="Lista de plugins" className="min-w-0">
      <div className="catalogue-toolbar">
        <div className="relative w-full sm:max-w-xs sm:flex-1">
          <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" aria-hidden />
          <Input ref={searchInput} className="pl-8" aria-label="Buscar plugins" placeholder="Buscar plugins" value={search} onChange={event => setSearch(event.target.value)} />
        </div>
        <div className="flex flex-wrap gap-2">
          <Button size="sm" disabled={!!pending || !!draft} onClick={() => { setError(""); select(null, newBundle()) }}><Plus /> Nuevo plugin</Button>
          <Button size="sm" variant="outline" disabled={!!pending || !!draft} asChild>
            <label className="cursor-pointer focus-within:ring-2 focus-within:ring-ring">
              <Upload /> Importar
              <input type="file" accept="application/json,.json" className="sr-only" aria-label="Importar plugin" disabled={!!pending || !!draft}
                onChange={event => {
                  const file = event.currentTarget.files?.[0]
                  event.currentTarget.value = ""
                  if (file) void perform("Importando…", async () => {
                    if (file.size > 256 * 1024) throw new Error("El archivo supera los 256 KiB.")
                    select(null, importedBundle(parseJson(await file.text(), "el archivo del plugin")))
                  })
                }} />
            </label>
          </Button>
        </div>
      </div>
      <div className="grid gap-2 border-b bg-background/30 p-3 sm:grid-cols-2 sm:px-4">
        {(["ca2web", "ca2web_boss"] as const).map(builder => <Button key={builder} size="sm" variant="outline"
          aria-label={`Construir con ${builderNames[builder]}`}
          className="h-auto min-h-12 min-w-0 justify-start gap-3 border-border py-2 text-left whitespace-normal"
          disabled={!!pending || !!draft || !!build} onClick={() => {
          setError("")
          select(null, null)
          setBuild({ id: "", objective: "", builder })
          void perform("Consultando " + builderNames[builder] + "…", refresh)
        }}><Hammer className="text-primary" />
          <span className="grid min-w-0 flex-1 gap-0.5">
            <span>Construir con {builderNames[builder]}</span>
            <span className="subtle font-sans text-xs font-normal">{builder === "ca2web" ? "Una función concreta" : "Varias funciones para un objetivo"}</span>
          </span>
          <ChevronRight className="subtle" />
        </Button>)}
      </div>
      <div className="divide-y">
      {visible.map(item => <button key={item.kind + item.id} type="button" disabled={!!pending || !!draft}
        className="flex w-full items-center gap-3 px-3 py-2.5 text-left hover:bg-muted focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring disabled:opacity-50 sm:px-4"
        onClick={() => {
          if (item.kind === "tool") {
            setError("")
            select(null, null)
            setToolId(item.id)
          } else {
            void perform("Abriendo…", async () => select(await plugin<Detail>("script_get", { id: item.id }), null))
          }
        }}>
        <span className="icon-tile shrink-0">{item.kind === "tool" ? <Camera size={16} /> : <Globe2 size={16} />}</span>
        <span className="min-w-0 flex-1">
          <span className="block truncate text-sm font-medium">{item.name}</span>
          <span className="block truncate text-xs text-muted-foreground">{item.subtitle}</span>
        </span>
        {item.kind === "tool"
          ? <Status label={item.available ? "Disponible" : "No disponible"} tone={item.available ? "good" : "neutral"} />
          : <span className="text-xs text-muted-foreground">{item.function_count} {item.function_count === 1 ? "función" : "funciones"}</span>}
        <ChevronRight className="size-4 shrink-0 text-muted-foreground" aria-hidden />
      </button>)}
      </div>
      {!visible.length && <Empty icon={Plug} title={query ? "Sin coincidencias" : "Sin plugins"}
        description={query ? undefined : "Crea un plugin o importa uno existente."}
        action={query && <Button size="sm" variant="outline" onClick={() => { setSearch(""); searchInput.current?.focus() }}>Limpiar filtro</Button>} />}
    </section>
    </>}
    {error && <Alert className="m-3 w-auto" variant="destructive"><AlertDescription>{error}</AlertDescription></Alert>}
    {showDetail && <section ref={detailPanel} tabIndex={-1} className="min-w-0 grow outline-none">
      {!build && !draft && <div className="border-b px-3 py-2">
        <Button ref={backButton} size="sm" variant="ghost" disabled={!!pending} onClick={() => { setError(""); select(null, null) }}>
          <ArrowLeft /> Volver a la lista
        </Button>
      </div>}
      {build ? <form className="mx-auto grid max-w-3xl gap-5 p-5 sm:py-8" onSubmit={event => {
        event.preventDefault()
        void perform(builderNames[build.builder] + " está trabajando…", async () => {
          setBlocked(null)
          const result = await plugin<{ status: string; generation: Generation } & Partial<Detail>>(
            build.builder === "ca2web_boss" ? "script_generate_boss" : "script_generate",
            { id: build.id, objective: build.objective },
          )
          if (result.status === "saved" && result.bundle && result.key && result.revision) {
            select({ bundle: result.bundle, key: result.key, revision: result.revision, history: [], generation: result.generation }, null)
            await refresh()
          } else {
            setBlocked(result.generation)
          }
        })
      }}>
        <div className="grid gap-1">
          <h3 className="text-lg font-semibold tracking-tight">Construir con {builderNames[build.builder]}</h3>
          <p className="text-sm text-muted-foreground">{builderPurpose[build.builder]}</p>
        </div>
        {!canBuild && <p className="text-sm text-muted-foreground">
          Activa {build.builder === "ca2web_boss" ? "Ca2Web Boss y Ca2Web" : "Ca2Web"} en Empleados con permiso de control de aplicaciones.
        </p>}
        {!browserEnabled && <p className="text-sm text-muted-foreground">Habilita Gennie Web para explorar el sitio.</p>}
        <div className="field"><Label htmlFor="build-script-id">Identificador</Label>
          <Input id="build-script-id" required pattern="[a-z][a-z0-9_]{0,63}" disabled={!!pending}
            value={build.id} onChange={event => setBuild({ ...build, id: event.target.value })} />
          <p className="subtle text-xs">Empieza con una letra minúscula. Usa hasta 64 letras de la a a la z, números o guiones bajos.</p>
        </div>
        <div className="field"><Label htmlFor="build-script-objective">Qué debe hacer el plugin</Label>
          <Textarea id="build-script-objective" rows={5} required maxLength={8000} disabled={!!pending}
            value={build.objective} onChange={event => setBuild({ ...build, objective: event.target.value })} /></div>
        {blocked && <Alert variant="destructive"><AlertDescription>
          <p>{blocked.check.detail || blocked.analysis.analysis}</p>
          <FunctionResults functions={blocked.functions} />
        </AlertDescription></Alert>}
        <div className="flex flex-wrap gap-2">
          <Button size="sm" type="submit" disabled={!!pending || !browserEnabled || !canBuild}><Hammer /> Construir y guardar</Button>
          <Button size="sm" type="button" variant="ghost" disabled={!!pending} onClick={() => select(null, null)}>Cancelar</Button>
          <BuilderTraceButtons builder={build.builder} onTrace={setTraceBuilder} />
        </div>
      </form> : selectedTool ? <>
        <div className="flex flex-wrap items-start justify-between gap-3 border-b px-4 py-3">
          <div className="min-w-0">
            <h3 className="text-base font-semibold">{selectedTool.name}</h3>
            <p className="mt-1 text-sm text-muted-foreground">{selectedTool.description}</p>
          </div>
          <Status label={selectedTool.available ? "Disponible" : "No disponible"} tone={selectedTool.available ? "good" : "neutral"} />
        </div>
        <p className="p-4 text-sm text-muted-foreground">{selectedTool.requirement}</p>
      </> : bundle && <>
          <div className="flex flex-wrap items-start justify-between gap-3 border-b px-4 py-3">
            <div className="min-w-0">
              <h3 className="truncate text-base font-semibold">{bundle.name || "Nuevo plugin"}</h3>
              <p className="mono-data truncate text-xs text-muted-foreground">{bundle.origin || "lab-js-v1"}{detail ? " · Revisión " + detail.revision : ""}</p>
              {bundle.description && !draft && <p className="mt-1 text-sm text-muted-foreground">{bundle.description}</p>}
            </div>
            <div className="flex flex-wrap gap-2">
              {draft ? <>
                <Button size="sm" variant="ghost" disabled={!!pending} onClick={() => { setDraft(null); setError(""); setParameters({}); setFunctionIndex(0) }}>Cancelar</Button>
                <Button size="sm" disabled={!!pending} onClick={() => void perform("Guardando…", save)}><Save /> Guardar</Button>
              </> : <>
                <Button size="sm" variant="outline" disabled={!!pending} onClick={() => { setDraft(bundle); setTab("code"); setError("") }}>Editar</Button>
                <Button size="sm" variant="outline" disabled={!!pending} onClick={() => download(bundle)}><Download /> Exportar</Button>
                <Button size="sm" variant="ghost" disabled={!!pending} aria-label="Eliminar plugin" onClick={() => setConfirmDelete(true)}><Trash2 /></Button>
              </>}
            </div>
          </div>
          {detail?.generation && !draft && <details className="border-b px-4 py-2">
            <summary className="cursor-pointer text-sm">Comprobación de {builderNames[detail.generation.builder ?? "ca2web"]} · {checkLabels[detail.generation.check.status] ?? detail.generation.check.status}</summary>
            <p className="mt-2 text-sm text-muted-foreground">{detail.generation.check.detail}</p>
            {detail.generation.check.status === "match" && <p className="mt-1 text-sm text-muted-foreground">La comprobación cubre los argumentos y la vista usados al construir el plugin. Para otros casos, consulta Probar e Historial.</p>}
            {detail.generation.analysis.analysis && <p className="mt-2 whitespace-pre-wrap text-sm text-muted-foreground">{detail.generation.analysis.analysis}</p>}
            <p className="mono-data mt-1 text-xs text-muted-foreground">{detail.generation.model} · {duration(detail.generation.duration_ms)}</p>
            <TrialResults trials={detail.generation.trials} />
            <div className="mt-2 flex flex-wrap gap-2"><BuilderTraceButtons builder={detail.generation.builder ?? "ca2web"} onTrace={setTraceBuilder} /></div>
            <FunctionResults functions={detail.generation.functions} />
          </details>}
          {confirmDelete && detail && <div className="flex flex-wrap items-center gap-2 border-b bg-danger-panel px-4 py-3 text-sm wrap-anywhere">
            <span>¿Eliminar {detail.bundle.name} y su historial?</span>
            <Button size="sm" variant="destructive" disabled={!!pending} onClick={() => void perform("Eliminando…", async () => {
              await plugin("script_delete", { id: detail.bundle.id, key: detail.key, expected_revision: detail.revision })
              select(null, null)
              await refresh()
            })}>Eliminar</Button>
            <Button size="sm" variant="ghost" disabled={!!pending} onClick={() => setConfirmDelete(false)}>Cancelar</Button>
          </div>}
          {draft && <div className="grid gap-3 border-b p-4 sm:grid-cols-2">
            {(["name", "id", "origin", "description"] as const).map((key, index) => <div key={key} className="grid min-w-0 gap-1">
              <Label htmlFor={"script-" + key}>{["Nombre", "Identificador", "Origen", "Descripción"][index]}</Label>
              <Input id={"script-" + key} disabled={!!pending || (key === "id" && !!detail)} value={draft[key]}
                placeholder={key === "origin" ? "https://example.com" : undefined}
                onChange={event => setDraft({ ...draft, [key]: event.target.value })} />
            </div>)}
          </div>}
          <Tabs value={tab} onValueChange={setTab} className="gap-0">
            <div className="flex flex-wrap items-center gap-3 border-b px-4 py-2">
              <TabsList className="h-auto flex-wrap" variant="line">
                <TabsTrigger value="code">Código</TabsTrigger>
                <TabsTrigger value="manifest">Manifiesto</TabsTrigger>
                <TabsTrigger value="run" disabled={!!draft}>Probar</TabsTrigger>
                <TabsTrigger value="history" disabled={!!draft}>Historial</TabsTrigger>
              </TabsList>
              {bundle.functions.length > 0 && <Select aria-label="Función del plugin" className="sm:ml-auto sm:max-w-64" value={String(functionIndex)}
                disabled={!!pending} onValueChange={value => { setFunctionIndex(Number(value)); setArgs("{}"); setRun(null) }}
                options={bundle.functions.map((fn, index) => ({ value: String(index), label: fn.name || "Función sin nombre" }))} />}
            </div>
            <TabsContent value="code" className="grid gap-3 p-4">
              {draft && <div className="flex flex-wrap gap-2">
                <Button size="sm" variant="outline" disabled={!!pending} onClick={() => {
                  setDraft({ ...draft, functions: [...draft.functions, newRoutine("")] })
                  setFunctionIndex(draft.functions.length)
                }}><Plus /> Añadir función</Button>
                {draft.functions.length > 1 && <Button size="sm" variant="ghost" disabled={!!pending} onClick={() => {
                  setDraft({ ...draft, functions: draft.functions.filter((_, index) => index !== functionIndex) })
                  setParameters(Object.fromEntries(Object.entries(parameters).filter(([index]) => Number(index) !== functionIndex)
                    .map(([index, value]) => [Number(index) > functionIndex ? Number(index) - 1 : Number(index), value])))
                  setFunctionIndex(0)
                }}>Quitar función</Button>}
              </div>}
              {routine && (draft ? <>
                <div className="grid gap-3 sm:grid-cols-2">
                  <div className="grid gap-1"><Label htmlFor="routine-name">Nombre de la función</Label>
                    <Input id="routine-name" disabled={!!pending} value={routine.name} onChange={event => updateRoutine({ name: event.target.value })} /></div>
                  <div className="grid gap-1"><Label htmlFor="routine-description">Descripción de la función</Label>
                    <Input id="routine-description" disabled={!!pending} value={routine.description} onChange={event => updateRoutine({ description: event.target.value })} /></div>
                </div>
                <div className="grid gap-1"><Label htmlFor="routine-parameters">Parámetros JSON</Label>
                  <Textarea id="routine-parameters" className="font-mono" rows={3} disabled={!!pending}
                    value={parameters[functionIndex] ?? JSON.stringify(routine.parameters, null, 2)}
                    onChange={event => setParameters({ ...parameters, [functionIndex]: event.target.value })} /></div>
                <div className="grid gap-1"><Label htmlFor="routine-code">JavaScript</Label>
                  <Textarea id="routine-code" className="min-h-48 font-mono" spellCheck={false} disabled={!!pending}
                    value={routine.source} onChange={event => updateRoutine({ source: event.target.value })} /></div>
              </> : <>
                <p className="text-sm text-muted-foreground">{routine.description}</p>
                <pre className="max-h-[55vh] overflow-auto rounded-lg border bg-muted/30 p-4 text-xs"><code>{routine.source}</code></pre>
              </>)}
            </TabsContent>
            <TabsContent value="manifest" className="p-4">
              <pre className="max-h-[55vh] overflow-auto rounded-lg border bg-muted/30 p-4 text-xs">{JSON.stringify({
                ...bundle, functions: bundle.functions.map(fn => ({ name: fn.name, description: fn.description, parameters: fn.parameters, monitoring: fn.monitoring, language: "javascript" })),
              }, null, 2)}</pre>
            </TabsContent>
            <TabsContent value="run" className="grid gap-3 p-4">
              {!browserEnabled && <p className="text-sm text-muted-foreground">Habilita Gennie Web para ejecutar la prueba.</p>}
              <div className="grid gap-1"><Label htmlFor="script-arguments">Argumentos JSON</Label>
                <Textarea id="script-arguments" className="font-mono" rows={4} disabled={!!pending} value={args} onChange={event => setArgs(event.target.value)} /></div>
              <Button size="sm" className="justify-self-start" disabled={!browserEnabled || !!pending || !routine || !detail}
                onClick={() => detail && routine && void perform("Ejecutando…", async () => {
                  setRun(null)
                  const result = await plugin<RunResult>("script_run", { id: detail.bundle.id, key: detail.key,
                    expected_revision: detail.revision, function: routine.name, arguments: parseJson(args, "los argumentos de la prueba") })
                  setRun(result)
                  setDetail(await plugin<Detail>("script_get", { id: detail.bundle.id }))
                })}><Play /> Ejecutar rutina guardada</Button>
              {run && <>
                <div className="flex flex-wrap items-center gap-2"><Status label={run.truncated ? runLabels.incomplete : runLabels[run.status] ?? run.status} tone={run.truncated ? "neutral" : run.status === "ok" ? "good" : "error"} />
                  <span className="mono-data">Rev. {run.revision} · {duration(run.duration_ms)}</span></div>
                {run.error ? <Alert variant="destructive"><AlertDescription>{run.error}</AlertDescription></Alert>
                  : <pre className="max-h-[42vh] overflow-auto rounded-lg border bg-muted/30 p-4 text-xs">{JSON.stringify(run.data, null, 2)}</pre>}
                {run.activity.length > 0 && <details><summary className="cursor-pointer text-sm">Actividad del navegador</summary>
                  <ul className="mt-2 grid gap-1 text-xs text-muted-foreground">{run.activity.map((entry, index) => <li key={index}>{entry}</li>)}</ul></details>}
              </>}
            </TabsContent>
            <TabsContent value="history" className="divide-y px-4">
              {!detail?.history.length ? <p className="py-3 text-sm text-muted-foreground">Aún no hay ejecuciones.</p>
                : detail.history.map(item => <div key={item.id} className="flex flex-wrap items-center gap-x-3 gap-y-1 py-3 text-sm">
                  <span className="font-medium">{item.function}</span><span className="text-muted-foreground">Rev. {item.revision}</span>
                  <time className="text-muted-foreground" dateTime={item.started_at}>{new Date(item.started_at).toLocaleString()}</time>
                  <span className="mono-data ml-auto">{duration(item.duration_ms)}</span>
                  <Status label={runLabels[item.status] ?? item.status} tone={item.status === "ok" ? "good" : "neutral"} />
                </div>)}
            </TabsContent>
          </Tabs>
        </>}
    </section>}
    {pending && <p className="px-4 pb-3 text-sm text-muted-foreground" role="status">{pending}</p>}
    {traceBuilder && <EmployeeTraces key={traceBuilder} id={traceBuilder} name={builderNames[traceBuilder]} onClose={() => setTraceBuilder(null)} />}
  </div>
}
