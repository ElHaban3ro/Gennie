import { useState, type FormEvent } from "react"
import { ChevronRight, KeyRound, LogOut, Save, UserRound } from "lucide-react"
import { Badge } from "@/components/ui/badge"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog"
import { AccessError, PasswordForm, ProfileFields, readProfile } from "./auth"
import { authRequest, RequestError, type LocalSession } from "./bridge"

export function AccountPage({ session, onSession }: {
  session: LocalSession
  onSession: (session: LocalSession | null) => void
}) {
  const [pending, setPending] = useState(false)
  const [error, setError] = useState("")
  const [notice, setNotice] = useState("")
  const [securityError, setSecurityError] = useState("")
  const [securityNotice, setSecurityNotice] = useState("")
  const [passwordOpen, setPasswordOpen] = useState(false)
  const [changingPassword, setChangingPassword] = useState(false)

  async function run(operation: () => Promise<void>, reportError = setError) {
    if (pending) return
    setPending(true)
    reportError("")
    try {
      await operation()
    } catch (failure) {
      if (failure instanceof RequestError && failure.status === 401) onSession(null)
      else reportError((failure as Error).message)
    } finally {
      setPending(false)
    }
  }

  function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    setNotice("")
    const form = event.currentTarget
    const profile = readProfile(new FormData(form))
    void run(async () => {
      onSession(await authRequest("profile", profile))
      form.reset()
      setNotice("Perfil actualizado.")
    })
  }

  return <div className="w-full max-w-3xl">
    <header className="flex items-center gap-4 border-b pt-1 pb-6 sm:gap-5">
      <span className="icon-tile size-13 sm:size-14"><UserRound className="size-6" aria-hidden /></span>
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
          <p className="min-w-0 text-xl leading-tight font-semibold tracking-tight break-words sm:text-2xl">
            {session.display_name ?? session.username}
          </p>
          {session.is_admin && <Badge variant="outline">Administrador</Badge>}
        </div>
        {session.display_name && <p className="mono-data subtle mt-1.5 break-all">@{session.username}</p>}
      </div>
    </header>

    <section aria-labelledby="account-profile-heading" className="border-b py-6">
      <h2 id="account-profile-heading" className="text-base font-semibold tracking-tight">Perfil</h2>
      <form className="mt-4 grid max-w-md min-w-0 gap-4" onSubmit={save} onChange={() => setNotice("")}>
        <ProfileFields key={JSON.stringify([session.username, session.display_name])} profile={session} pending={pending} />
        <AccessError message={error} />
        <div className="flex flex-wrap items-center gap-3">
          <Button type="submit" disabled={pending} aria-busy={pending}><Save /> Guardar perfil</Button>
          {notice && <p role="status" className="text-sm text-muted-foreground">{notice}</p>}
        </div>
      </form>
    </section>

    <section aria-labelledby="account-security-heading" className="pt-6">
      <h2 id="account-security-heading" className="text-base font-semibold tracking-tight">Seguridad</h2>
      <div className="mt-2">
        <Dialog open={passwordOpen} onOpenChange={next => {
          if (!changingPassword) {
            setPasswordOpen(next)
            if (next) setSecurityNotice("")
          }
        }}>
          <DialogTrigger asChild>
            <Button type="button" variant="ghost" className="min-h-11 w-full justify-start" disabled={pending}>
              <KeyRound className="text-muted-foreground" aria-hidden /> Cambiar contraseña
              <ChevronRight className="ml-auto text-muted-foreground" aria-hidden />
            </Button>
          </DialogTrigger>
          <DialogContent showCloseButton={!changingPassword}>
            <DialogHeader>
              <DialogTitle>Cambiar contraseña</DialogTitle>
              <DialogDescription>Al cambiarla, se cerrarán las otras sesiones de esta cuenta.</DialogDescription>
            </DialogHeader>
            <PasswordForm session={session} onPending={setChangingPassword} onSession={next => {
              onSession(next)
              setPasswordOpen(false)
              if (next) setSecurityNotice("Contraseña actualizada.")
            }} />
          </DialogContent>
        </Dialog>
        <div className="border-t">
          <Button type="button" variant="ghost" className="min-h-11 w-full justify-start" disabled={pending} onClick={() => void run(async () => {
            await authRequest("logout", {})
            onSession(null)
          }, setSecurityError)}>
            <LogOut className="text-muted-foreground" aria-hidden /> Cerrar sesión
          </Button>
        </div>
      </div>
      {securityError && <div className="mt-3"><AccessError message={securityError} /></div>}
      {securityNotice && <p role="status" className="mt-3 text-sm text-muted-foreground">{securityNotice}</p>}
    </section>
  </div>
}
