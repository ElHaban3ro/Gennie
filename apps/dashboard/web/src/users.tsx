import { useCallback, useEffect, useState, type FormEvent } from "react"
import { UserPlus } from "lucide-react"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { AccessError, ProfileFields, readProfile } from "./auth"
import { authRequest, RequestError, sessionEnded, type LocalSession } from "./bridge"

export function UsersPage() {
  const [users, setUsers] = useState<LocalSession[] | null>(null)
  const [loadError, setLoadError] = useState("")
  const [open, setOpen] = useState(false)
  const [pending, setPending] = useState(false)
  const [formError, setFormError] = useState("")

  const load = useCallback(async () => {
    setLoadError("")
    try {
      setUsers(await authRequest("users", {}))
    } catch (failure) {
      if (failure instanceof RequestError && failure.status === 401) window.dispatchEvent(new Event(sessionEnded))
      else setLoadError((failure as Error).message)
    }
  }, [])

  useEffect(() => { void load() }, [load])

  async function create(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (pending) return
    const data = new FormData(event.currentTarget)
    setPending(true)
    setFormError("")
    try {
      await authRequest("create-user", { ...readProfile(data), password: String(data.get("password")) })
      setOpen(false)
      await load()
    } catch (failure) {
      if (failure instanceof RequestError && failure.status === 401) window.dispatchEvent(new Event(sessionEnded))
      else setFormError((failure as Error).message)
    } finally {
      setPending(false)
    }
  }

  return <Dialog open={open} onOpenChange={next => {
    if (!pending) {
      setOpen(next)
      if (next) setFormError("")
    }
  }}>
    <Card className="surface w-full min-w-0 grow">
      <div className="surface-header flex-wrap py-2">
        <p className="text-sm text-muted-foreground">Estas cuentas tienen acceso al espacio de trabajo compartido.</p>
        <DialogTrigger asChild><Button size="sm" disabled={pending || !users}>
          <UserPlus /> Añadir usuario
        </Button></DialogTrigger>
      </div>
      {loadError ? <div className="grid justify-items-start gap-3 px-4 py-4">
        <AccessError message={loadError} />
        <Button variant="outline" size="sm" onClick={() => void load()}>Volver a intentar</Button>
      </div> : users ? <ul className="divide-y">
        {users.map(user => <li key={user.username} className="flex flex-wrap items-center justify-between gap-2 px-4 py-3">
          <span className="initial" aria-hidden>{Array.from(user.display_name || user.username)[0]?.toLocaleUpperCase()}</span>
          <div className="min-w-32 flex-1 pl-1">
            <p className="font-medium break-all">{user.display_name ?? user.username}</p>
            {user.display_name && <p className="mono-data subtle mt-1 break-all">{user.username}</p>}
          </div>
          <div className="flex flex-wrap gap-1.5">
            {user.is_admin && <Badge variant="outline">Administrador</Badge>}
            {user.must_change_password && <Badge variant="secondary" className="tone-warn">Contraseña pendiente</Badge>}
          </div>
        </li>)}
      </ul> : <p role="status" className="px-4 py-3 text-muted-foreground">Cargando usuarios…</p>}

    </Card>
      <DialogContent showCloseButton={!pending}>
        <DialogHeader>
          <DialogTitle>Añadir usuario</DialogTitle>
          <DialogDescription>La persona deberá cambiar su contraseña inicial al entrar.</DialogDescription>
        </DialogHeader>
        <form className="grid gap-4" onSubmit={create}>
          <ProfileFields pending={pending} />
          <div className="grid gap-2">
            <Label htmlFor="initial-user-password">Contraseña inicial</Label>
            <Input id="initial-user-password" name="password" type="password" autoComplete="new-password"
              required readOnly={pending} />
          </div>
          <AccessError message={formError} />
          <DialogFooter>
            <Button type="button" variant="outline" disabled={pending} onClick={() => setOpen(false)}>Cancelar</Button>
            <Button type="submit" disabled={pending} aria-busy={pending}>Crear usuario</Button>
          </DialogFooter>
        </form>
      </DialogContent>
  </Dialog>
}
