import type { AssistantChat } from "./bridge"
import { useEffect, useState } from "react"
import { Boxes, CheckCircle2, ClipboardCheck, ClipboardList, Download, Eye, Globe2, Hammer, History, EyeOff, Network, Pencil, Play, Plug, PlugZap, Plus, RefreshCw, RotateCcw, Save, Square, Unplug, Upload, UserPlus, Users, Wrench } from "lucide-react"
import { Alert, AlertDescription } from "@/components/ui/alert"
import { Button } from "@/components/ui/button"
import { Select } from "@/components/ui/select"
import { Card } from "@/components/ui/card"
import { CheckboxField } from "@/components/ui/checkbox"
import { Skeleton } from "@/components/ui/skeleton"
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { type Employee, type EmployeeCatalogue, type McpSource, type PluginCatalogue, request } from "./bridge"
import { Empty, Status, type Tone } from "./overview"
import { ActionMenu, RowActions, type RowAction } from "./row-actions"
import { SourceLogo, webLogo } from "./source-logo"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Textarea } from "@/components/ui/textarea"
import { BrowserDebug } from "./browser-debug"
import { downloadPlugin, PluginImport } from "./plugin-transfer"

function useCatalogue<T>(kind: "plugins" | "employees") {
  const [data, setData] = useState<T>()
  const [error, setError] = useState("")
  const [loading, setLoading] = useState(true)
  const [revision, setRevision] = useState(0)
  useEffect(() => {
    let current = true
    setLoading(true)
    request<T>({ action: kind }).then(
      value => { if (current) { setData(value); setError(""); setLoading(false) } },
      error => { if (current) { setError(error.message); setLoading(false) } },
    )
    return () => { current = false }
  }, [kind, revision])
  return { data, error, loading, reload: () => setRevision(n => n + 1) }
}

const pluginStatus: Record<string, [string, Tone]> = {
  completed: ["Completado", "good"], running: ["En curso", "open"], queued: ["En cola", "neutral"],
  failed: ["Fallido", "error"], cancelled: ["Cancelado", "neutral"], waiting_user: ["Espera intervención", "warn"],
  interrupted: ["Interrumpido", "warn"], blocked: ["Bloqueado", "error"], verified: ["Verificado", "good"],
}
const roles: Record<string, string> = { bot: "Asistente", helper: "Constructor", guide: "Guía" }

