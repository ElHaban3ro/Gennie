import "@fontsource-variable/inter/wght.css"
import "@fontsource-variable/geist-mono/wght.css"
import "./index.css"
import { useCallback, useEffect, useRef, useState } from "react"
import { createRoot } from "react-dom/client"
import {
  ArrowRight, ArrowUpRight, Boxes, Check, ChevronRight, CircleAlert, ClipboardList, Command as CommandIcon,
  Ellipsis, Eye, Globe2, Inbox, LayoutDashboard, LoaderCircle, MessageSquareText, PackagePlus, Pencil, Plus, Save, Search, Settings2, UserRound, Users, X,
} from "lucide-react"
import { Tooltip } from "radix-ui"
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { CommandDialog, CommandEmpty, CommandGroup, CommandInput, CommandItem, CommandList } from "@/components/ui/command"
import { Input } from "@/components/ui/input"
import { Skeleton } from "@/components/ui/skeleton"
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { request, type Assignment, type Conversation, type DashboardAction, type LocalSession, type Snapshot } from "./bridge"
import { AssignmentDetails, AssignmentTable, connectionTone, Empty, Overview, Status } from "./overview"
import { Chat } from "./chat"
import { ProactivityActivity } from "./proactivity-activity"
import { Employees, Plugins } from "./catalogues"
import { Settings } from "./settings"
import { AssignmentEditor, AssignmentRecords } from "./assignment-editor"
import { ActionMenu, type RowAction } from "./row-actions"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Label } from "@/components/ui/label"
import { AccessGate, GennieMark } from "./auth"
import { UsersPage } from "./users"
import { AccountPage } from "./account"

const pages = {
  overview: { label: "Resumen", title: "Resumen", icon: LayoutDashboard },
  chats: { label: "Chats", title: "Conversaciones", icon: MessageSquareText },
  assignments: { label: "Encargos", title: "Encargos", icon: ClipboardList },
  plugins: { label: "Plugins", title: "Plugins", icon: Boxes },
  employees: { label: "Empleados", title: "Empleados", icon: Users },
  users: { label: "Usuarios", title: "Usuarios", icon: Users },
  settings: { label: "Ajustes", title: "Ajustes", icon: Settings2 },
  account: { label: "Mi cuenta", title: "Mi cuenta", icon: UserRound },
}
type Page = keyof typeof pages
const workspacePages: Page[] = ["overview", "chats", "assignments", "plugins", "employees"]
const mac = /Mac/.test(navigator.platform)

type Notification = { kind: "error" | "success"; message: string }
const notificationDuration = 8_000

