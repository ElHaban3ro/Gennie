import { useEffect, useState } from "react"
import { AudioLines, Check, Cpu, Download, Mic, Pencil, Radio, Save, Settings2, ShieldX, Unplug, UserRound } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { CheckboxField } from "@/components/ui/checkbox"
import { Select } from "@/components/ui/select"
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Label } from "@/components/ui/label"
import { request, type DashboardAction, type EmployeeCatalogue, type GeneralSettings, type Snapshot, type TelegramAccount } from "./bridge"
import { RowActions, type RowAction } from "./row-actions"
import { DictationForm, VoiceForm } from "./audio-settings"
import { Empty, Services, Status, type Tone } from "./overview"

const accessLabels: Record<TelegramAccount["access"], [string, Tone]> = {
  approved: ["Aprobado", "good"], blocked: ["Bloqueado", "neutral"], pending: ["Pendiente", "warn"],
}
const integrationLabels: Record<string, string> = {
  assignments: "Encargos", browser: "Gennie Web", llm: "Conversación", plugins: "Plugins",
  proactivity: "Proactividad", telegram: "Telegram", transcription: "Dictado", tts: "Narración", live: "Voz en vivo",
}

const sections = [
  { id: "voice", label: "Narración", icon: AudioLines },
  { id: "dictation", label: "Dictado", icon: Mic },
  { id: "integrations", label: "Integraciones", icon: Settings2 },
  { id: "telegram", label: "Telegram", icon: Radio },
  { id: "models", label: "Modelos y apariencia", icon: Cpu },
]
const panelClass = "grid min-w-0 content-start gap-4 data-[state=inactive]:hidden"

export function Settings({ snapshot, busy, onAction }: {
  snapshot: Snapshot; busy: boolean; onAction: (command: DashboardAction) => Promise<Snapshot | null>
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
  return <div className="max-w-5xl">
    <Tabs defaultValue="voice" className="gap-4">
      <TabsList aria-label="Secciones de ajustes" className="h-auto! w-full flex-wrap justify-start gap-1 p-1.5">
        {sections.map(({ id, label, icon: Icon }) => <TabsTrigger key={id} value={id} className="h-8 flex-none px-2.5">
          <Icon /> {label}
        </TabsTrigger>)}
      </TabsList>
      <TabsContent value="voice" forceMount className={panelClass}>
        {snapshot.voice_settings
          ? <VoiceForm settings={snapshot.voice_settings} snapshot={snapshot} busy={busy} onAction={onAction} />
          : <Card className="surface"><Empty icon={AudioLines} title="Narración desactivada" description="Puedes activarla desde Integraciones y reiniciar Gennie." /></Card>}
      </TabsContent>
      <TabsContent value="dictation" forceMount className={panelClass}>
        {snapshot.dictation_settings
          ? <DictationForm settings={snapshot.dictation_settings} snapshot={snapshot} busy={busy} onAction={onAction} />
          : <Card className="surface"><Empty icon={Mic} title="Dictado desactivado" description="Puedes activarlo desde Integraciones y reiniciar Gennie." /></Card>}
      </TabsContent>
      <TabsContent value="integrations" className={panelClass}>
        <Services snapshot={snapshot} showConversationModel={false} onConnect={() => void onAction({ action: "connect" })} busy={busy} />
        {snapshot.general && <Card className="surface">
          <div className="surface-header"><h2 className="section-title"><Settings2 size={15} className="subtle" /> Integraciones</h2><Button size="sm" variant="outline" disabled={busy} onClick={() => setGeneral(snapshot.general)}><Pencil /> Editar integraciones</Button></div>
          <dl className="divide-y">{Object.entries(snapshot.general.integrations).map(([key, enabled]) =>
            <div key={key} className="flex min-h-9 items-center justify-between gap-2 px-4">
              <dt className="text-xs">{integrationLabels[key] || key}</dt>
              <dd><Status label={enabled ? "Activada" : "Desactivada"} tone={enabled ? "good" : "neutral"} /></dd>
            </div>)}</dl>
        </Card>}
        {snapshot.timezone && <Card className="surface">
          <dl className="flex min-h-11 items-center justify-between gap-3 px-4">
            <dt className="font-medium">Zona horaria de Gennie</dt>
            <dd className="subtle">{snapshot.timezone}</dd>
          </dl>
        </Card>}
      </TabsContent>
      <TabsContent value="telegram" className={panelClass}>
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
                      ...profiles.filter(profile => (profile.enabled && profile.provider === "codex_chatgpt") || profile.id === account.profile)
                        .map(profile => ({ value: profile.id, label: profile.name })),
                    ]}
                    onValueChange={profile => void onAction({ action: "set_telegram_profile", bot, user: account.id, profile: profile || null })} /></div>}
                  {control}
                </div>
              }</RowActions>
            })}</div>}
        </Card>
      </TabsContent>
      <TabsContent value="models" className={panelClass}>
        <Card className="surface">
          <div className="surface-header"><h2 className="section-title">Modelos y apariencia</h2></div>
          <div className="grid gap-2 p-4">
            {snapshot.models.map(model => {
              const kind = model.kind === "dictation" ? "dictation" : "voice"
              const label = kind === "dictation" ? "Nemotron" : "Kokoro"
              const loaded = model.state === "ready"
              const available = !["disabled", "unavailable", "loading", "downloading"].includes(model.state)
              return <RowActions key={kind} label={label} direct actions={[{
                label: loaded ? "Liberar modelo" : "Cargar modelo", icon: loaded ? Unplug : Download, disabled: busy || !available || snapshot.live_active,
                run: () => void onAction({ action: "set_model", model: kind, loaded: !loaded }),
              }]}>{control =>
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span>{label}</span>{control}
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
          <Label htmlFor="live-mode">Modo de voz en vivo</Label>
          <Select id="live-mode" value={general.modes.live} disabled={busy}
            options={[{ value: "codex", label: "Codex Live" }, { value: "local", label: "Dictado y narración local" }]}
            onValueChange={live => setGeneral({ ...general, modes: { ...general.modes, live } })} />
          <fieldset className="grid gap-x-4 rounded-md border px-3 py-2 sm:grid-cols-2">
            <legend className="px-1 text-sm font-medium">Servicios e integraciones</legend>
            {Object.entries(general.integrations).map(([key, checked]) => <CheckboxField key={key}
              label={integrationLabels[key] || key} checked={checked} disabled={busy}
              onCheckedChange={enabled => setGeneral({ ...general, integrations: { ...general.integrations, [key]: enabled } })} />)}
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
        {snapshot.error && <p role="alert" className="text-destructive">{snapshot.error}</p>}
      </DialogContent>}
    </Dialog>
  </div>
}