export function Plugins({ browserEnabled, diagnosticsAllowed, busy, onBrowser, activeChat }: {
  browserEnabled: boolean; diagnosticsAllowed: boolean; busy: boolean; onBrowser: () => void; activeChat: string | null
}) {
  const { data, error, loading, reload } = useCatalogue<PluginCatalogue>("plugins")
  const [detail, setDetail] = useState<{ label: string; description: string; website?: string; plugin?: string; pluginRevision?: number; job?: number; attempt?: number } | null>(null)
  const [mcp, setMcp] = useState<McpSource | null>(null)
  const [operationError, setOperationError] = useState("")
  const [pending, setPending] = useState(false)
  const [importOpen, setImportOpen] = useState(false)
  const [imported, setImported] = useState("")
  const [editor, setEditor] = useState<{ title: string; text: string; save: (value: unknown) => Record<string, unknown>; showResult?: boolean } | null>(null)
  const [pluginTools, setPluginTools] = useState<{ id: string; label: string; revision: number; origin?: string; functions: string[] } | null>(null)
  async function change(change: Record<string, unknown>, refresh = true, showError = true) {
    setPending(true)
    setOperationError("")
    try {
      const result = await request<Record<string, unknown>>({ action: "plugin_change", change })
      if (refresh) reload()
      return result
    } catch (error) {
      if (showError) setOperationError((error as Error).message)
      throw error
    } finally {
      setPending(false)
    }
  }
  async function exportPlugin(id: string, revision: number) {
    try {
      const result = await change({ action: "export", plugin_id: id, expected_revision: revision }, false)
      downloadPlugin(result.package)
    } catch (error) {
      setOperationError((error as Error).message)
    }
  }
  async function openSource(id: string) {
    try {
      const result = await change({ action: "mcp_get", server_id: id }, false)
      setMcp(result.server as McpSource)
    } catch { /* El error se muestra en el catálogo. */ }
  }
  function editSource(source: McpSource | null) {
    setEditor({ title: source ? "Editar fuente MCP" : "Nueva fuente MCP",
      text: JSON.stringify(source?.specification ?? { id: "", name: "", connection: { type: "stdio", command: "", args: [], env_vars: [] }, timeout_seconds: 30 }, null, 2),
      save: specification => ({ action: "mcp_save", specification, expected_revision: source?.revision ?? 0 }),
    })
  }
  function operation(title: string, action: string, defaults: Record<string, unknown>, fixed: Record<string, unknown>) {
    setMcp(null)
    setPluginTools(null)
    setOperationError("")
    setEditor({ title, text: JSON.stringify(defaults, null, 2),
      save: value => ({ ...(value as Record<string, unknown>), ...fixed, action }), showResult: true })
  }
  const plugins = data?.plugins ?? []
  const jobs = (data?.jobs ?? []).filter(job => !job.hidden &&
    (job.state !== "completed" || data?.catalogue_status !== "ready" || !data.plugins || plugins.some(plugin => plugin.manifest.id === job.plugin_id)))
  const webAvailable = data?.catalogue_status === "ready"

  return <div className="grid gap-4">
    {(error || operationError) && <Alert variant="destructive"><AlertDescription>{error || operationError}</AlertDescription></Alert>}
    <Card className="surface">
      <div className="surface-header">
        <h2 className="section-title"><Boxes size={15} className="subtle" /> Catálogo</h2>
        <div className="flex gap-2">
          {browserEnabled && <Button size="sm" variant="outline" disabled={busy} onClick={onBrowser}><Globe2 /> Gennie Web</Button>}
          <Button variant="ghost" size="icon-sm" disabled={loading} onClick={reload} aria-label="Actualizar plugins"><RefreshCw /></Button>
        </div>
      </div>
      {loading && !data ? <Skeleton className="m-4 h-29" /> : data && <Tabs defaultValue="web" className="gap-0">
        <div className="border-b p-2"><TabsList className="h-auto max-w-full flex-wrap justify-start"><TabsTrigger value="web"><Globe2 /> Web</TabsTrigger><TabsTrigger value="mcp"><Network /> Fuentes MCP</TabsTrigger><TabsTrigger value="builds"><Hammer /> Construcciones</TabsTrigger></TabsList></div>
        <TabsContent value="web">
          {webAvailable && <div className="border-b px-4 py-2">
            <Button size="sm" variant="outline" disabled={pending} onClick={() => { setImported(""); setOperationError(""); setImportOpen(true) }}><Upload /> Importar plugin</Button>
            {imported && <p role="status" className="mt-2 text-sm text-muted-foreground">{imported}</p>}
          </div>}
          {!webAvailable ? <Empty icon={Globe2} title="Catálogo web no disponible" description="Actualiza el catálogo para comprobar su estado." />
            : !plugins.length ? <Empty icon={Globe2} title="Sin plugins web publicados" description="Puedes pedir a Gennie que prepare uno desde el chat." />
            : <div className="divide-y">{plugins.map(({ manifest, revision, verified }) => {
              const label = manifest.name || manifest.title || manifest.display_name || manifest.id
              const needsVerification = manifest.functions?.some(fn => verified?.[fn.name]?.revision !== revision)
              const open = () => {
                setOperationError("")
                setDetail({ label, description: manifest.description ?? "", website: manifest.origin ?? "", plugin: manifest.id, pluginRevision: revision })
              }
              const actions: RowAction[] = [
                { label: "Funciones", icon: Wrench, disabled: pending, run: () => setPluginTools({
                  id: manifest.id, label, revision, origin: manifest.origin, functions: manifest.functions?.map(item => item.name) ?? [],
                }) },
                { label: "Ver intentos", icon: History, disabled: pending, run: async () => {
                  try {
                    const result = await change({ action: "web_attempts", plugin_id: manifest.id, after: null }, false)
                    setDetail({ label: "Intentos web", description: JSON.stringify(result, null, 2) })
                  } catch { /* El aviso permanece visible. */ }
                } },
                { label: "Editar", icon: Pencil, disabled: pending, run: () => setEditor({
                  title: "Editar manifiesto", text: JSON.stringify(manifest, null, 2),
                  save: value => ({ action: "save", manifest: { ...(value as Record<string, unknown>), id: manifest.id }, expected_revision: revision }),
                }) },
                { label: "Exportar plugin", icon: Download, disabled: pending, run: () => exportPlugin(manifest.id, revision) },
                { label: "Eliminar plugin", disabled: pending || !revision, confirm: {
                  description: `Se retirará «${label}» del catálogo web.`,
                  run: async () => {
                    await change({ action: "delete", plugin_id: manifest.id, expected_revision: revision })
                    return true
                  },
                } },
              ]
              return <RowActions key={manifest.id} label={label} actions={actions} onOpen={open}>{control =>
                <div className="flex items-center gap-2 px-3 py-1">
                  <Button variant="ghost" className="h-auto min-h-10 min-w-0 flex-1 justify-start gap-3 px-2 hover:bg-transparent" onClick={open}>
                    <SourceLogo source={webLogo(manifest.origin)} name={label} />
                    <span className="min-w-0 flex-1 truncate text-left">{label}</span><Status label={needsVerification ? "Por verificar" : "Publicado"} tone={needsVerification ? "warn" : "good"} />
                  </Button>
                  {control}
                </div>
              }</RowActions>
            })}</div>}
        </TabsContent>
        <TabsContent value="mcp">
          <div className="border-b px-4 py-2"><Button size="sm" variant="outline" onClick={() => editSource(null)}><Plus /> Añadir fuente MCP</Button></div>
          {!data.mcp_sources?.length ? <Empty icon={Network} title="Sin fuentes MCP configuradas" />
            : <div className="divide-y">{data.mcp_sources.map(item => {
              const source = item.server ?? item
              const label = source.label || source.name || source.id
              const open = () => void openSource(source.id)
              return <RowActions key={source.id} label={label} onOpen={pending ? undefined : open} actions={[
                { label: "Gestionar", icon: Wrench, disabled: pending, run: open },
                { label: "Eliminar fuente", disabled: pending || !source.revision, confirm: {
                  description: `Se retirará «${label}» de las fuentes MCP.`,
                  run: async () => {
                    await change({ action: "mcp_delete", server_id: source.id, expected_revision: source.revision })
                    return true
                  },
                } },
              ]}>{control =>
                <div className="flex items-center gap-2 px-3 py-1">
                  <Button variant="ghost" className="h-auto min-h-10 min-w-0 flex-1 justify-start gap-3 px-2 hover:bg-transparent" disabled={pending} onClick={open}>
                    <span className="icon-tile"><Network size={16} /></span>
                    <span className="min-w-0 flex-1 truncate text-left">{label}</span>
                    <Status label={source.enabled === false ? "Desactivada" : "Configurada"} />
                  </Button>
                  {control}
                </div>
              }</RowActions>
            })}</div>}
        </TabsContent>
        <TabsContent value="builds">
          {webAvailable && <div className="border-b px-4 py-2"><Button size="sm" variant="outline" disabled={pending} onClick={() => {
            const requestKey = crypto.randomUUID()
            setEditor({ title: "Solicitar construcción", text: JSON.stringify({ plugin_id: "", origin: "", objective: "" }, null, 2),
              save: value => ({ action: "build", trigger_conversation_id: activeChat === null ? null : Number(activeChat),
                request: { ...(value as Record<string, unknown>), request_key: requestKey } }),
            })
          }}><Hammer /> Construir plugin web</Button></div>}
          {!jobs.length ? <Empty icon={Boxes} title="Sin construcciones visibles" />
            : <Table><TableHeader><TableRow><TableHead className="pl-4">Plugin</TableHead><TableHead>Estado</TableHead><TableHead className="w-12"><span className="sr-only">Acciones</span></TableHead></TableRow></TableHeader>
              <TableBody>{jobs.map(job => {
                const [label, tone] = pluginStatus[job.state] ?? [job.state, "neutral"]
                const job_id = Number(job.id)
                const attempt = job.state === "waiting_user" ? job.web_pending?.attempts?.find(item =>
                  item.state === "uncertain" && item.candidate_id === `job_${job_id}`)?.id : undefined
                const open = () => setDetail({ label: job.plugin_id, description: `Construcción ${job_id}`, website: job.origin ?? "", plugin: job.plugin_id, job: job_id, attempt })
                const actions: RowAction[] = [
                  { label: "Ver trabajo", icon: Eye, disabled: pending, run: open },
                  { label: "Detalles del trabajo", icon: ClipboardList, disabled: pending, run: async () => {
                    try {
                      const result = await change({ action: "get_job", job_id }, false)
                      setDetail({ label: job.plugin_id, description: JSON.stringify(result, null, 2), website: job.origin ?? "" })
                    } catch { /* El aviso permanece visible. */ }
                  } },
                ]
                if (["running", "queued", "waiting_user", "interrupted", "blocked"].includes(job.state)) {
                  actions.push({ label: "Cancelar trabajo", icon: Square, disabled: pending, run: () => void change({ action: "cancel", job_id }).catch(() => {}) })
                }
                if (["waiting_user", "interrupted", "blocked"].includes(job.state)) {
                  actions.push({ label: "Continuar", icon: Play, disabled: pending, run: () => void change({ action: "resume", job_id }).catch(() => {}) })
                }
                if (job.state === "waiting_user") {
                  actions.push({ label: "Abrir acceso web", icon: Globe2, disabled: pending, run: () => void change({ action: "connect", job_id }, false).catch(() => {}) })
                }
                for (const attempt of job.web_pending?.attempts ?? []) {
                  if (attempt.candidate_id !== `job_${job_id}` || attempt.state !== "uncertain" || attempt.active) continue
                  const identity = { plugin_id: job.plugin_id, attempt_id: attempt.id, expected_revision: attempt.source_revision }
                  actions.push({ label: `Resolver intento web ${attempt.id}`, icon: ClipboardCheck, disabled: pending, run: () =>
                    operation("Resolver intento web", "web_reconcile", { resolution: "" }, identity) })
                  actions.push({ label: `Cerrar intento ${attempt.id} sin confirmación`, icon: Square, disabled: pending, confirm: {
                    description: "El resultado quedará registrado como desconocido. La construcción podrá continuar por otras vías autorizadas.",
                    run: async () => {
                      await change({ ...identity, action: "web_close_unconfirmed" })
                      return true
                    },
                  } })
                }
                actions.push({ label: "Revisar mensaje", icon: ClipboardList, disabled: pending, run: () =>
                  operation("Revisar mensaje del constructor", "review_builder_message", { message_id: 0, resolution: "" }, { job_id }) })
                if (job.state === "cancelled") {
                  actions.push({ label: "Ocultar", icon: EyeOff, disabled: pending, run: () => void change({ action: "hide_cancelled_job", job_id }).catch(() => {}) })
                }
                return <RowActions key={job.id} label={job.plugin_id} actions={actions} onOpen={pending ? undefined : open}>{control =>
                  <TableRow>
                    <TableCell className="py-1 pl-2">
                      <Button variant="ghost" className="h-auto min-h-10 justify-start gap-2 px-2 hover:bg-transparent" disabled={pending} onClick={open}>
                        <SourceLogo source={webLogo(job.origin)} name={job.plugin_id} />{job.plugin_id}
                      </Button>
                    </TableCell>
                    <TableCell><Status label={label} tone={tone} /></TableCell>
                    <TableCell className="text-right">{control}</TableCell>
                  </TableRow>
                }</RowActions>
              })}</TableBody>
            </Table>}
        </TabsContent>
      </Tabs>}
    </Card>
    {importOpen && <PluginImport existingIds={plugins.map(plugin => plugin.manifest.id)} onClose={() => setImportOpen(false)}
      onImport={async (portable, id) => {
        await change({ action: "import", package: portable, new_id: id }, true, false)
        setImported(`Plugin importado como «${id}».`)
        setImportOpen(false)
      }} />}
    <Dialog open={!!detail} onOpenChange={open => { if (!open) setDetail(null) }}>
      {detail && <DialogContent className={detail.plugin && diagnosticsAllowed ? "max-h-[90dvh] overflow-y-auto p-3 sm:max-w-5xl sm:p-5" : undefined}>
        <DialogHeader className="flex-row items-start gap-3 pr-8 text-left">
          {detail.website !== undefined && <SourceLogo source={webLogo(detail.website)} name={detail.label} size="size-10 rounded-lg text-xl" />}
          <div className="grid min-w-0 gap-2">
            <DialogTitle className="break-words">{detail.label}</DialogTitle>
            <DialogDescription className="max-h-[65vh] overflow-auto break-words whitespace-pre-wrap">{detail.description || detail.plugin}</DialogDescription>
          </div>
        </DialogHeader>
        {detail.pluginRevision !== undefined && <div className="grid gap-2">
          <Button size="sm" variant="outline" className="w-fit" disabled={pending}
            onClick={() => {
              if (detail.plugin && detail.pluginRevision !== undefined) void exportPlugin(detail.plugin, detail.pluginRevision)
            }}><Download /> Exportar plugin</Button>
          {operationError && <p role="alert" className="text-sm text-destructive">{operationError}</p>}
        </div>}
        {detail.plugin && diagnosticsAllowed && <BrowserDebug key={`${detail.plugin}:${detail.job ?? ""}`} plugin={detail.plugin} job={detail.job} attempt={detail.attempt} />}
      </DialogContent>}
    </Dialog>
    <Dialog open={!!pluginTools} onOpenChange={open => { if (!open) setPluginTools(null) }}>
      {pluginTools && <DialogContent>
        <DialogHeader className="flex-row items-start gap-4 pr-6 text-left">
          <SourceLogo source={webLogo(pluginTools.origin)} name={pluginTools.label} size="size-18 rounded-xl text-2xl" />
          <div className="grid min-w-0 gap-2">
            <DialogTitle>{pluginTools.label}</DialogTitle>
            <DialogDescription>Prueba funciones explícitamente o registra el resultado observado de un intento.</DialogDescription>
          </div>
        </DialogHeader>
        <div className="flex flex-wrap gap-2">
          <ActionMenu label="Probar función" icon={Wrench} actions={[
            { label: "Preparar función", icon: ClipboardList, run: () => operation("Preparar función", "prepare",
              { function_name: pluginTools.functions[0] ?? "", arguments: {} }, { plugin_id: pluginTools.id, expected_revision: pluginTools.revision }) },
            { label: "Verificar función", icon: CheckCircle2, run: () => operation("Verificar función", "verify",
              { function_name: pluginTools.functions[0] ?? "", arguments: {} }, { plugin_id: pluginTools.id, expected_revision: pluginTools.revision }) },
            { label: "Ejecutar función", icon: Play, run: () => operation("Ejecutar función", "run",
              { function_name: pluginTools.functions[0] ?? "", arguments: {} }, { plugin_id: pluginTools.id, expected_revision: pluginTools.revision }) },
          ]} />
          <ActionMenu label="Intentos web" icon={History} actions={[
            { label: "Resolver intento", icon: ClipboardCheck, run: () => operation("Resolver intento web", "web_reconcile",
              { attempt_id: 0, expected_revision: 0, resolution: "" }, { plugin_id: pluginTools.id }) },
            { label: "Cerrar intento sin confirmación", icon: Square, run: () => operation("Cerrar intento sin confirmación", "web_close_unconfirmed",
              { attempt_id: 0, expected_revision: 0 }, { plugin_id: pluginTools.id }) },
          ]} />
        </div>
      </DialogContent>}
    </Dialog>
    <Dialog open={!!mcp} onOpenChange={open => { if (!open) setMcp(null) }}>
      {mcp && <DialogContent className="max-h-[85vh] overflow-auto">
        <DialogHeader className="flex-row items-center gap-4 pr-6 text-left">
          <span className="icon-tile size-14 shrink-0"><Network size={24} /></span>
          <div className="grid min-w-0 gap-2">
            <DialogTitle>{mcp.label || mcp.name || mcp.id}</DialogTitle>
            <DialogDescription>Conexión y herramientas permitidas.</DialogDescription>
          </div>
        </DialogHeader>
        <CheckboxField label="Activar fuente" checked={!!mcp.enabled} disabled={pending}
          onCheckedChange={enabled => setMcp({ ...mcp, enabled })} />
        <Label htmlFor="allowed-tools">Herramientas permitidas (una por línea)</Label>
        <Textarea id="allowed-tools" value={(mcp.allowed_tools ?? []).join("\n")} onChange={event => setMcp({ ...mcp, allowed_tools: event.target.value.split("\n") })} />
        {operationError && <p role="alert" className="text-destructive">{operationError}</p>}
        <div className="flex flex-wrap items-center gap-2">
          <ActionMenu label="Conexión" icon={Plug} actions={[
            { label: "Editar conexión", icon: Pencil, disabled: pending, run: () => { editSource(mcp); setMcp(null) } },
            { label: "Conectar", icon: PlugZap, disabled: pending, run: async () => {
              try { await change({ action: "mcp_connect", server_id: mcp.id, expected_revision: mcp.revision }); await openSource(mcp.id) } catch { /* El diálogo muestra el error. */ }
            } },
            { label: "Desconectar", icon: Unplug, disabled: pending, run: async () => {
              try { await change({ action: "mcp_disconnect", server_id: mcp.id }); await openSource(mcp.id) } catch { /* El diálogo muestra el error. */ }
            } },
          ]} />
          <ActionMenu label="Herramientas" icon={Wrench} actions={[
            { label: "Preparar llamada", icon: ClipboardList, disabled: pending || !mcp.enabled, run: () =>
              operation("Preparar llamada MCP", "mcp_prepare", { tool: mcp.allowed_tools?.[0] ?? "", arguments: {} },
                { server_id: mcp.id, expected_revision: mcp.revision }) },
            { label: "Ejecutar herramienta", icon: Play, disabled: pending || !mcp.enabled, run: () =>
              operation("Ejecutar herramienta MCP", "mcp_run", { tool: mcp.allowed_tools?.[0] ?? "", arguments: {} },
                { server_id: mcp.id, expected_revision: mcp.revision }) },
          ]} />
          <ActionMenu label="Intentos" icon={History} actions={[
            { label: "Ver intentos", icon: Eye, disabled: pending, run: async () => {
              try {
                const result = await change({ action: "mcp_attempts", server_id: mcp.id, after: null }, false)
                setMcp(null)
                setDetail({ label: "Intentos MCP", description: JSON.stringify(result, null, 2) })
              } catch { /* El diálogo muestra el error. */ }
            } },
            { label: "Resolver intento", icon: ClipboardCheck, disabled: pending, run: () =>
              operation("Resolver intento MCP", "mcp_reconcile", { attempt_id: 0, resolution: "" },
                { server_id: mcp.id, expected_revision: mcp.revision }) },
          ]} />
        </div>
        <div className="flex justify-end">
          <Button size="sm" disabled={pending} onClick={async () => {
            try {
              await change({ action: "mcp_permissions", server_id: mcp.id, expected_revision: mcp.revision,
                allowed_tools: (mcp.allowed_tools ?? []).map(name => name.trim()).filter(Boolean), enabled: !!mcp.enabled })
              setMcp(null)
            } catch { /* El diálogo muestra el error. */ }
          }}><Save /> Guardar permisos</Button>
        </div>
      </DialogContent>}
    </Dialog>
    <Dialog open={!!editor} onOpenChange={open => { if (!open && !pending) setEditor(null) }}>
      {editor && <DialogContent className="max-h-[85vh] overflow-auto">
        <DialogHeader><DialogTitle>{editor.title}</DialogTitle><DialogDescription>La configuración se valida al guardar.</DialogDescription></DialogHeader>
        <form className="grid gap-3" onSubmit={async event => {
          event.preventDefault()
          try {
            const data = JSON.parse(editor.text)
            if (!data || typeof data !== "object" || Array.isArray(data)) throw new Error("Escribe un objeto JSON.")
            const result = await change(editor.save(data))
            if (editor.showResult) setDetail({ label: editor.title, description: JSON.stringify(result, null, 2) })
            setEditor(null)
          } catch (error) { setOperationError((error as Error).message) }
        }}>
          <Label htmlFor="plugin-config">Configuración JSON</Label>
          <Textarea id="plugin-config" rows={14} className="font-mono" value={editor.text} onChange={event => setEditor({ ...editor, text: event.target.value })} />
          {operationError && <p role="alert" className="text-destructive">{operationError}</p>}
          <div className="flex justify-end">
            <Button size="sm" disabled={pending}>{editor.showResult ? <Play /> : <Save />}{editor.showResult ? editor.title : "Guardar"}</Button>
          </div>
        </form>
      </DialogContent>}
    </Dialog>
  </div>
}