function App({ session, onSession }: { session: LocalSession; onSession: (session: LocalSession | null) => void }) {
  const navigation: Page[] = [...workspacePages, ...(session.is_admin ? ["users" as const] : []), "settings", "account"]
  const [page, setPage] = useState<Page>("overview")
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null)
  const [notification, setNotification] = useState<Notification | null>(null)
  const [pendingAction, setPendingAction] = useState<DashboardAction["action"] | null>(null)
  const busy = pendingAction !== null
  const openingBrowser = pendingAction === "open_browser"
  const [assistantId, setAssistantId] = useState("gennie")
  const assistant = snapshot?.assistant_chats.find(item => item.id === assistantId) ?? snapshot?.assistant_chats[0]
  const [palette, setPalette] = useState(false)
  const [rename, setRename] = useState<{ id: string; title: string } | null>(null)
  const [assignmentEdit, setAssignmentEdit] = useState<Assignment | "new" | null>(null)
  const [detail, setDetail] = useState<string | null>(null)
  const [assignmentSearch, setAssignmentSearch] = useState("")
  const [assignmentFilter, setAssignmentFilter] = useState("all")
  const main = useRef<HTMLElement>(null)
  const search = useRef<HTMLButtonElement>(null)
  const acting = useRef(false)
  const actionRevision = useRef(0)
  const lastSnapshotError = useRef<string | null>(null)
  const lastPollFailure = useRef("")
  const lastOperationFailure = useRef("")

  const receiveSnapshot = useCallback((latest: Snapshot, operation?: { confirmation?: string }) => {
    setSnapshot(latest)
    const incomingError = latest.error
    if (incomingError && (operation || (incomingError !== lastSnapshotError.current && incomingError !== lastOperationFailure.current))) {
      setNotification({ kind: "error", message: incomingError })
    } else if (!incomingError && operation?.confirmation) {
      setNotification({ kind: "success", message: operation.confirmation })
    }
    lastSnapshotError.current = incomingError
    lastOperationFailure.current = ""
    lastPollFailure.current = ""
  }, [])
  useEffect(() => {
    let mounted = true
    let timer: number | undefined
    async function poll() {
      const watched = actionRevision.current
      try {
        if (acting.current) return
        const latest = await request<Snapshot>({ action: "snapshot" })
        if (mounted && watched === actionRevision.current) {
          receiveSnapshot(latest)
        }
      } catch (error) {
        if (mounted && watched === actionRevision.current) {
          const message = (error as Error).message
          if (message !== lastPollFailure.current) setNotification({ kind: "error", message })
          lastPollFailure.current = message
        }
      } finally {
        if (mounted) timer = window.setTimeout(poll, 550)
      }
    }
    void poll()
    return () => { mounted = false; window.clearTimeout(timer) }
  }, [receiveSnapshot])
  useEffect(() => {
    if (!notification) return
    const timer = window.setTimeout(() => {
      setNotification(current => current === notification ? null : current)
    }, notificationDuration)
    return () => window.clearTimeout(timer)
  }, [notification])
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
    setPendingAction(command.action)
    try {
      const updated = await request<Snapshot>(command)
      let confirmation = updated.confirmation ?? undefined
      if (command.action === "set_telegram_access") confirmation = "Acceso actualizado"
      else if (!["delete_chat", "delete_all_chats", "delete_assignment", "save_assignment", "save_general", "set_telegram_profile"].includes(command.action)) confirmation = undefined
      receiveSnapshot(updated, { confirmation })
      return updated
    } catch (error) {
      const message = (error as Error).message
      lastOperationFailure.current = message
      setNotification({ kind: "error", message })
      return null
    } finally {
      acting.current = false
      setPendingAction(null)
    }
  }, [receiveSnapshot])
  const openChat = (id: string) => {
    navigate("chats")
    setAssistantId(id)
  }
  const newChat = useCallback(async () => {
    navigate("chats")
    if (assistant?.enabled) await action({ action: "new_chat", assistant: assistant.id })
  }, [action, assistant?.id, assistant?.enabled, navigate])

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
  const editAssignment = (item: Assignment) => {
    setDetail(null)
    setAssignmentEdit(item)
  }
  const canPrepareAssignment = (item: Assignment) =>
    snapshot?.assignment_plugin_available && item.document.applications.some(app => app.kind === "web")
  const prepareAssignment = (item: Assignment) =>
    void action({ action: "prepare_assignment", id: item.id, revision: item.revision })
  const assignmentRemoval = (item: Assignment) => ({
    description: `Se eliminará «${item.title || "Encargo"}» de la lista.`,
    run: async () => {
      if (!await action({ action: "delete_assignment", id: item.id, revision: item.revision })) return false
      setDetail(null)
      return true
    },
  })
  function assignmentSecondaryActions(item: Assignment): RowAction[] {
    const actions: RowAction[] = []
    if (canPrepareAssignment(item)) actions.push({ label: "Preparar plugin", icon: PackagePlus, disabled: busy, run: () => prepareAssignment(item) })
    actions.push({ label: "Eliminar encargo", disabled: busy, confirm: assignmentRemoval(item) })
    return actions
  }
  function assignmentActions(item: Assignment): RowAction[] {
    return [
      { label: "Ver detalles", icon: Eye, run: () => showAssignment(item) },
      { label: "Editar encargo", icon: Pencil, disabled: busy, run: () => editAssignment(item) },
      ...assignmentSecondaryActions(item),
    ]
  }
  function conversationActions(chat: Conversation): RowAction[] {
    return [
      { label: "Renombrar", icon: Pencil, disabled: busy, run: () => setRename({ id: chat.id, title: chat.title }) },
      { label: "Eliminar chat", disabled: busy || snapshot?.busy, confirm: {
        description: `Se eliminará el historial local de «${chat.title || "Conversación"}».`,
        run: async () => !!await action({ action: "delete_chat", id: chat.id }),
      } },
    ]
  }
  const browser = () => void action({ action: "open_browser" })
  const connect = () => void action({ action: "connect" })
  const title = pages[page].title
  const chatEnabled = snapshot?.chat_available === true
  const selectedAssignment = snapshot?.assignments.find(item => item.id === detail) ?? null
  const query = assignmentSearch.trim().toLocaleLowerCase()
  const filtered = (snapshot?.assignments ?? []).filter(item =>
    (assignmentFilter === "all" || item.status === assignmentFilter || (assignmentFilter === "scheduled" && !!item.next)) &&
    `${item.title ?? ""} ${item.description ?? ""}`.toLocaleLowerCase().includes(query),
  )

  return <div className="grid h-dvh grid-cols-[58px_minmax(0,1fr)] overflow-hidden md:grid-cols-[188px_minmax(0,1fr)]">
    <aside className="flex h-full min-h-0 flex-col border-r bg-card">
      <div className="flex h-13 shrink-0 items-center justify-center border-b md:justify-start md:px-3.5">
        <Button variant="ghost" className="h-9 justify-start gap-2.5 px-1.5 hover:bg-transparent" onClick={() => navigate("overview")} aria-label="Gennie, resumen">
          <GennieMark />
          <span className="hidden font-sans text-lg font-[760] tracking-[-0.026em] md:block">Gennie<span className="text-primary">.</span></span>
        </Button>
      </div>
      <nav className="flex min-h-0 flex-1 flex-col" aria-label="Navegación principal">
        <div className="min-h-0 flex-1 overflow-y-auto px-2.5 py-3">
          <Button ref={search} variant="outline" className="h-8 w-full justify-center px-2.5 text-xs text-muted-foreground md:justify-start"
            onClick={() => setPalette(true)} aria-label="Buscar en Gennie">
            <Search /><span className="hidden md:block">Buscar</span>
            <kbd className="mono-data ml-auto hidden rounded border bg-muted px-1 md:block">{mac ? "⌘K" : "Ctrl K"}</kbd>
          </Button>
          <div className="mt-5 grid gap-0.5">
            <p className="subtle mb-1.5 hidden px-2 text-[10px] font-semibold tracking-[0.12em] uppercase md:block">Espacio de trabajo</p>
            {workspacePages.map(id => <NavItem key={id} id={id} selected={page === id} onClick={() => navigate(id)} />)}
          </div>
        </div>
        <div className="shrink-0 border-t px-2.5 py-2">
          {session.is_admin && <NavItem id="users" selected={page === "users"} onClick={() => navigate("users")} />}
          <NavItem id="settings" selected={page === "settings"} onClick={() => navigate("settings")} />
          <NavItem id="account" selected={page === "account"} onClick={() => navigate("account")} />
        </div>
      </nav>
    </aside>

    <div className="flex min-h-0 min-w-0 flex-col">
      <header className="flex h-13 shrink-0 items-center gap-3 border-b bg-card px-2 sm:px-4 md:px-6">
        <div className="hidden min-w-0 items-center gap-2 text-xs sm:flex">
          <span className="subtle hidden lg:inline">Espacio de trabajo</span><ChevronRight size={12} className="subtle hidden lg:block" /><span className="truncate font-medium">{pages[page].label}</span>
        </div>
        <div className="ml-auto flex items-center gap-2 sm:gap-3">
          {snapshot && <span className="hidden sm:inline-flex"><Status label={chatEnabled ? snapshot.connection : "Chat desactivado"} tone={chatEnabled ? connectionTone(snapshot.connection) : "neutral"} /></span>}
          {snapshot?.browser_available && <Tooltip.Provider delayDuration={350}>
            <Tooltip.Root>
              <Tooltip.Trigger asChild>
                <Button variant="outline" size="sm" className="max-sm:text-xs max-[359px]:has-[>svg]:px-1.5" disabled={busy} aria-busy={openingBrowser} onClick={browser}>
                  {openingBrowser ? <LoaderCircle className="motion-safe:animate-spin" /> : <Globe2 />} Abrir Gennie Web
                </Button>
              </Tooltip.Trigger>
              <Tooltip.Portal>
                <Tooltip.Content side="bottom" sideOffset={6} className="z-50 max-w-56 rounded-md bg-primary px-2.5 py-1.5 text-xs text-primary-foreground shadow-md">
                  Se abre en el equipo donde corre Gennie.
                </Tooltip.Content>
              </Tooltip.Portal>
            </Tooltip.Root>
          </Tooltip.Provider>}
          <Button size="sm" className="max-sm:text-xs max-[359px]:has-[>svg]:px-1.5" disabled={!snapshot || !chatEnabled || !assistant?.enabled || busy || snapshot.busy} onClick={() => void newChat()}><Plus /> Nuevo chat</Button>
        </div>
      </header>
      <main ref={main} className="workspace min-h-0 flex-1 overflow-auto" id="main">
        <div className={`flex min-h-full w-full min-w-0 flex-col px-4 pt-6 pb-6 md:px-6 ${page === "chats" ? "lg:h-full" : ""}`}>
          <div className="mb-5 flex shrink-0 flex-wrap items-center justify-between gap-x-3 gap-y-2">
            <h1 className="page-title">{title}</h1>
            {page === "overview" && snapshot?.timezone && <span title="Zona horaria de los encargos" className="mono-data subtle rounded-full border bg-card px-2.5 py-1">{snapshot.timezone}</span>}
            {page === "chats" && snapshot?.assignments_enabled && <ProactivityActivity timezone={snapshot.timezone} />}
          </div>
          {page === "users" && session.is_admin && <UsersPage />}
          {page === "account" && <AccountPage session={session} onSession={onSession} />}
          {!snapshot && page !== "users" && page !== "account" && <div role="status" aria-label="Cargando Gennie" className="grid gap-5"><Skeleton className="h-24" /><Skeleton className="h-54" /><Skeleton className="h-40" /></div>}
          {snapshot && <>
            {page === "overview" && <Overview assignmentActions={assignmentActions} snapshot={snapshot} busy={busy} onOpenAssignment={showAssignment} onOpenChat={openChat}
              onAssignments={() => navigate("assignments")} onChats={() => navigate("chats")} onSettings={() => navigate("settings")}
              onConnect={connect} />}
            <section hidden={page !== "chats"} aria-label="Conversaciones" className="min-w-0 grow lg:min-h-88">
              <Chat conversationActions={conversationActions} snapshot={snapshot} assistant={assistant} visible={page === "chats"} busy={busy} onAction={action} onSelect={openChat} onNew={() => void newChat()} />
            </section>
            {page === "assignments" && <Card className="surface min-w-0 grow">
              <div className="flex flex-wrap items-center gap-3 border-b px-3 py-2.5">
                <Tabs value={assignmentFilter} onValueChange={setAssignmentFilter} className="min-w-0">
                  <TabsList aria-label="Estado de encargos" className="h-auto max-w-full flex-wrap justify-start"><TabsTrigger value="all">Todos</TabsTrigger><TabsTrigger value="active">Activos</TabsTrigger>
                    <TabsTrigger value="scheduled">Programados</TabsTrigger><TabsTrigger value="completed">Completados</TabsTrigger></TabsList>
                </Tabs>
                <div className="ml-auto flex w-full min-w-0 items-center gap-2 sm:w-auto">
                  <div className="relative min-w-0 flex-1 sm:w-56">
                    <Search size={14} className="subtle absolute top-2.5 left-2.5" />
                    <Input aria-label="Filtrar encargos" className="h-8 pl-8" placeholder="Filtrar encargos…" value={assignmentSearch} onChange={event => setAssignmentSearch(event.target.value)} />
                  </div>
                  {snapshot.assignments_enabled && <Button size="sm" onClick={() => setAssignmentEdit("new")}><Plus /> Crear encargo</Button>}
                </div>
              </div>
              <AssignmentTable actionsFor={assignmentActions} items={filtered} zone={snapshot.timezone} onOpen={showAssignment}
                empty={<Empty icon={Inbox} title={!snapshot.assignments_enabled ? "Encargos desactivados" : query || assignmentFilter !== "all" ? "Sin coincidencias" : "Aún no hay encargos"}
                  action={snapshot.assignments_enabled && !query && assignmentFilter === "all" ? <Button size="sm" variant="outline" onClick={() => navigate("chats")}>Ir a Chats <ArrowRight /></Button> : undefined} />} />
              <div className="subtle mt-auto border-t px-4 py-2 text-xs">{filtered.length} de {snapshot.assignments.length} encargos</div>
            </Card>}
            {page === "plugins" && (snapshot.plugins_available
              ? <Plugins browserEnabled={snapshot.browser_available} tools={snapshot.tool_plugins ?? []} busy={busy} onBrowser={browser} />
              : <Card className="surface grow"><Empty icon={Boxes} title="Plugins desactivados"
                action={<Button size="sm" variant="outline" onClick={() => navigate("settings")}><Settings2 /> Abrir Ajustes</Button>} /></Card>)}
            {page === "employees" && <Employees assistants={snapshot.assistant_chats} runningIds={snapshot.running_employee_ids ?? []} />}
            {page === "settings" && <Settings snapshot={snapshot} diagnosticsAllowed={session.is_admin} busy={busy} onAction={action} />}
            <AssignmentDetails item={selectedAssignment} zone={snapshot.timezone} onClose={() => setDetail(null)}>
              {selectedAssignment && <>
                <AssignmentRecords key={selectedAssignment.id} item={selectedAssignment} />
                <div className="flex flex-wrap justify-end gap-2 border-t pt-3">
                  <Button size="sm" variant="outline" disabled={busy} onClick={() => editAssignment(selectedAssignment)}><Pencil /> Editar encargo</Button>
                  <ActionMenu key={selectedAssignment.id} label="Más acciones" icon={Ellipsis} actions={assignmentSecondaryActions(selectedAssignment)} />
                </div>
              </>}
            </AssignmentDetails>
            <Dialog open={!!rename} onOpenChange={open => { if (!open && !busy) setRename(null) }}>
              {rename && <DialogContent>
                <DialogHeader><DialogTitle>Renombrar chat</DialogTitle><DialogDescription>Cambia el nombre en el historial local.</DialogDescription></DialogHeader>
                <form className="grid gap-3" onSubmit={async event => {
                  event.preventDefault()
                  if (await action({ action: "rename_chat", id: rename.id, title: rename.title })) setRename(null)
                }}>
                  <Label htmlFor="chat-title">Nombre</Label>
                  <Input id="chat-title" value={rename.title} maxLength={200} required onChange={event => setRename({ ...rename, title: event.target.value })} />
                  <DialogFooter><Button disabled={busy || !rename.title.trim()}><Save /> Guardar</Button></DialogFooter>
                </form>
              </DialogContent>}
            </Dialog>
            {assignmentEdit && <AssignmentEditor item={assignmentEdit === "new" ? null : assignmentEdit} timezone={snapshot.timezone}
              busy={busy} onAction={action} onClose={() => setAssignmentEdit(null)} />}
          </>}
        </div>
      </main>
    </div>
    {notification && <Alert role={notification.kind === "error" ? "alert" : "status"}
      variant={notification.kind === "error" ? "destructive" : "default"}
      className="pointer-events-none fixed top-16 right-3 z-[60] w-[calc(100%-1.5rem)] max-w-sm pr-12 shadow-lg sm:right-6">
      {notification.kind === "error" ? <CircleAlert aria-hidden /> : <Check aria-hidden />}
      {notification.kind === "error" ? <>
        <AlertTitle>Aviso de Gennie</AlertTitle>
        <AlertDescription className="min-w-0 [overflow-wrap:anywhere]">{notification.message}</AlertDescription>
      </> : <AlertTitle className="line-clamp-none [overflow-wrap:anywhere]">{notification.message}</AlertTitle>}
      <Button type="button" variant="ghost" size="icon-sm" className="pointer-events-auto absolute top-2 right-2"
        aria-label="Cerrar aviso" onClick={() => setNotification(null)}><X /></Button>
    </Alert>}
    <CommandDialog open={palette} onOpenChange={open => { setPalette(open); if (!open) requestAnimationFrame(() => search.current?.focus()) }}
      title="Buscar en Gennie" description="Abre una sección, un asistente o un encargo." showCloseButton={false}>
      <CommandInput placeholder="Buscar en Gennie…" aria-label="Buscar en Gennie" />
      <CommandList>
        <CommandEmpty>Sin resultados</CommandEmpty>
        <CommandGroup heading="Secciones">
          {navigation.map(id => {
            const Icon = pages[id].icon
            return <CommandItem key={id} value={pages[id].label} onSelect={() => navigate(id)}><Icon /> {pages[id].label}<ArrowUpRight className="subtle ml-auto" /></CommandItem>
          })}
          {snapshot && <CommandItem disabled={!chatEnabled || !assistant?.enabled || busy || snapshot.busy} onSelect={() => void newChat()}><Plus /> Nuevo chat</CommandItem>}
        </CommandGroup>
        {!!snapshot?.assistant_chats.length && <CommandGroup heading="Asistentes">
          {snapshot.assistant_chats.map(item => <CommandItem key={item.id} value={`${item.name} ${item.id}`} onSelect={() => openChat(item.id)}>
            <MessageSquareText /><span className="truncate">{item.name}</span></CommandItem>)}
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
  return <Button variant="ghost" size="sm" aria-current={selected ? "page" : undefined}
    aria-label={label} title={label} onClick={onClick}
    className="w-full justify-center px-2 text-muted-foreground aria-[current=page]:bg-accent aria-[current=page]:text-primary md:justify-start">
    <Icon /><span className="hidden md:inline">{label}</span>
  </Button>
}

createRoot(document.getElementById("root")!).render(<AccessGate>{(session, onSession) => <App session={session} onSession={onSession} />}</AccessGate>)
