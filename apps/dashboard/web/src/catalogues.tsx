import { useEffect, useState } from "react"
import { Boxes, Globe2, Plug, RefreshCw, Users } from "lucide-react"
import { Alert, AlertDescription } from "@/components/ui/alert"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { Skeleton } from "@/components/ui/skeleton"
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { type EmployeeCatalogue, type PluginCatalogue, request } from "./bridge"
import { Empty, Status, type Tone } from "./overview"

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
  failed: ["Fallido", "error"], cancelled: ["Cancelado", "neutral"], waiting: ["En espera", "warn"],
}
const roles: Record<string, string> = { bot: "Asistente", helper: "Constructor", guide: "Guía" }

export function Plugins({ browserEnabled, busy, onBrowser }: { browserEnabled: boolean; busy: boolean; onBrowser: () => void }) {
  const { data, error, loading, reload } = useCatalogue<PluginCatalogue>("plugins")
  const [detail, setDetail] = useState<{ label: string; description: string } | null>(null)
  const plugins = data?.plugins ?? []
  const jobs = (data?.jobs ?? []).filter(job => !job.hidden &&
    (job.state !== "completed" || data?.catalogue_status !== "ready" || !data.plugins || plugins.some(plugin => plugin.manifest.id === job.plugin_id)))
  const webAvailable = !data?.catalogue_status || data.catalogue_status === "ready"

  return <div className="grid gap-4">
    {error && <Alert variant="destructive"><AlertDescription>{error}</AlertDescription></Alert>}
    <Card className="surface">
      <div className="surface-header">
        <h2 className="section-title"><Boxes size={15} className="subtle" /> Catálogo</h2>
        <div className="flex gap-2">
          {browserEnabled && <Button size="sm" variant="outline" disabled={busy} onClick={onBrowser}><Globe2 /> Gennie Web</Button>}
          <Button variant="ghost" size="icon-sm" disabled={loading} onClick={reload} aria-label="Actualizar plugins"><RefreshCw /></Button>
        </div>
      </div>
      {loading && !data ? <Skeleton className="m-4 h-29" /> : data && <Tabs defaultValue="web" className="gap-0">
        <div className="border-b p-2"><TabsList><TabsTrigger value="web">Web</TabsTrigger><TabsTrigger value="mcp">Fuentes MCP</TabsTrigger><TabsTrigger value="builds">Construcciones</TabsTrigger></TabsList></div>
        <TabsContent value="web">
          {!webAvailable ? <Empty icon={Globe2} title="Catálogo web no disponible" description="Actualiza el catálogo para comprobar su estado." />
            : !plugins.length ? <Empty icon={Globe2} title="Sin plugins web publicados" description="Puedes pedir a Gennie que prepare uno desde el chat." />
            : <div className="divide-y">{plugins.map(({ manifest }) => {
              const label = manifest.name || manifest.title || manifest.display_name || manifest.id
              return <Button key={manifest.id} variant="ghost" className="h-auto min-h-12 w-full justify-start gap-3 rounded-none px-4" onClick={() => setDetail({ label, description: manifest.description || manifest.id })}>
                <Globe2 className="subtle" /> <span className="min-w-0 flex-1 truncate text-left">{label}</span><Status label="Publicado" tone="good" />
              </Button>
            })}</div>}
        </TabsContent>
        <TabsContent value="mcp">
          {!data.mcp_sources?.length ? <Empty icon={Plug} title="Sin fuentes MCP configuradas" />
            : <div className="divide-y">{data.mcp_sources.map(item => {
              const source = item.server ?? item
              return <div key={source.id} className="flex min-h-12 items-center gap-3 px-4 py-2">
                <Plug size={16} className="subtle" /><span className="min-w-0 flex-1 truncate font-medium">{source.label || source.name || source.id}</span>
                <Status label={source.enabled === false ? "Desactivada" : "Configurada"} />
              </div>
            })}</div>}
        </TabsContent>
        <TabsContent value="builds">
          {!jobs.length ? <Empty icon={Boxes} title="Sin construcciones visibles" />
            : <Table><TableHeader><TableRow><TableHead className="pl-4">Plugin</TableHead><TableHead>Estado</TableHead></TableRow></TableHeader>
              <TableBody>{jobs.map(job => {
                const [label, tone] = pluginStatus[job.state] ?? [job.state, "neutral"]
                return <TableRow key={job.id}><TableCell className="pl-4">{job.plugin_id}</TableCell><TableCell><Status label={label} tone={tone} /></TableCell></TableRow>
              })}</TableBody>
            </Table>}
        </TabsContent>
      </Tabs>}
    </Card>
    <Dialog open={!!detail} onOpenChange={open => { if (!open) setDetail(null) }}>
      {detail && <DialogContent><DialogHeader><DialogTitle>{detail.label}</DialogTitle><DialogDescription className="whitespace-pre-wrap">{detail.description}</DialogDescription></DialogHeader></DialogContent>}
    </Dialog>
  </div>
}

export function Employees() {
  const { data, error, loading, reload } = useCatalogue<EmployeeCatalogue>("employees")
  const [profile, setProfile] = useState<NonNullable<EmployeeCatalogue["profiles"]>[number] | null>(null)
  return <div className="grid gap-4">
    {error && <Alert variant="destructive"><AlertDescription>{error}</AlertDescription></Alert>}
    <Card className="surface">
      <div className="surface-header"><h2 className="section-title"><Users size={15} className="subtle" /> Perfiles</h2>
        <Button variant="ghost" size="icon-sm" disabled={loading} onClick={reload} aria-label="Actualizar empleados"><RefreshCw /></Button></div>
      {loading && !data ? <Skeleton className="m-4 h-29" /> : data && (!data.profiles?.length
        ? <Empty icon={Users} title="Sin perfiles disponibles" />
        : <Table>
          <TableHeader className="bg-[#fafafa]"><TableRow><TableHead className="pl-4">Nombre</TableHead><TableHead>Rol</TableHead><TableHead>Modelo</TableHead><TableHead>Estado</TableHead></TableRow></TableHeader>
          <TableBody>{data.profiles.map(item => <TableRow key={item.id}>
            <TableCell className="pl-2"><Button variant="ghost" size="sm" onClick={() => setProfile(item)}>{item.name || item.id}</Button></TableCell>
            <TableCell>{roles[item.role ?? ""] ?? item.role ?? "—"}</TableCell><TableCell className="mono-data">{item.model || "—"}</TableCell>
            <TableCell><Status label={item.enabled ? "Activo" : "Desactivado"} tone={item.enabled ? "good" : "neutral"} /></TableCell>
          </TableRow>)}</TableBody>
        </Table>)}
    </Card>
    <Dialog open={!!profile} onOpenChange={open => { if (!open) setProfile(null) }}>
      {profile && <DialogContent className="max-h-[85vh] overflow-auto">
        <DialogHeader><DialogTitle>{profile.name || profile.id}</DialogTitle><DialogDescription>{roles[profile.role ?? ""] ?? profile.role}</DialogDescription></DialogHeader>
        <dl className="divide-y rounded-md border">
          <div className="flex justify-between px-3 py-2"><dt className="subtle">Modelo</dt><dd className="mono-data">{profile.model || "—"}</dd></div>
          <div className="flex justify-between px-3 py-2"><dt className="subtle">Esfuerzo</dt><dd className="mono-data">{profile.effort || "—"}</dd></div>
        </dl>
        {!!profile.instructions && <section><h3 className="mb-2 font-medium">Instrucciones</h3><p className="whitespace-pre-wrap">{profile.instructions}</p></section>}
      </DialogContent>}
    </Dialog>
  </div>
}