const baseProfiles = ["gennie", "plugin_builder", "proactivity_guide"]

const codexProvider = { value: "codex_chatgpt", label: "Codex · ChatGPT" }
const llmProviders = [
  codexProvider,
  { value: "openai_responses", label: "OpenAI directo" },
  { value: "openrouter_responses", label: "OpenRouter" },
]
const llmModels: Record<string, string[]> = {
  openai_responses: ["gpt-6-luna", "gpt-6.2-sol", "gpt-6.2-astra"],
  openrouter_responses: ["openai/gpt-5.6-sol", "openai/gpt-5.3-codex"],
}
const guideProviders = [
  { value: "openrouter_decisions", label: "OpenRouter" },
  { value: "openai_decisions", label: "OpenAI directo" },
]
const guideModels: Record<string, { value: string; label: string }[]> = {
  openrouter_decisions: [
    { value: "typesafe/jev-1.14", label: "Jev 1.14" },
    { value: "openai/gpt-6-luna-decisions", label: "GPT-6 Luna Decisions" },
  ],
  openai_decisions: [{ value: "gpt-6-luna", label: "GPT-6 Luna" }],
}
const providers = [...llmProviders, ...guideProviders]

const efforts = [
  { value: "low", label: "Bajo" }, { value: "medium", label: "Medio" },
  { value: "high", label: "Alto" }, { value: "xhigh", label: "Muy alto" },
  { value: "max", label: "Máximo" }, { value: "ultra", label: "Ultra" },
]

