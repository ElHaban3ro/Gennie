import type { AssistantChat } from "./bridge"
import { useEffect, useState } from "react"
import { Boxes, ClipboardCheck, ClipboardList, Eye, Globe2, History, Network, Pencil, Play, Plug, PlugZap, Plus, RefreshCw, RotateCcw, Save, Terminal, Unplug, UserPlus, Users, Wrench } from "lucide-react"
import { Alert, AlertDescription } from "@/components/ui/alert"
import { Button } from "@/components/ui/button"
import { Select } from "@/components/ui/select"
import { Card } from "@/components/ui/card"
import { CheckboxField } from "@/components/ui/checkbox"
import { Skeleton } from "@/components/ui/skeleton"
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { type Employee, type EmployeeCatalogue, type McpSource, type PluginCatalogue, type ToolPlugin, request } from "./bridge"
import { Empty, Status } from "./overview"
import { ActionMenu, RowActions, type RowAction } from "./row-actions"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { Textarea } from "@/components/ui/textarea"
import { parseJson } from "./parse-json"
import { PluginScripts } from "./plugin-scripts"
import { AssistantAvatar } from "./assistant-avatar"
import { EmployeeTraces } from "./employee-traces"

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
  return { data, error, loading, revision, reload: () => setRevision(n => n + 1) }
}

const roles: Record<string, string> = { bot: "Asistente", helper: "Constructor", guide: "Guía" }

