import { useState } from "react"
import { AudioLines, Save, Volume2 } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { CheckboxField } from "@/components/ui/checkbox"
import { Select } from "@/components/ui/select"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { modelStatus, Status } from "./overview"
import { type DashboardAction, type Snapshot, type VoiceSettings } from "./bridge"

export type SettingsAction = (command: DashboardAction) => Promise<Snapshot | null>

export function VoiceForm({ settings, snapshot, busy, onAction }: {
  settings: VoiceSettings; snapshot: Snapshot; busy: boolean; onAction: SettingsAction
}) {
  const [draft, setDraft] = useState(settings)
  const pending = snapshot.voice_save.pending
  const inworld = draft.provider === "inworld"
  const [status, tone] = modelStatus(settings.enabled ? snapshot.voice_status : "disabled")
  return <Card className="surface">
    <div className="surface-header"><h2 className="section-title"><AudioLines className="subtle" size={16} /> Narración</h2><Status label={status} tone={tone} /></div>
    <form className="grid items-start gap-5 border-t p-4 sm:grid-cols-2 sm:p-5" onSubmit={event => { event.preventDefault(); void onAction({ action: "save_voice", settings: draft }) }}>
      <div className="grid gap-1 border-b pb-4 sm:col-span-2">
        <CheckboxField label="Habilitar narración" checked={draft.enabled} disabled={busy || pending}
          onCheckedChange={enabled => setDraft({ ...draft, enabled })} />
        <p className="subtle text-xs">Usa la voz seleccionada en Live local y para responder a tus audios de Telegram. Los chats escritos siguen en texto.</p>
      </div>
      <div className="field">
        <Label htmlFor="voice-provider">Proveedor</Label>
        <Select id="voice-provider" value={draft.provider} disabled={busy || pending}
          options={[{ value: "kokoro", label: "Kokoro local" }, { value: "inworld", label: "Inworld remoto" }]}
          onValueChange={provider => setDraft({ ...draft, provider })} />
      </div>
      {inworld ? <>
        <div className="field">
          <Label htmlFor="inworld-voice">ID de voz Inworld</Label>
          <Input id="inworld-voice" value={draft.inworld_voice} onChange={event => setDraft({ ...draft, inworld_voice: event.target.value })} />
        </div>
        <div className="field">
          <Label htmlFor="inworld-language">Idioma</Label>
          <Input id="inworld-language" value={draft.inworld_language} onChange={event => setDraft({ ...draft, inworld_language: event.target.value })} />
        </div>
        <div className="field">
          <Label htmlFor="inworld-model">Modelo</Label>
          <Select id="inworld-model" value={draft.inworld_model} disabled={busy || pending}
            options={[{ value: "inworld-tts-2-flash", label: "TTS 2 Flash" }, { value: "inworld-tts-2", label: "TTS 2" }]}
            onValueChange={inworld_model => setDraft({ ...draft, inworld_model })} />
        </div>
        {draft.inworld_model === "inworld-tts-2-flash" && <div className="field">
            <Label htmlFor="inworld-delivery">Interpretación</Label>
            <Select id="inworld-delivery" value={draft.inworld_delivery} disabled={busy || pending}
              options={[{ value: "STABLE", label: "Estable" }, { value: "BALANCED", label: "Equilibrada" }, { value: "CREATIVE", label: "Creativa" }]}
              onValueChange={inworld_delivery => setDraft({ ...draft, inworld_delivery })} />
        </div>}
        <div className="field">
          <Label htmlFor="inworld-normalization">Normalización</Label>
          <Select id="inworld-normalization" value={draft.inworld_normalization} disabled={busy || pending}
            options={[{ value: "AUTO", label: "Automática" }, { value: "ON", label: "Activada" }, { value: "OFF", label: "Desactivada" }]}
            onValueChange={inworld_normalization => setDraft({ ...draft, inworld_normalization })} />
        </div>
      </> : <>
        <div className="field">
          <Label htmlFor="kokoro-voice">Voz de Kokoro</Label>
          <Select id="kokoro-voice" value={draft.voice} disabled={busy || pending}
            options={[{ value: "ef_dora", label: "Dora" }, { value: "em_alex", label: "Álex" }, { value: "em_santa", label: "Santa" }]}
            onValueChange={voice => setDraft({ ...draft, voice })} />
        </div>
        <div className="field">
          <Label htmlFor="voice-unload">Liberar modelo después de (minutos)</Label>
          <Input id="voice-unload" type="number" min={1} max={120} placeholder="Mantener cargado" value={draft.unload_minutes ?? ""}
            onChange={event => setDraft({ ...draft, unload_minutes: event.target.value === "" ? null : Number(event.target.value) })} />
        </div>
      </>}
      <div className="field">
        <Label htmlFor="voice-speed">Velocidad (%)</Label>
        <Input id="voice-speed" type="number" min={inworld ? 50 : 70} max={inworld ? 150 : 130} required
          value={draft.speed_percent} onChange={event => setDraft({ ...draft, speed_percent: Number(event.target.value) })} />
      </div>
      {snapshot.voice_save.error && <p role="alert" className="text-destructive sm:col-span-2">{snapshot.voice_save.error}</p>}
      {snapshot.voice_save.revision > 0 && !pending && !snapshot.voice_save.error && <p className="subtle text-xs sm:col-span-2">Último guardado confirmado.</p>}
      {inworld && <p className="subtle text-xs sm:col-span-2">Inworld procesa el texto fuera del equipo. Probar y usar esta voz puede generar cargos.</p>}
      <div className="flex flex-wrap items-center justify-end gap-2 border-t pt-4 sm:col-span-2">
        <Button size="sm" disabled={busy || pending}><Save /> {pending ? "Guardando…" : "Guardar narración"}</Button>
        <Button type="button" size="sm" variant="outline" disabled={busy || pending}
          onClick={() => void onAction({ action: "preview_voice", settings: draft })}><Volume2 /> Probar voz</Button>
      </div>
    </form>
  </Card>
}
