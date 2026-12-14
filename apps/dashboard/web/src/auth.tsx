import { useCallback, useEffect, useId, useState, type FormEvent, type ReactNode } from "react"
import { ArrowRight, CircleAlert, LoaderCircle, LogOut } from "lucide-react"
import { Alert, AlertDescription } from "@/components/ui/alert"
import { Button } from "@/components/ui/button"
import { Card, CardContent, CardDescription, CardHeader } from "@/components/ui/card"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { advanceSession, authRequest, RequestError, sessionEnded, type LocalProfile, type LocalSession } from "./bridge"

export function GennieMark() {
  return <svg aria-hidden viewBox="0 0 32 32" className="size-8 shrink-0 text-primary">
    <rect width="32" height="32" rx="10" fill="currentColor" />
    <path d="M7.5 14v4m4.25-8v12M16 6.5v19M20.25 11v10m4.25-7v4"
      stroke="var(--color-primary-foreground)" strokeWidth="2.6" strokeLinecap="round" />
  </svg>
}

export function AccessGate({ children }: { children: (session: LocalSession, onSession: (session: LocalSession | null) => void) => ReactNode }) {
  const [session, setSession] = useState<LocalSession | null | undefined>(undefined)
  const [error, setError] = useState("")
  const updateSession = useCallback((next: LocalSession | null) => {
    advanceSession()
    setError("")
    setSession(next)
  }, [])
  const checkSession = useCallback(async () => {
    setError("")
    try {
      updateSession(await authRequest("session", {}))
    } catch (failure) {
      if (failure instanceof RequestError && failure.status === 401) updateSession(null)
      else setError((failure as Error).message)
    }
  }, [updateSession])

  useEffect(() => {
    function endSession() { updateSession(null) }
    window.addEventListener(sessionEnded, endSession)
    void checkSession()
    return () => window.removeEventListener(sessionEnded, endSession)
  }, [checkSession, updateSession])

  if (session === undefined) {
    return <AccessPage title={error ? "Acceso a Gennie" : "Comprobando sesión"}>
      {error ? <div className="grid gap-4">
        <AccessError message={error} />
        <Button onClick={() => void checkSession()}>Volver a intentar</Button>
      </div> : <LoaderCircle aria-label="Cargando" role="status" className="size-5 motion-safe:animate-spin text-primary" />}
    </AccessPage>
  }
  if (!session) return <Login onLogin={updateSession} />
  if (session.must_change_password) {
    return <AccessPage title="Cambiar contraseña" description="Cambia la contraseña inicial para abrir el dashboard.">
      <PasswordForm session={session} onSession={updateSession} />
    </AccessPage>
  }
  return children(session, updateSession)
}

function AccessPage({ title, description, children }: { title: string; description?: string; children: ReactNode }) {
  return <main className="access-page">
    <svg aria-hidden viewBox="0 0 1440 480" preserveAspectRatio="none" className="access-wave">
      {Array.from({ length: 34 }, (_, i) => (
        <path key={i} fill="none" stroke="currentColor" opacity={0.08 + i * .008}
          d={`M-10 ${315 + i * 3} C255 ${310 - i * 19},260 ${-125 + i * 21},600 250 S1070 ${720 - 23 * i},1450 ${115 + i * 4}`} />
      ))}
    </svg>
    <div className="relative grid w-full max-w-[25rem] gap-6">
      <div className="flex items-center justify-center gap-2.5">
        <GennieMark />
        <span className="text-2xl font-[720] tracking-[-0.045em]">Gennie<span className="text-primary">.</span></span>
      </div>
      <Card className="gap-6 rounded-2xl py-7 shadow-xl sm:px-2">
        <CardHeader>
          <h1 className="page-title text-2xl">{title}</h1>
          {description && <CardDescription>{description}</CardDescription>}
        </CardHeader>
        <CardContent>{children}</CardContent>
      </Card>
    </div>
  </main>
}

export function AccessError({ message }: { message: string }) {
  return message ? <Alert variant="destructive">
    <CircleAlert aria-hidden />
    <AlertDescription>{message}</AlertDescription>
  </Alert> : null
}