export function Plugins({ browserEnabled, busy, onBrowser, tools }: {
  browserEnabled: boolean; busy: boolean; onBrowser: () => void; tools: ToolPlugin[]
}) {
  const { data, error, loading, revision, reload } = useCatalogue<PluginCatalogue>("plugins")
  const [detail, setDetail] = useState<{ label: string; description: string } | null>(null)
  const [mcp, setMcp] = useState<McpSource | null>(null)
  const [operationError, setOperationError] = useState("")
  const [pending, setPending] = useState(false)
  const [editor, setEditor] = useState<{ title: string; text: string; save: (value: unknown) => Record<string, unknown>; showResult?: boolean } | null>(null)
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
  async function openSource(id: string) {
    try {
      const result = await change({ action: "mcp_get", server_id: id }, false)
      setMcp(result.server as McpSource)
    } catch { /* El error se muestra en el catálogo. */ }
  }
  function editSource(source: McpSource | null) {
    setOperationError("")
    setEditor({ title: source ? "Editar fuente MCP" : "Nueva fuente MCP",
      text: JSON.stringify(source?.specification ?? { id: "", name: "", connection: { type: "stdio", command: "", args: [], env_vars: [] }, timeout_seconds: 30 }, null, 2),
      save: specification => ({ action: "mcp_save", specification, expected_revision: source?.revision ?? 0 }),
    })
  }
  function operation(title: string, action: string, defaults: Record<string, unknown>, fixed: Record<string, unknown>) {
    setMcp(null)
    setOperationError("")
    setEditor({ title, text: JSON.stringify(defaults, null, 2),
      save: value => ({ ...(value as Record<string, unknown>), ...fixed, action }), showResult: true })
  }
  return <div className="flex min-w-0 grow flex-col gap-4">
    {(error || (!mcp && !editor && operationError)) && <Alert variant="destructive"><AlertDescription>{error || operationError}</AlertDescription></Alert>}
    <Card className="surface min-w-0 grow">
      <div className="surface-header">
        <h2 className="section-title"><Boxes size={15} className="subtle" /> Catálogo</h2>
        <div className="flex gap-2">
          {browserEnabled && <Button size="sm" variant="outline" disabled={busy} onClick={onBrowser}><Globe2 /> Gennie Web</Button>}
          <Button variant="ghost" size="icon-sm" disabled={loading} onClick={reload} aria-label="Actualizar plugins"><RefreshCw /></Button>
        </div>
      </div>
      {loading && !data ? <Skeleton className="m-4 h-29" /> : data && <Tabs defaultValue="scripts" className="min-w-0 grow gap-0">
        <div className="border-b px-3"><TabsList variant="line" className="h-auto max-w-full flex-wrap justify-start"><TabsTrigger value="scripts"><Plug /> Plugins</TabsTrigger><TabsTrigger value="mcp"><Network /> Fuentes MCP</TabsTrigger></TabsList></div>
        <TabsContent value="scripts" forceMount className="flex min-w-0 flex-col data-[state=inactive]:hidden">
          <PluginScripts browserEnabled={browserEnabled} refreshKey={revision} tools={tools} />
        </TabsContent>
        <TabsContent value="mcp">
          <div className="border-b px-4 py-2"><Button size="sm" onClick={() => editSource(null)}><Plus /> Añadir fuente MCP</Button></div>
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
      </Tabs>}
    </Card>
    <Dialog open={!!detail} onOpenChange={open => { if (!open) setDetail(null) }}>
      {detail && <DialogContent>
        <DialogHeader>
          <DialogTitle>{detail.label}</DialogTitle>
          <DialogDescription className="max-h-[60dvh] overflow-auto rounded-lg border bg-field p-3 font-mono wrap-anywhere whitespace-pre-wrap">{detail.description}</DialogDescription>
        </DialogHeader>
      </DialogContent>}
    </Dialog>
    <Dialog open={!!mcp} onOpenChange={open => { if (!open) setMcp(null) }}>
      {mcp && <DialogContent className="sm:max-w-xl">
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
    <Dialog open={!!editor} onOpenChange={open => {
      if (!open && !pending) {
        setOperationError("")
        setEditor(null)
      }
    }}>
      {editor && <DialogContent className="sm:max-w-xl">
        <DialogHeader><DialogTitle>{editor.title}</DialogTitle><DialogDescription>La configuración se valida al guardar.</DialogDescription></DialogHeader>
        <form className="grid gap-3" onSubmit={async event => {
          event.preventDefault()
          try {
            const data = parseJson(editor.text, "la configuración MCP")
            if (!data || typeof data !== "object" || Array.isArray(data)) throw new Error("Escribe un objeto JSON.")
            const result = await change(editor.save(data))
            if (editor.showResult) setDetail({ label: editor.title, description: JSON.stringify(result, null, 2) })
            setEditor(null)
          } catch (error) { setOperationError((error as Error).message) }
        }}>
          <Label htmlFor="plugin-config">Configuración JSON</Label>
          <Textarea id="plugin-config" className="font-mono" spellCheck={false} rows={14} value={editor.text} onChange={event => setEditor({ ...editor, text: event.target.value })} />
          {operationError && <p role="alert" className="text-destructive">{operationError}</p>}
          <div className="flex justify-end">
            <Button size="sm" disabled={pending}>{editor.showResult ? <Play /> : <Save />}{editor.showResult ? editor.title : "Guardar"}</Button>
          </div>
        </form>
      </DialogContent>}
    </Dialog>
  </div>
}

const baseProfiles = ["gennie", "proactivity_guide"]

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

export function Employees({ assistants, runningIds }: { assistants: AssistantChat[]; runningIds: string[] }) {
  const { data, error, loading, reload } = useCatalogue<EmployeeCatalogue>("employees")
  const [draft, setDraft] = useState<Employee | null>(null)
  const [trace, setTrace] = useState<{ id: string; name: string } | null>(null)
  const [creating, setCreating] = useState(false)
  const [pending, setPending] = useState(false)
  const [saveError, setSaveError] = useState("")
  const [avatar, setAvatar] = useState<string | null>(null)
  const [savedAvatar, setSavedAvatar] = useState<string | null>(null)
  const [avatarError, setAvatarError] = useState("")
  const [readingAvatar, setReadingAvatar] = useState(false)
  const isCa2Web = draft?.id === "ca2web"
  const isBoss = draft?.id === "ca2web_boss"
  const ca2webInstructions = isCa2Web ? data?.ca2web_instructions : undefined
  const providerOptions = isCa2Web || isBoss ? [codexProvider] : creating ? [...llmProviders, ...guideProviders.map(option => ({ ...option, label: `${option.label} · Guía` }))] : draft?.role === "guide" ? guideProviders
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
  return <div className="flex min-w-0 grow flex-col gap-4">
    {error && <Alert variant="destructive"><AlertDescription>{error}</AlertDescription></Alert>}
    <Card className="surface min-w-0 grow">
      <div className="surface-header"><h2 className="section-title"><Users size={15} className="subtle" /> Perfiles</h2>
        <div className="flex gap-2">
          <Button size="sm" onClick={() => edit()}><UserPlus /> Crear empleado</Button>
          <Button variant="ghost" size="icon-sm" disabled={loading} onClick={reload} aria-label="Actualizar empleados"><RefreshCw /></Button>
        </div>
      </div>
      {loading && !data ? <Skeleton className="m-4 h-29" /> : data && (!data.profiles?.length
        ? <Empty icon={Users} title="Sin perfiles disponibles" />
        : <Table className="employee-table">
          <TableHeader className="bg-muted"><TableRow><TableHead className="pl-4">Nombre</TableHead><TableHead>Rol</TableHead><TableHead>Proveedor</TableHead><TableHead>Modelo</TableHead><TableHead>Esfuerzo</TableHead><TableHead>Estado</TableHead><TableHead>Ejecución</TableHead><TableHead className="w-12"><span className="sr-only">Acciones</span></TableHead></TableRow></TableHeader>
          <TableBody>{data.profiles.map(item => {
            const name = item.name || item.id
            const running = runningIds.includes(item.id)
            const assistant = assistants.find(profile => profile.id === item.id)
            const open = () => edit(item)
            const actions: RowAction[] = [
              { label: "Editar", icon: Pencil, run: open },
              { label: "Ver trazas", icon: Terminal, run: () => setTrace({ id: item.id, name }) },
            ]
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
                  <Button variant="ghost" className="h-auto min-h-12 max-w-full justify-start gap-3 px-2 text-left hover:bg-transparent" onClick={open}>
                    {assistant ? <AssistantAvatar assistant={assistant} /> : <span className="initial" aria-hidden>{Array.from(name)[0]?.toLocaleUpperCase()}</span>}
                    <span className="max-w-50 min-w-0 wrap-anywhere whitespace-normal">{name}{item.id === "gennie" && <span className="subtle block text-xs">Asistente principal</span>}</span>
                  </Button>
                </TableCell>
                <TableCell>{roles[item.role] ?? item.role}</TableCell>
                <TableCell>{providers.find(option => option.value === item.provider)?.label ?? item.provider}</TableCell>
                <TableCell className="mono-data">{item.model || "—"}</TableCell>
                <TableCell><span className="mr-1 md:hidden">Esfuerzo</span>{efforts.find(option => option.value === item.effort)?.label ?? item.effort ?? "—"}</TableCell>
                <TableCell><Status label={item.enabled ? "Activo" : "Desactivado"} tone={item.enabled ? "good" : "neutral"} /></TableCell>
                <TableCell>{running
                  ? <Button type="button" variant="ghost" size="sm" className="h-auto px-0 hover:bg-transparent" onClick={() => setTrace({ id: item.id, name })}>
                    <Status label="En ejecución" tone="open" />
                  </Button>
                  : <span className="whitespace-nowrap text-xs text-muted-foreground">Sin actividad</span>}
                </TableCell>
                <TableCell className="text-right">{control}</TableCell>
              </TableRow>
            }</RowActions>
          })}</TableBody>
        </Table>)}
    </Card>
    {trace && <EmployeeTraces key={trace.id} id={trace.id} name={trace.name} onClose={() => setTrace(null)} />}
    <Dialog open={!!draft} onOpenChange={open => { if (!open && !pending && !readingAvatar) setDraft(null) }}>
      {draft && <DialogContent showCloseButton={!pending && !readingAvatar} className="sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{creating ? "Crear empleado" : "Editar empleado"}</DialogTitle>
          <DialogDescription>{creating ? "Configura el perfil del nuevo empleado."
            : isAssistant ? "El chat principal usa el modelo y el esfuerzo de este perfil."
            : isCa2Web ? "Ca2Web · Constructor. Activa este perfil para construir bajo demanda desde Plugins."
            : isBoss ? "Ca2Web Boss · Constructor. Planifica las funciones del Encargo y las delega a Ca2Web."
            : draft.name}</DialogDescription>
        </DialogHeader>
        <form className="employee-editor" onSubmit={event => { event.preventDefault(); void save() }}>
          <div className={`field ${isCa2Web || isBoss || baseProfiles.includes(draft.id) ? "col-span-full" : ""}`}><Label htmlFor="employee-name">Nombre</Label>
            <Input id="employee-name" required maxLength={200} value={draft.name} onChange={event => setDraft({ ...draft, name: event.target.value })} /></div>
          {isAssistant && <div className="field col-span-full">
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
          {!isCa2Web && !isBoss && !baseProfiles.includes(draft.id) && <div className="field"><Label htmlFor="employee-role">Rol</Label>
            <Input id="employee-role" required list="employee-roles" value={draft.role} onChange={event => setDraft({ ...draft, role: event.target.value })} />
            <datalist id="employee-roles">
              {Object.entries(roles).map(([value, label]) => <option key={value} value={value} label={label} />)}
            </datalist></div>}
          <div className={`col-span-full grid gap-3 ${modelOptions ? "sm:grid-cols-2" : "sm:grid-cols-3"}`}>
            <div className="field"><Label htmlFor="employee-provider">Proveedor</Label>
              <Select id="employee-provider" value={draft.provider} disabled={pending || (providerOptions.length === 1 && providerOptions[0].value === draft.provider)}
                options={providerOptions}
                onValueChange={provider => {
                  const models = guideModels[provider]
                  if (models) setDraft({ ...draft, provider, role: draft.role === "bot" || draft.role === "helper" ? "guide" : draft.role, model: models[0].value,
                    effort: null, read_files: false, write_files: false, run_commands: false, local_actions: false })
                  else setDraft({ ...draft, provider, role: draft.role === "guide" ? "helper" : draft.role,
                    model: llmModels[provider]?.[0] ?? "", effort: draft.effort ?? "medium" })
                }} /></div>
            <div className="field"><Label htmlFor="employee-model">Modelo</Label>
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
            {!modelOptions && <div className="field"><Label htmlFor="employee-effort">Esfuerzo</Label>
              <Select id="employee-effort" value={draft.effort ?? ""} options={efforts} disabled={pending}
                onValueChange={effort => setDraft({ ...draft, effort })} /></div>}
          </div>
          {ca2webInstructions && <details className="col-span-full rounded-lg border px-3 py-2">
            <summary className="cursor-pointer font-medium">Instrucciones de Ca2Web</summary>
            <div className="mt-3 grid gap-3">
              {([["analysis", "Análisis"], ["build", "Construcción"], ["check", "Comprobación"]] as const).map(([stage, label]) =>
                <div className="grid gap-2" key={stage}>
                  <Label htmlFor={`ca2web-${stage}`}>{label}</Label>
                  <Textarea id={`ca2web-${stage}`} rows={5} readOnly value={ca2webInstructions[stage]} />
                </div>)}
            </div>
          </details>}
          {isBoss && data?.ca2web_boss_instructions && <details className="col-span-full rounded-lg border px-3 py-2">
            <summary className="cursor-pointer font-medium">Planificación y delegación</summary>
            <Textarea aria-label="Instrucciones de Ca2Web Boss" className="mt-3" rows={6} readOnly value={data.ca2web_boss_instructions} />
          </details>}
          <div className="field"><Label htmlFor="employee-personality">Personalidad</Label>
            <Textarea id="employee-personality" value={draft.personality} onChange={event => setDraft({ ...draft, personality: event.target.value })} /></div>
          <div className="field"><Label htmlFor="employee-instructions">{isCa2Web || isBoss ? "Instrucciones adicionales" : "Instrucciones"}</Label>
            <Textarea id="employee-instructions" value={draft.instructions} onChange={event => setDraft({ ...draft, instructions: event.target.value })} /></div>
          <fieldset className="col-span-full grid gap-x-3 rounded-xl border px-4 py-2 sm:grid-cols-2"><legend className="px-1 font-semibold">Activación y permisos</legend>
            {([
              ["enabled", "Perfil activo"], ["read_files", "Leer archivos"], ["write_files", "Escribir archivos"],
              ["run_commands", "Ejecutar comandos"], ["local_actions", "Control de aplicaciones"],
            ] as const).map(([key, label]) => <CheckboxField key={key} label={label} checked={draft[key]}
              disabled={pending || (key === "enabled" ? draft.id === "gennie" : !!modelOptions)}
              onCheckedChange={checked => setDraft({ ...draft, [key]: checked })} />)}
          </fieldset>
          {saveError && <p role="alert" className="col-span-full text-destructive">{saveError}</p>}
          <div className="col-span-full flex flex-wrap justify-end gap-2">
            <Button type="button" variant="outline" disabled={pending || readingAvatar} onClick={() => setDraft(null)}>Cancelar</Button>
            <Button disabled={pending || readingAvatar || !draft.name.trim() || !draft.model.trim()}><Save /> {pending ? "Guardando…" : "Guardar empleado"}</Button>
          </div>
        </form>
      </DialogContent>}
    </Dialog>
  </div>
}
