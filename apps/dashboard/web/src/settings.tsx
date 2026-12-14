import { useEffect, useState } from "react"
import { AudioLines, Check, Cpu, Download, Pencil, Radio, Save, Settings2, ShieldX, Unplug, UserRound } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { CheckboxField } from "@/components/ui/checkbox"
import { Select } from "@/components/ui/select"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { request, type DashboardAction, type EmployeeCatalogue, type GeneralSettings, type Snapshot, type TelegramAccount } from "./bridge"
import { RowActions, type RowAction } from "./row-actions"
import { VoiceForm } from "./audio-settings"
import { Empty, Services, Status, modelStatus, type Tone } from "./overview"
import { BrowserDebug } from "./browser-debug"

const accessLabels: Record<TelegramAccount["access"], [string, Tone]> = {
  approved: ["Aprobado", "good"], blocked: ["Bloqueado", "neutral"], pending: ["Pendiente", "warn"],
}
const integrationLabels: Record<string, string> = {
  assignments: "Encargos", browser: "Gennie Web", llm: "Conversación", plugins: "Plugins",
  proactivity: "Proactividad", telegram: "Telegram", transcription: "Transcripción de audio", tts: "Narración", live: "Voz de Telegram",
}

const sections = [
  { id: "voice", label: "Narración", icon: AudioLines },
  { id: "integrations", label: "Integraciones", icon: Settings2 },
  { id: "telegram", label: "Telegram", icon: Radio },
  { id: "models", label: "Modelos y apariencia", icon: Cpu },
]
const panelClass = "grid min-w-0 content-start gap-4 data-[state=inactive]:hidden"

function integrationEnabled(settings: GeneralSettings, key: string) {
  return settings.integrations[key] && (key !== "live" || settings.modes.live === "codex")
}

