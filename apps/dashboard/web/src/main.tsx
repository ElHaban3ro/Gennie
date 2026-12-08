import "@fontsource-variable/geist/wght.css"
import "@fontsource-variable/geist-mono/wght.css"
import "./index.css"
import { useCallback, useEffect, useRef, useState } from "react"
import { createRoot } from "react-dom/client"
import {
  ArrowRight, ArrowUpRight, Boxes, ChevronRight, CircleAlert, ClipboardList, Command as CommandIcon,
  Inbox, LayoutDashboard, MessageSquareText, Plus, Search, Settings2, Users,
} from "lucide-react"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { CommandDialog, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from "@/components/ui/command"
import { Input } from "@/components/ui/input"
import { Skeleton } from "@/components/ui/skeleton"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { request, type Assignment, type DashboardAction, type Snapshot } from "./bridge"
import { AssignmentDetails, AssignmentTable, connectionTone, Empty, Overview, Status } from "./overview"
import { Chat } from "./chat"
import { Employees, Plugins } from "./catalogues"
import { Settings } from "./settings"
import { AssignmentEditor, AssignmentRecords } from "./assignment-editor"
import { ConfirmAction } from "./confirm-action"

const pages = {
  overview: { label: "Resumen", title: "Resumen", icon: LayoutDashboard },
  chats: { label: "Chats", title: "Conversaciones", icon: MessageSquareText },
  assignments: { label: "Encargos", title: "Encargos", icon: ClipboardList },
  plugins: { label: "Plugins", title: "Plugins", icon: Boxes },
  employees: { label: "Empleados", title: "Empleados", icon: Users },
  settings: { label: "Ajustes", title: "Ajustes", icon: Settings2 },
}
type Page = keyof typeof pages
const navigation = Object.keys(pages) as Page[]
const mac = /Mac/.test(navigator.platform)

function App() {
  const [page, setPage] = useState<Page>("overview")
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null)
  const [loadError, setLoadError] = useState("")
  const [operationError, setOperationError] = useState("")
  const [notice, setNotice] = useState("")
  const [busy, setBusy] = useState(false)
  const [palette, setPalette] = useState(false)
  const [assignmentEdit, setAssignmentEdit] = useState<Assignment | "new" | null>(null)
  const [detail, setDetail] = useState<string | null>(null)
  const [assignmentSearch, setAssignmentSearch] = useState("")
  const [assignmentFilter, setAssignmentFilter] = useState("all")
  const main = useRef<HTMLElement>(null)
  const search = useRef<HTMLButtonElement>(null)
  const acting = useRef(false)
  const actionRevision = useRef(0)

  useEffect(() => {
    let mounted = true
    let timer: number | undefined
    async function poll() {
      const watched = actionRevision.current
      try {
        if (acting.current) return
        const latest = await request<Snapshot>({ action: "snapshot" })
        if (mounted && watched === actionRevision.current) {
          setSnapshot(latest)
          setLoadError("")
        }
      } catch (error) {
        if (mounted && watched === actionRevision.current) setLoadError((error as Error).message)
      } finally {
        if (mounted) timer = window.setTimeout(poll, 550)
      }
    }
    void poll()
    return () => { mounted = false; window.clearTimeout(timer) }
  }, [])
  useEffect(() => {
    document.documentElement.dataset.reducedMotion = String(!!snapshot?.reduced_motion)
  }, [snapshot?.reduced_motion])

  const navigate = useCallback((next: Page) => {
    setPalette(false)
    setPage(next)
    main.current?.scrollTo(0, 0)
  }, [])
  const action = useCallback(async (command: DashboardAction) => {
    if (acting.current) return null
    acting.current = true
    actionRevision.current += 1
    setBusy(true)
    setOperationError("")
    setNotice("")
    try {
      const updated = await request<Snapshot>(command)
      setSnapshot(updated)
      if (command.action === "set_telegram_access") setNotice("Acceso actualizado")
      if (["delete_chat", "delete_all_chats", "delete_assignment", "save_assignment", "save_general", "set_telegram_profile"].includes(command.action) && updated.confirmation) setNotice(updated.confirmation)
      return updated
    } catch (error) {
      setOperationError((error as Error).message)
      return null
    } finally {
      acting.current = false
      setBusy(false)
    }
  }, [])
  const openChat = (id: string) => {
    navigate("chats")
    void action({ action: "select_chat", id })
  }
  const newChat = useCallback(async () => {
    navigate("chats")
    await action({ action: "new_chat" })
  }, [action, navigate])

  useEffect(() => {
    const shortcuts = (event: KeyboardEvent) => {
      if (!(event.metaKey || event.ctrlKey) || event.altKey || event.repeat) return
      if (event.key.toLowerCase() === "k") {
        event.preventDefault()
        setPalette(value => !value)
      }
    }
    window.addEventListener("keydown", shortcuts)
    return () => window.removeEventListener("keydown", shortcuts)
  }, [])

  const showAssignment = (item: Assignment) => setDetail(item.id)
  const browser = () => void action({ action: "open_browser" })
  const connect = () => void action({ action: "connect" })
  const title = pages[page].title
  const chatEnabled = snapshot?.chat_available === true
  const warning = operationError || loadError || snapshot?.error
  const selectedAssignment = snapshot?.assignments.find(item => item.id === detail) ?? null
  const query = assignmentSearch.trim().toLocaleLowerCase()
  const filtered = (snapshot?.assignments ?? []).filter(item =>
    (assignmentFilter === "all" || item.status === assignmentFilter || (assignmentFilter === "scheduled" && !!item.next)) &&
    `${item.title ?? ""} ${item.description ?? ""}`.toLocaleLowerCase().includes(query),
  )

  return <div className="grid h-dvh grid-cols-[58px_minmax(0,1fr)] overflow-hidden md:grid-cols-[188px_minmax(0,1fr)]">
    <aside className="flex h-full min-h-0 flex-col border-r bg-[#f7f7f7]">
      <div className="flex h-13 shrink-0 items-center justify-center border-b md:justify-start md:px-3.5">
        <Button variant="ghost" className="h-9 justify-start gap-2.5 px-1.5 hover:bg-transparent" onClick={() => navigate("overview")} aria-label="Gennie, resumen">
          <span className="grid size-7 place-items-center rounded-[7px] bg-[#181818] text-[16px] font-semibold tracking-tight text-white">G</span>
          <span className="hidden text-[15px] font-semibold tracking-tight md:block">Gennie</span>
        </Button>
      </div>
      <nav className="flex min-h-0 flex-1 flex-col" aria-label="Navegación principal">
        <div className="min-h-0 flex-1 overflow-y-auto px-2.5 py-3">
          <Button ref={search} variant="outline" className="h-8 w-full justify-center bg-white px-2.5 text-xs text-muted-foreground md:justify-start"
            onClick={() => setPalette(true)} aria-label="Buscar en Gennie">
            <Search /><span className="hidden md:block">Buscar</span>
            <kbd className="mono-data ml-auto hidden rounded border bg-[#fafafa] px-1 md:block">{mac ? "⌘K" : "Ctrl K"}</kbd>
          </Button>
          <div className="mt-5 grid gap-0.5">
            <p className="subtle mb-1 hidden px-2 text-[11px] font-medium md:block">Espacio de trabajo</p>
            {navigation.slice(0, 5).map(id => <NavItem key={id} id={id} selected={page === id} onClick={() => navigate(id)} />)}
          </div>
        </div>
        <div className="shrink-0 border-t px-2.5 py-2">
          <NavItem id="settings" selected={page === "settings"} onClick={() => navigate("settings")} />
        </div>
      </nav>
    </aside>

    <div className="flex min-h-0 min-w-0 flex-col">
      <header className="flex h-13 shrink-0 items-center justify-between gap-3 border-b bg-white px-4 md:px-6">
        <div className="flex min-w-0 items-center gap-2 text-xs">
          <span className="subtle hidden lg:inline">Espacio de trabajo</span><ChevronRight size={12} className="subtle hidden lg:block" /><span className="truncate font-medium">{pages[page].label}</span>
        </div>
        <div className="flex items-center gap-3">
          {snapshot && <span className="hidden sm:inline-flex"><Status label={chatEnabled ? snapshot.connection : "Chat desactivado"} tone={chatEnabled ? connectionTone(snapshot.connection) : "neutral"} /></span>}
          <Button size="sm" disabled={!snapshot || !chatEnabled || busy || !!snapshot.turn || snapshot.live_active} onClick={() => void newChat()}><Plus /> Nuevo chat</Button>
        </div>
      </header>
      <main ref={main} className="min-h-0 flex-1 overflow-auto" id="main">
        <div className="mx-auto max-w-390 px-4 pt-6 pb-8 md:px-6">
          <div className="mb-5 flex items-center justify-between gap-3">
            <h1 className="text-[27px] leading-tight font-semibold tracking-[-0.035em]">{title}</h1>
            {page === "overview" && snapshot?.timezone && <span title="Zona horaria de los encargos" className="mono-data subtle rounded-md border bg-white px-2 py-1">{snapshot.timezone}</span>}
          </div>
          {warning && <Alert variant="destructive" className="mb-4 bg-white">
            <CircleAlert /><AlertTitle>{!snapshot ? "Gennie no está disponible" : "Aviso de Gennie"}</AlertTitle>
            <AlertDescription className="break-words">{warning}</AlertDescription>
          </Alert>}
          {notice && <Alert className="mb-4 bg-white"><AlertTitle className="line-clamp-none break-words">{notice}</AlertTitle></Alert>}
          {!snapshot && !loadError && <div role="status" aria-label="Cargando Gennie" className="grid gap-5"><Skeleton className="h-24" /><Skeleton className="h-54" /><Skeleton className="h-40" /></div>}
          {snapshot && <>
            {page === "overview" && <Overview snapshot={snapshot} busy={busy} onOpenAssignment={showAssignment} onOpenChat={openChat}
              onAssignments={() => navigate("assignments")} onChats={() => navigate("chats")} onSettings={() => navigate("settings")}
              onNew={() => void newChat()} onConnect={connect} onBrowser={browser} />}
            <section hidden={page !== "chats"} aria-label="Conversaciones">
              <Chat snapshot={snapshot} visible={page === "chats"} busy={busy} onAction={action} onSelect={openChat} onNew={() => void newChat()} />
            </section>
            {page === "assignments" && <Card className="surface">
              <div className="flex flex-wrap items-center justify-between gap-3 border-b px-3 py-2.5">
                <Tabs value={assignmentFilter} onValueChange={setAssignmentFilter}>
                  <TabsList aria-label="Estado de encargos"><TabsTrigger value="all">Todos</TabsTrigger><TabsTrigger value="active">Activos</TabsTrigger>
                    <TabsTrigger value="scheduled">Programados</TabsTrigger><TabsTrigger value="completed">Completados</TabsTrigger></TabsList>
                </Tabs>
                {snapshot.assignments_enabled && <Button size="sm" onClick={() => setAssignmentEdit("new")}><Plus /> Crear encargo</Button>}
                <div className="relative">
                  <Search size={14} className="subtle absolute top-2.5 left-2.5" />
                  <Input aria-label="Filtrar encargos" className="h-8 pl-8" placeholder="Filtrar encargos…" value={assignmentSearch} onChange={event => setAssignmentSearch(event.target.value)} />
                </div>
              </div>
              <AssignmentTable items={filtered} zone={snapshot.timezone} onOpen={showAssignment}
                empty={<Empty icon={Inbox} title={!snapshot.assignments_enabled ? "Encargos desactivados" : query || assignmentFilter !== "all" ? "Sin coincidencias" : "Aún no hay encargos"}
                  action={snapshot.assignments_enabled && !query && assignmentFilter === "all" ? <Button size="sm" variant="outline" onClick={() => navigate("chats")}>Ir a Chats <ArrowRight /></Button> : undefined} />} />
              <div className="subtle border-t px-4 py-2 text-xs">{filtered.length} de {snapshot.assignments.length} encargos</div>
            </Card>}
            {page === "plugins" && (snapshot.plugins_available
              ? <Plugins browserEnabled={snapshot.browser_available} busy={busy} onBrowser={browser} activeChat={snapshot.active_id} />
              : <Card className="surface"><Empty icon={Boxes} title="Plugins desactivados"
                action={<Button size="sm" variant="outline" onClick={() => navigate("settings")}>Abrir Ajustes</Button>} /></Card>)}
            {page === "employees" && <Employees avatarRevision={snapshot.avatar_revision} />}
            {page === "settings" && <Settings snapshot={snapshot} busy={busy} onAction={action} />}
            <AssignmentDetails item={selectedAssignment} zone={snapshot.timezone} onClose={() => setDetail(null)}>
              {selectedAssignment && <>
                <AssignmentRecords key={selectedAssignment.id} item={selectedAssignment} />
                <div className="flex flex-wrap gap-2">
                  <Button size="sm" variant="outline" disabled={busy} onClick={() => { setDetail(null); setAssignmentEdit(selectedAssignment) }}>Editar encargo</Button>
                  {snapshot.assignment_plugin_available && selectedAssignment.document.applications.some(app => app.kind === "web") &&
                    <Button size="sm" variant="outline" disabled={busy} onClick={() => void action({ action: "prepare_assignment", id: selectedAssignment.id, revision: selectedAssignment.revision })}>Preparar plugin</Button>}
                  <ConfirmAction key={selectedAssignment.id} label="Eliminar encargo" disabled={busy}
                    description={`Se eliminará «${selectedAssignment.title || "Encargo"}» de la lista.`}
                    onConfirm={async () => {
                      if (!await action({ action: "delete_assignment", id: selectedAssignment.id, revision: selectedAssignment.revision })) return false
                      setDetail(null)
                      return true
                    }} />
                </div>
              </>}
            </AssignmentDetails>
            {assignmentEdit && <AssignmentEditor item={assignmentEdit === "new" ? null : assignmentEdit} timezone={snapshot.timezone}
              busy={busy} onAction={action} onClose={() => setAssignmentEdit(null)} />}
          </>}
        </div>
      </main>
    </div>
    <CommandDialog open={palette} onOpenChange={open => { setPalette(open); if (!open) requestAnimationFrame(() => search.current?.focus()) }}
      title="Buscar en Gennie" description="Abre una sección, conversación o encargo." showCloseButton={false}>
      <CommandInput placeholder="Buscar en Gennie…" aria-label="Buscar en Gennie" />
      <CommandList>
        <CommandEmpty>Sin resultados</CommandEmpty>
        <CommandGroup heading="Secciones">
          {navigation.map(id => {
            const Icon = pages[id].icon
            return <CommandItem key={id} value={pages[id].label} onSelect={() => navigate(id)}><Icon /> {pages[id].label}<ArrowUpRight className="subtle ml-auto" /></CommandItem>
          })}
          {snapshot && <CommandItem disabled={!chatEnabled || busy || !!snapshot.turn || snapshot.live_active} onSelect={() => void newChat()}><Plus /> Nuevo chat</CommandItem>}
        </CommandGroup>
        {!!snapshot?.conversations.length && <CommandGroup heading="Conversaciones">
          {snapshot.conversations.map(chat => <CommandItem key={chat.id} value={`${chat.title || "Conversación"} ${chat.id}`} disabled={busy} onSelect={() => openChat(chat.id)}>
            <MessageSquareText /><span className="truncate">{chat.title || "Conversación"}</span></CommandItem>)}
        </CommandGroup>}
        {!!snapshot?.assignments.length && <CommandGroup heading="Encargos">
          {snapshot.assignments.map(item => <CommandItem key={item.id} value={`${item.title || "Encargo"} ${item.id}`} onSelect={() => { setPalette(false); showAssignment(item) }}>
            <ClipboardList /><span className="truncate">{item.title || "Encargo"}</span></CommandItem>)}
        </CommandGroup>}
      </CommandList>
      <div className="subtle flex items-center gap-1.5 border-t px-3 py-2 text-xs"><CommandIcon size={12} aria-hidden /> Intro para abrir · Esc para cerrar</div>
    </CommandDialog>
  </div>
}

function NavItem({ id, selected, onClick }: { id: Page; selected: boolean; onClick: () => void }) {
  const { label, icon: Icon } = pages[id]
  return <Button variant={selected ? "secondary" : "ghost"} size="sm" aria-current={selected ? "page" : undefined}
    aria-label={label} title={label} onClick={onClick}
    className={`w-full justify-center px-2 md:justify-start ${selected ? "bg-[#eaeaea] font-semibold" : "text-[#464646]"}`}>
    <Icon /><span className="hidden md:inline">{label}</span>
  </Button>
}

createRoot(document.getElementById("root")!).render(<App />)
