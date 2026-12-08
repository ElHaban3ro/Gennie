import { useState } from "react"
import { Bot, Check, Radio, Settings2, ShieldX, UserRound } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import type { NativeAction, Snapshot, TelegramAccount } from "./bridge"
import { Empty, Services, Status, type Tone } from "./overview"

const accessLabels: Record<TelegramAccount["access"], [string, Tone]> = {
  approved: ["Aprobado", "good"], blocked: ["Bloqueado", "neutral"], pending: ["Pendiente", "warn"],
}
const integrationLabels: Record<string, string> = {
  assignments: "Encargos", browser: "Gennie Web", llm: "Conversación", plugins: "Plugins",
  proactivity: "Proactividad", telegram: "Telegram", transcription: "Dictado", tts: "Narración", live: "Voz en vivo",
}

export function Settings({ snapshot, busy, onAction }: {
  snapshot: Snapshot; busy: boolean; onAction: (command: NativeAction) => Promise<Snapshot | null>
}) {
  const [name, setName] = useState<string | null>(null)
  const [decision, setDecision] = useState<{ account: TelegramAccount; access: "approved" | "blocked" } | null>(null)
  const bot = snapshot.telegram.id
  return <div className="work-grid">
    <div className="grid min-w-0 gap-5">
      <Card className="surface">
        <div className="surface-header"><h2 className="section-title"><Bot size={15} className="subtle" /> Asistente</h2>
          <Button variant="outline" size="sm" disabled={busy} onClick={() => setName(snapshot.assistant || "Gennie")}>Editar nombre</Button></div>
        <dl className="divide-y">{[
          ["Nombre", snapshot.assistant || "Gennie"], ["Modelo", snapshot.model || "—"], ["Esfuerzo", snapshot.effort || "—"], ["Zona horaria", snapshot.timezone || "—"],
        ].map(([key, value]) => <div key={key} className="flex min-h-10 items-center justify-between gap-3 px-4"><dt className="subtle">{key}</dt><dd>{value}</dd></div>)}</dl>
      </Card>
      <Card className="surface">
        <div className="surface-header"><h2 className="section-title"><Radio size={15} className="subtle" /> Acceso a Telegram</h2>
          {!!snapshot.telegram.uncertain && <Status tone="warn" label={`${snapshot.telegram.uncertain} entregas inciertas`} />}</div>
        {!snapshot.telegram.accounts.length ? <Empty icon={UserRound} title="Sin usuarios registrados"
          description={bot ? "Los usuarios aparecen aquí al escribir /start al bot." : snapshot.telegram.status || "Canal sin configurar."} />
          : <div className="divide-y">{snapshot.telegram.accounts.map(account => {
            const [label, tone] = accessLabels[account.access]
            return <div key={account.id} className="flex flex-wrap items-center gap-2 px-4 py-2.5">
              <div className="min-w-0 flex-1"><p className="truncate font-medium">{account.name || account.id}</p>
                {account.username && <p className="subtle truncate text-xs">@{account.username}</p>}</div>
              <Status label={label} tone={tone} />
              {account.access !== "approved" && <Button variant="outline" size="sm" disabled={!bot || busy}
                onClick={() => setDecision({ account, access: "approved" })}><Check /> Aprobar</Button>}
              {account.access !== "blocked" && <Button variant="outline" size="sm" disabled={!bot || busy}
                onClick={() => setDecision({ account, access: "blocked" })}><ShieldX /> Bloquear</Button>}
            </div>
          })}</div>}
      </Card>
    </div>
    <div className="grid min-w-0 gap-5">
      <Services snapshot={snapshot} onConnect={() => void onAction({ action: "connect" })} busy={busy} />
      {snapshot.general && <Card className="surface">
        <div className="surface-header"><h2 className="section-title"><Settings2 size={15} className="subtle" /> Integraciones</h2></div>
        <dl className="divide-y">{Object.entries(snapshot.general.integrations).map(([key, enabled]) =>
          <div key={key} className="flex min-h-9 items-center justify-between gap-2 px-4">
            <dt className="text-xs">{integrationLabels[key] || key}</dt>
            <dd><Status label={enabled ? "Activada" : "Desactivada"} tone={enabled ? "good" : "neutral"} /></dd>
          </div>)}</dl>
      </Card>}
    </div>
    <Dialog open={name !== null} onOpenChange={open => { if (!open && !busy) setName(null) }}>
      {name !== null && <DialogContent>
        <DialogHeader><DialogTitle>Editar nombre</DialogTitle><DialogDescription>Se muestra en las conversaciones de Gennie.</DialogDescription></DialogHeader>
        <form className="grid gap-3" onSubmit={async event => {
          event.preventDefault()
          if (await onAction({ action: "rename_assistant", name: name.trim() })) setName(null)
        }}>
          <Label htmlFor="assistant-name">Nombre del asistente</Label>
          <Input id="assistant-name" value={name} maxLength={200} onChange={event => setName(event.target.value)} />
          <DialogFooter><Button size="sm" disabled={busy || !name.trim()}>Guardar</Button></DialogFooter>
        </form>
        {snapshot.error && <p role="alert" className="text-destructive">{snapshot.error}</p>}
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
          }}>{decision.access === "approved" ? "Aprobar" : "Bloquear"}</Button>
        </DialogFooter>
        {snapshot.error && <p role="alert" className="text-destructive">{snapshot.error}</p>}
      </DialogContent>}
    </Dialog>
  </div>
}