export function Settings({ snapshot, diagnosticsAllowed, busy, onAction }: {
  snapshot: Snapshot; diagnosticsAllowed: boolean; busy: boolean; onAction: (command: DashboardAction) => Promise<Snapshot | null>
}) {
  const [decision, setDecision] = useState<{ account: TelegramAccount; access: "approved" | "blocked" } | null>(null)
  const [general, setGeneral] = useState<GeneralSettings | null>(null)
  const [profiles, setProfiles] = useState<EmployeeCatalogue["profiles"]>([])
  const [profileError, setProfileError] = useState("")
  const bot = snapshot.telegram.id
  const hasAccounts = snapshot.telegram.accounts.length > 0
  useEffect(() => {
    if (!hasAccounts) return
    let current = true
    request<EmployeeCatalogue>({ action: "employees" }).then(
      catalogue => { if (current) setProfiles(catalogue.profiles) },
      error => { if (current) setProfileError(error.message) },
    )
    return () => { current = false }
  }, [hasAccounts])
  return <div className="flex min-w-0 grow flex-col">
    <Tabs defaultValue="voice" className="min-w-0 grow gap-4">
      <TabsList variant="line" aria-label="Secciones de ajustes" className="settings-tabs w-full justify-start border-b">
        {sections.map(({ id, label, icon: Icon }) => <TabsTrigger key={id} value={id} className="h-8 flex-none px-2.5">
          <Icon /> {label}
        </TabsTrigger>)}
      </TabsList>
      <TabsContent value="voice" forceMount className={panelClass}>
        {snapshot.voice_settings
          ? <VoiceForm settings={snapshot.voice_settings} snapshot={snapshot} busy={busy} onAction={onAction} />
          : <Card className="surface"><Empty icon={AudioLines} title="Narración desactivada" description="Puedes activarla desde Integraciones y reiniciar Gennie." /></Card>}
      </TabsContent>
      <TabsContent value="integrations" className={panelClass + " items-start xl:grid-cols-2"}>
        <Services snapshot={snapshot} showConversationModel={false} onConnect={() => void onAction({ action: "connect" })} busy={busy} />
        {snapshot.general && <Card className="surface">
          <div className="surface-header"><h2 className="section-title"><Settings2 size={15} className="subtle" /> Integraciones</h2><Button size="sm" disabled={busy} onClick={() => setGeneral(snapshot.general)}><Pencil /> Editar integraciones</Button></div>
          <dl className="divide-y">{Object.keys(snapshot.general.integrations).map(key => {
            const enabled = integrationEnabled(snapshot.general!, key)
            return (
            <div key={key} className="flex min-h-9 items-center justify-between gap-2 px-4">
              <dt className="text-xs">{integrationLabels[key] || key}</dt>
              <dd><Status label={enabled ? "Activada" : "Desactivada"} tone={enabled ? "good" : "neutral"} /></dd>
            </div>)
          })}</dl>
        </Card>}
        {diagnosticsAllowed && <div className="min-w-0 xl:col-span-full"><BrowserDebug /></div>}
        {snapshot.timezone && <Card className="surface xl:col-span-full">
          <dl className="flex min-h-11 items-center justify-between gap-3 px-4">
            <dt className="font-medium">Zona horaria de Gennie</dt>
            <dd className="subtle">{snapshot.timezone}</dd>
          </dl>
        </Card>}
      </TabsContent>
      <TabsContent value="telegram" className="grid min-w-0">
        <Card className="surface">
          <div className="surface-header"><h2 className="section-title"><Radio size={15} className="subtle" /> Acceso a Telegram</h2>
            {!!snapshot.telegram.uncertain && <Status tone="warn" label={`${snapshot.telegram.uncertain} entregas inciertas`} />}</div>
          {profileError && <p role="alert" className="p-3 text-destructive">{profileError}</p>}
          {!snapshot.telegram.accounts.length ? <Empty icon={UserRound} title="Sin usuarios registrados"
            description={bot ? "Los usuarios aparecen aquí al escribir /start al bot." : snapshot.telegram.status || "Canal sin configurar."} />
            : <div className="divide-y">{snapshot.telegram.accounts.map(account => {
              const [label, tone] = accessLabels[account.access]
              const actions: RowAction[] = []
              if (account.access !== "approved") actions.push({ label: "Aprobar", icon: Check, disabled: !bot || busy, run: () => setDecision({ account, access: "approved" }) })
              if (account.access !== "blocked") actions.push({ label: "Bloquear", icon: ShieldX, disabled: !bot || busy, run: () => setDecision({ account, access: "blocked" }) })
              return <RowActions key={account.id} label={account.name || account.id} actions={actions} direct>{control =>
                <div className="flex flex-wrap items-center gap-2 px-4 py-2.5">
                  <div className="min-w-0 flex-1"><p className="truncate font-medium">{account.name || account.id}</p>
                    {account.username && <p className="subtle truncate text-xs">@{account.username}</p>}</div>
                  <Status label={label} tone={tone} />
                  {bot && account.access === "approved" && <div onContextMenu={event => event.stopPropagation()} className="w-full sm:w-48"><Select className="w-full"
                    aria-label={`Perfil de Telegram de ${account.name || account.id}`} disabled={busy} value={account.profile ?? ""}
                    options={[
                      { value: "", label: "Perfil predeterminado" },
                      ...profiles.filter(profile => (profile.enabled && profile.role === "bot") || profile.id === account.profile)
                        .map(profile => ({ value: profile.id, label: profile.name })),
                    ]}
                    onValueChange={profile => void onAction({ action: "set_telegram_profile", bot, user: account.id, profile: profile || null })} /></div>}
                  {control}
                </div>
              }</RowActions>
            })}</div>}
        </Card>
      </TabsContent>
      <TabsContent value="models" className="grid min-w-0">
        <Card className="surface">
          <div className="surface-header"><h2 className="section-title">Modelos y apariencia</h2></div>
          <div className="grid gap-3 border-t p-5">
            {snapshot.models.map(model => {
              const loaded = model.state === "ready"
              const [label, tone] = modelStatus(model.state)
              const available = !["disabled", "unavailable", "loading", "downloading"].includes(model.state)
              return <RowActions key={model.kind} label="Kokoro" direct actions={[{
                label: loaded ? "Liberar modelo" : "Cargar modelo", icon: loaded ? Unplug : Download, disabled: busy || !available,
                run: () => void onAction({ action: "set_model", model: "voice", loaded: !loaded }),
              }]}>{control =>
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2"><span>Kokoro</span><Status label={label} tone={tone} /></div>{control}
                </div>
              }</RowActions>
            })}
            <CheckboxField label="Reducir movimiento" checked={snapshot.reduced_motion} disabled={busy}
              onCheckedChange={enabled => void onAction({ action: "save_motion", enabled })} />
          </div>
        </Card>
      </TabsContent>
    </Tabs>
    <Dialog open={!!general} onOpenChange={open => { if (!open && !busy) setGeneral(null) }}>
      {general && <DialogContent className="max-h-[85vh] overflow-auto">
        <DialogHeader><DialogTitle>Editar integraciones</DialogTitle><DialogDescription>Los cambios se aplican al reiniciar Gennie.</DialogDescription></DialogHeader>
        <form className="grid gap-3" onSubmit={async event => {
          event.preventDefault()
          if (await onAction({ action: "save_general", settings: general })) setGeneral(null)
        }}>
          <fieldset className="grid gap-x-4 rounded-md border px-3 py-2 sm:grid-cols-2">
            <legend className="px-1 text-sm font-medium">Servicios e integraciones</legend>
            {Object.keys(general.integrations).map(key => <CheckboxField key={key}
              label={integrationLabels[key] || key} checked={integrationEnabled(general, key)} disabled={busy}
              onCheckedChange={enabled => setGeneral({
                modes: key === "live" && enabled ? { ...general.modes, live: "codex" } : general.modes,
                integrations: { ...general.integrations, [key]: enabled },
              })} />)}
          </fieldset>
          <DialogFooter><Button disabled={busy}><Save /> Guardar integraciones</Button></DialogFooter>
        </form>
      </DialogContent>}
    </Dialog>
    <Dialog open={!!decision} onOpenChange={open => { if (!open && !busy) setDecision(null) }}>
      {decision && <DialogContent>
        <DialogHeader><DialogTitle>{decision.access === "approved" ? "Aprobar acceso" : "Bloquear acceso"}</DialogTitle>
          <DialogDescription>{decision.account.name || decision.account.id}</DialogDescription></DialogHeader>
        <DialogFooter>
          <Button variant="outline" size="sm" disabled={busy} onClick={() => setDecision(null)}>Cancelar</Button>
          <Button size="sm" disabled={!bot || busy} onClick={async () => {
            if (bot && await onAction({ action: "set_telegram_access", user: decision.account.id, access: decision.access, bot })) setDecision(null)
          }}>{decision.access === "approved" ? <Check /> : <ShieldX />}{decision.access === "approved" ? "Aprobar" : "Bloquear"}</Button>
        </DialogFooter>
      </DialogContent>}
    </Dialog>
  </div>
}
