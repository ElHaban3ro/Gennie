import { useState } from "react"
import {
  Boxes, ChevronRight, ClipboardList, ContactRound, Ellipsis, LayoutDashboard,
  MessageSquareText, Settings2, UserRound, Users,
} from "lucide-react"
import { Popover } from "radix-ui"
import { Button } from "@/components/ui/button"
import { GennieMark } from "./auth"
import type { LocalSession } from "./bridge"

export const pages = {
  overview: { label: "Resumen", title: "Resumen", icon: LayoutDashboard },
  chats: { label: "Chats", title: "Conversaciones", icon: MessageSquareText },
  assignments: { label: "Encargos", title: "Encargos", icon: ClipboardList },
  plugins: { label: "Plugins", title: "Plugins", icon: Boxes },
  employees: { label: "Empleados", title: "Empleados", icon: ContactRound },
  users: { label: "Usuarios", title: "Usuarios", icon: Users },
  settings: { label: "Ajustes", title: "Ajustes", icon: Settings2 },
  account: { label: "Mi cuenta", title: "Mi cuenta", icon: UserRound },
}
export type Page = keyof typeof pages
const primary: Page[] = ["overview", "chats", "assignments", "plugins"]

export function sections(admin: boolean): Page[] {
  return [...primary, "employees", ...(admin ? ["users" as const] : []), "settings", "account"]
}

export function WorkspaceNav({ session, page, navigate }: {
  session: LocalSession; page: Page; navigate: (page: Page) => void
}) {
  const [open, setOpen] = useState(false)
  const name = session.display_name || session.username
  function item(id: Page) {
    const { label, icon: Icon } = pages[id]
    return <Button key={id} variant="ghost" aria-current={page === id ? "page" : undefined}
      aria-label={label} title={label} className="nav-item" onClick={() => { setOpen(false); navigate(id) }}>
      <Icon /><span>{label}</span>
    </Button>
  }
  return <aside className="workspace-nav">
    <Button variant="ghost" className="brand-link" onClick={() => navigate("overview")} aria-label="Gennie, resumen">
      <GennieMark /><span>Gennie<span className="text-primary">.</span></span>
    </Button>
    <nav aria-label="Navegación principal">
      <div className="nav-group">
        <p className="nav-heading">Espacio de trabajo</p>
        {primary.map(item)}
      </div>
      <div className="nav-group hidden sm:grid">
        <p className="nav-heading">Gestión</p>
        {item("employees")}
        {session.is_admin && item("users")}
      </div>
      <div className="mt-auto hidden min-w-0 gap-3 sm:grid">
        {item("settings")}
        <div className="border-t pt-3">
          <Button variant="ghost" aria-label="Mi cuenta" title="Mi cuenta" className="nav-profile"
            aria-current={page === "account" ? "page" : undefined} onClick={() => navigate("account")}>
            <span className="initial">{Array.from(name)[0]?.toLocaleUpperCase()}</span>
            <span className="hidden min-w-0 flex-1 text-left lg:block">
              <span className="block truncate font-semibold">{name}</span>
              <span className="subtle block text-xs font-normal">Mi cuenta</span>
            </span>
            <ChevronRight className="subtle hidden lg:block" />
          </Button>
        </div>
      </div>
      <Popover.Root open={open} onOpenChange={setOpen}>
        <Popover.Trigger asChild>
          <Button variant="ghost" className="nav-item sm:hidden" data-selected={!primary.includes(page)}>
            <Ellipsis /><span>Más</span>
          </Button>
        </Popover.Trigger>
        <Popover.Portal>
          <Popover.Content side="top" align="end" collisionPadding={8} sideOffset={8}
            className="nav-menu z-50 grid w-52 gap-1 rounded-xl border bg-popover p-2 shadow-xl sm:hidden" aria-label="Más secciones">
            {sections(session.is_admin).slice(primary.length).map(item)}
          </Popover.Content>
        </Popover.Portal>
      </Popover.Root>
    </nav>
  </aside>
}