export function Employees({ assistants }: { assistants: AssistantChat[] }) {
  const { data, error, loading, reload } = useCatalogue<EmployeeCatalogue>("employees")
  const [draft, setDraft] = useState<Employee | null>(null)
  const [creating, setCreating] = useState(false)
  const [pending, setPending] = useState(false)
  const [saveError, setSaveError] = useState("")
  const [avatar, setAvatar] = useState<string | null>(null)
  const [savedAvatar, setSavedAvatar] = useState<string | null>(null)
  const [avatarError, setAvatarError] = useState("")
  const [readingAvatar, setReadingAvatar] = useState(false)
  const providerOptions = creating ? [...llmProviders, ...guideProviders.map(option => ({ ...option, label: `${option.label} · Guía` }))] : draft?.role === "guide" ? guideProviders
    : draft?.role === "bot" || draft?.role === "helper" ? llmProviders : providers
  const modelOptions = draft ? guideModels[draft.provider] : undefined
  const isAssistant = draft?.role === "bot" && !creating
  const assistantId = isAssistant ? draft.id : null
  const avatarRevision = assistants.find(item => item.id === assistantId)?.avatar_revision
  useEffect(() => {
    setSavedAvatar(null)
    if (!assistantId || !avatarRevision) return
    let current = true
    request<string>({ action: "assistant_avatar", assistant: assistantId, revision: avatarRevision }).then(
      image => { if (current) setSavedAvatar(`data:image/png;base64,${image}`) },
      error => { if (current) setAvatarError(error.message) },
    )
    return () => { current = false }
  }, [assistantId, avatarRevision])

  function edit(profile?: Employee) {
    setCreating(!profile)
    setAvatar(null)
    setAvatarError("")
    setSaveError("")
    setDraft(profile ?? {
      id: "", name: "", role: "helper", revision: 1, enabled: true, provider: "codex_chatgpt",
      model: "", effort: "medium", instructions: "", personality: "", read_files: false,
      write_files: false, run_commands: false, local_actions: false,
    })
  }
  async function save() {
    if (!draft || readingAvatar) return
    setPending(true)
    setSaveError("")
    try {
      const profile = { ...draft, name: draft.name.trim(), model: draft.model.trim() }
      const change = creating ? { action: "create", profile } : {
        action: "save", profile, avatar: avatar === null ? null : (avatar.split(",")[1] ?? ""),
      }
      await request({ action: "employee_change", change })
      setDraft(null)
      reload()
    } catch (error) {
      setSaveError((error as Error).message)
    } finally {
      setPending(false)
    }
  }
  return <div className="grid gap-4">
    {error && <Alert variant="destructive"><AlertDescription>{error}</AlertDescription></Alert>}
    <Card className="surface">
      <div className="surface-header"><h2 className="section-title"><Users size={15} className="subtle" /> Perfiles</h2>
        <div className="flex gap-2">
          <Button variant="outline" size="sm" onClick={() => edit()}><UserPlus /> Crear empleado</Button>
          <Button variant="ghost" size="icon-sm" disabled={loading} onClick={reload} aria-label="Actualizar empleados"><RefreshCw /></Button>
        </div>
      </div>
      {loading && !data ? <Skeleton className="m-4 h-29" /> : data && (!data.profiles?.length
        ? <Empty icon={Users} title="Sin perfiles disponibles" />
        : <Table>
          <TableHeader className="bg-muted"><TableRow><TableHead className="pl-4">Nombre</TableHead><TableHead>Rol</TableHead><TableHead>Proveedor</TableHead><TableHead>Modelo</TableHead><TableHead>Esfuerzo</TableHead><TableHead>Estado</TableHead><TableHead className="w-12"><span className="sr-only">Acciones</span></TableHead></TableRow></TableHeader>
          <TableBody>{data.profiles.map(item => {
            const name = item.name || item.id
            const open = () => edit(item)
            const actions: RowAction[] = [{ label: "Editar", icon: Pencil, run: open }]
            if (!baseProfiles.includes(item.id)) actions.push({ label: "Eliminar empleado", confirm: {
              description: `Se retirará el perfil «${name}».`,
              run: async () => {
                await request({ action: "employee_change", change: { action: "remove", id: item.id, revision: item.revision } })
                reload()
                return true
              },
            } })
            return <RowActions key={item.id} label={name} actions={actions} onOpen={open}>{control =>
              <TableRow>
                <TableCell className="py-1 pl-2">
                  <Button variant="ghost" className="h-auto min-h-10 justify-start px-2 text-left hover:bg-transparent" onClick={open}>
                    <span>{name}{item.id === "gennie" && <span className="subtle block text-xs">Asistente principal</span>}</span>
                  </Button>
                </TableCell>
                <TableCell>{roles[item.role] ?? item.role}</TableCell>
                <TableCell>{providers.find(option => option.value === item.provider)?.label ?? item.provider}</TableCell>
                <TableCell className="mono-data">{item.model || "—"}</TableCell>
                <TableCell>{efforts.find(option => option.value === item.effort)?.label ?? item.effort ?? "—"}</TableCell>
                <TableCell><Status label={item.enabled ? "Activo" : "Desactivado"} tone={item.enabled ? "good" : "neutral"} /></TableCell>
                <TableCell className="text-right">{control}</TableCell>
              </TableRow>
            }</RowActions>
          })}</TableBody>
        </Table>)}
    </Card>
    <Dialog open={!!draft} onOpenChange={open => { if (!open && !pending && !readingAvatar) setDraft(null) }}>
      {draft && <DialogContent className="max-h-[85vh] overflow-auto">
        <DialogHeader><DialogTitle>{creating ? "Crear empleado" : "Editar empleado"}</DialogTitle><DialogDescription>{creating ? "Configura el perfil del nuevo empleado." : isAssistant ? "El chat principal usa el modelo y el esfuerzo de este perfil." : draft.name}</DialogDescription></DialogHeader>
        <form className="grid gap-3" onSubmit={event => { event.preventDefault(); void save() }}>
          <div className="grid gap-2"><Label htmlFor="employee-name">Nombre</Label>
            <Input id="employee-name" required maxLength={200} value={draft.name} onChange={event => setDraft({ ...draft, name: event.target.value })} /></div>
          {isAssistant && <div className="grid gap-2">
            <Label htmlFor="employee-avatar">Imagen del asistente</Label>
            {avatar !== "" && (avatar || savedAvatar) && <img className="size-16 rounded-full object-cover"
              alt="Imagen del asistente" src={avatar ?? savedAvatar ?? undefined} />}
            <div className="flex flex-wrap items-center gap-2 sm:flex-nowrap">
              <Input id="employee-avatar" type="file" accept="image/png,image/jpeg,image/webp"
                disabled={pending || readingAvatar} onChange={event => {
                  const file = event.target.files?.[0]
                  if (!file) return
                  setAvatarError("")
                  if (file.size > 5 * 1024 * 1024) {
                    setAvatarError("La imagen debe pesar como máximo 5 MB.")
                    return
                  }
                  const reader = new FileReader()
                  setReadingAvatar(true)
                  reader.onload = () => { setAvatar(String(reader.result)); setReadingAvatar(false) }
                  reader.onerror = () => { setAvatarError("No se pudo leer la imagen."); setReadingAvatar(false) }
                  reader.readAsDataURL(file)
                }} />
              <Button type="button" size="sm" variant="outline" disabled={pending || readingAvatar}
                onClick={() => { setAvatar(""); setAvatarError("") }}><RotateCcw /> Restaurar imagen</Button>
            </div>
            {avatarError && <p role="alert" className="text-destructive">{avatarError}</p>}
          </div>}
          {!baseProfiles.includes(draft.id) && <div className="grid gap-2"><Label htmlFor="employee-role">Rol</Label>
            <Input id="employee-role" required value={draft.role} onChange={event => setDraft({ ...draft, role: event.target.value })} /></div>}
          <div className="grid gap-2"><Label htmlFor="employee-provider">Proveedor</Label>
            <Select id="employee-provider" value={draft.provider} disabled={pending || (providerOptions.length === 1 && providerOptions[0].value === draft.provider)}
              options={providerOptions}
              onValueChange={provider => {
                const models = guideModels[provider]
                if (models) setDraft({ ...draft, provider, role: draft.role === "bot" || draft.role === "helper" ? "guide" : draft.role, model: models[0].value,
                  effort: null, read_files: false, write_files: false, run_commands: false, local_actions: false })
                else setDraft({ ...draft, provider, role: draft.role === "guide" ? "helper" : draft.role,
                  model: llmModels[provider]?.[0] ?? "", effort: draft.effort ?? "medium" })
              }} /></div>
          <div className="grid gap-2"><Label htmlFor="employee-model">Modelo</Label>
            {modelOptions ? <Select id="employee-model" value={draft.model} options={modelOptions} disabled={pending}
              onValueChange={model => setDraft({ ...draft, model })} />
              : <>
                <Input id="employee-model" required maxLength={100} value={draft.model}
                  list={llmModels[draft.provider] ? "employee-models" : undefined}
                  onChange={event => setDraft({ ...draft, model: event.target.value })} />
                {llmModels[draft.provider] && <datalist id="employee-models">
                  {llmModels[draft.provider].map(model => <option key={model} value={model} />)}
                </datalist>}
              </>}</div>
          {!modelOptions && <div className="grid gap-2"><Label htmlFor="employee-effort">Esfuerzo</Label>
            <Select id="employee-effort" value={draft.effort ?? ""} options={efforts} disabled={pending}
              onValueChange={effort => setDraft({ ...draft, effort })} /></div>}
          <div className="grid gap-2"><Label htmlFor="employee-personality">Personalidad</Label>
            <Textarea id="employee-personality" value={draft.personality} onChange={event => setDraft({ ...draft, personality: event.target.value })} /></div>
          <div className="grid gap-2"><Label htmlFor="employee-instructions">Instrucciones</Label>
            <Textarea id="employee-instructions" value={draft.instructions} onChange={event => setDraft({ ...draft, instructions: event.target.value })} /></div>
          <fieldset className="grid gap-2"><legend className="mb-2 font-medium">Activación y permisos</legend>
            {([
              ["enabled", "Perfil activo"], ["read_files", "Leer archivos"], ["write_files", "Escribir archivos"],
              ["run_commands", "Ejecutar comandos"], ["local_actions", "Control de aplicaciones"],
            ] as const).map(([key, label]) => <CheckboxField key={key} label={label} checked={draft[key]}
              disabled={pending || (key === "enabled" ? draft.id === "gennie" : !!modelOptions)}
              onCheckedChange={checked => setDraft({ ...draft, [key]: checked })} />)}
          </fieldset>
          {saveError && <p role="alert" className="text-destructive">{saveError}</p>}
          <Button disabled={pending || readingAvatar || !draft.name.trim() || !draft.model.trim()}><Save /> {pending ? "Guardando…" : "Guardar empleado"}</Button>
        </form>
      </DialogContent>}
    </Dialog>
  </div>
}