function Login({ onLogin }: { onLogin: (session: LocalSession) => void }) {
  const [error, setError] = useState("")
  const [pending, setPending] = useState(false)

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (pending) return
    const values = new FormData(event.currentTarget)
    setError("")
    setPending(true)
    try {
      onLogin(await authRequest("login", {
        username: String(values.get("username")),
        password: String(values.get("password")),
      }))
    } catch (failure) {
      setError((failure as Error).message)
    } finally {
      setPending(false)
    }
  }

  return <AccessPage title="Iniciar sesión" description="Entra a tu espacio de trabajo local.">
    <form className="grid gap-4" onSubmit={submit}>
      <div className="grid gap-2">
        <Label htmlFor="auth-username">Usuario</Label>
        <Input id="auth-username" name="username" autoComplete="username" autoCapitalize="none" spellCheck={false}
          maxLength={128} required readOnly={pending} />
      </div>
      <div className="grid gap-2">
        <Label htmlFor="auth-password">Contraseña</Label>
        <Input id="auth-password" name="password" type="password" autoComplete="current-password"
          required readOnly={pending} />
      </div>
      <AccessError message={error} />
      <Button className="mt-1" type="submit" disabled={pending} aria-busy={pending}>
        {pending ? <LoaderCircle className="motion-safe:animate-spin" /> : <ArrowRight />}
        Entrar
      </Button>
    </form>
  </AccessPage>
}

export function PasswordForm({ session, onSession, onPending }: {
  session: LocalSession
  onSession: (session: LocalSession | null) => void
  onPending?: (pending: boolean) => void
}) {
  const [error, setError] = useState("")
  const [pending, setPending] = useState<"password" | "logout" | null>(null)
  const requiredChange = session.must_change_password

  function handleFailure(failure: unknown) {
    if (failure instanceof RequestError && failure.status === 401) onSession(null)
    else setError((failure as Error).message)
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault()
    if (pending) return
    const values = new FormData(event.currentTarget)
    const replacement = String(values.get("new_password"))
    if (replacement !== values.get("confirmation")) {
      setError("Las contraseñas nuevas deben coincidir.")
      return
    }
    setError("")
    setPending("password")
    onPending?.(true)
    try {
      onSession(await authRequest("password", {
        current_password: String(values.get("current_password")),
        new_password: replacement,
      }))
    } catch (failure) {
      handleFailure(failure)
    } finally {
      setPending(null)
      onPending?.(false)
    }
  }

  async function signOut() {
    setError("")
    setPending("logout")
    try {
      await authRequest("logout", {})
      onSession(null)
    } catch (failure) {
      handleFailure(failure)
    } finally {
      setPending(null)
    }
  }

  return <form className="grid gap-4" onSubmit={submit}>
    <input type="hidden" name="username" autoComplete="username" value={session.username} />
    <div className="grid gap-2">
      <Label htmlFor="auth-current">Contraseña actual</Label>
      <Input id="auth-current" name="current_password" type="password" autoComplete="current-password"
        required readOnly={!!pending} />
    </div>
    <div className="grid gap-2">
      <Label htmlFor="auth-new">Nueva contraseña</Label>
      <Input id="auth-new" name="new_password" type="password" autoComplete="new-password"
        required readOnly={!!pending} />
    </div>
    <div className="grid gap-2">
      <Label htmlFor="auth-confirmation">Confirmar nueva contraseña</Label>
      <Input id="auth-confirmation" name="confirmation" type="password" autoComplete="new-password"
        required readOnly={!!pending} />
    </div>
    <AccessError message={error} />
    <div className={requiredChange ? "grid gap-4" : "flex justify-end"}>
      <Button type="submit" disabled={!!pending} aria-busy={pending === "password"}>
        {pending === "password" && <LoaderCircle className="motion-safe:animate-spin" />}
        {requiredChange ? "Cambiar y entrar" : "Guardar contraseña"}
      </Button>
      {requiredChange && <Button type="button" variant="ghost" className="ml-auto text-muted-foreground"
        disabled={!!pending} onClick={() => void signOut()}>
        {pending === "logout" ? <LoaderCircle className="motion-safe:animate-spin" /> : <LogOut />}
        Cerrar sesión
      </Button>}
    </div>
  </form>
}

export function ProfileFields({ profile, pending }: { profile?: LocalSession; pending: boolean }) {
  const id = useId()
  return <>
    <div className="grid gap-2">
      <Label htmlFor={`${id}-username`}>Usuario</Label>
      <Input id={`${id}-username`} name="username" defaultValue={profile?.username}
        autoComplete={profile ? "username" : "off"} autoCapitalize="none" spellCheck={false}
        maxLength={128} required readOnly={pending} />
    </div>
    <div className="grid gap-2">
      <Label htmlFor={`${id}-name`}>Nombre visible <span className="text-muted-foreground">(opcional)</span></Label>
      <Input id={`${id}-name`} name="display_name" defaultValue={profile?.display_name ?? ""}
        autoComplete={profile ? "name" : "off"} maxLength={100} readOnly={pending} />
    </div>
  </>
}

export function readProfile(form: FormData): LocalProfile {
  return {
    username: String(form.get("username")),
    display_name: String(form.get("display_name")),
  }
}
