import { useEffect, useState } from "react"
import { Keyboard, Save, Volume2 } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Card } from "@/components/ui/card"
import { CheckboxField } from "@/components/ui/checkbox"
import { Select } from "@/components/ui/select"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"
import { modelStatus, Status } from "./overview"
import { request, type DashboardAction, type DictationSettings, type Snapshot, type VoiceSettings } from "./bridge"

export type SettingsAction = (command: DashboardAction) => Promise<Snapshot | null>

export function VoiceForm({ settings, snapshot, busy, onAction }: {
  settings: VoiceSettings; snapshot: Snapshot; busy: boolean; onAction: SettingsAction
}) {
  const [draft, setDraft] = useState(settings)
  const pending = snapshot.voice_save.pending
  const inworld = draft.provider === "inworld"
  const [status, tone] = modelStatus(settings.enabled ? snapshot.voice_status : "disabled")
  return <Card className="surface">
    <div className="surface-header"><h2 className="section-title">Narración</h2><Status label={status} tone={tone} /></div>
    <form className="grid gap-x-4 gap-y-4 p-4 sm:grid-cols-2 sm:p-5" onSubmit={event => { event.preventDefault(); void onAction({ action: "save_voice", settings: draft }) }}>
      <div className="sm:col-span-2"><CheckboxField label="Habilitar narración" checked={draft.enabled} disabled={busy || pending}
        onCheckedChange={enabled => setDraft({ ...draft, enabled })} /></div>
      <div className="grid gap-2">
        <Label htmlFor="voice-provider">Proveedor</Label>
        <Select id="voice-provider" value={draft.provider} disabled={busy || pending}
          options={[{ value: "kokoro", label: "Kokoro local" }, { value: "inworld", label: "Inworld remoto" }]}
          onValueChange={provider => setDraft({ ...draft, provider })} />
      </div>
      {inworld ? <>
        <div className="grid gap-2">
          <Label htmlFor="inworld-voice">ID de voz Inworld</Label>
          <Input id="inworld-voice" value={draft.inworld_voice} onChange={event => setDraft({ ...draft, inworld_voice: event.target.value })} />
        </div>
        <div className="grid gap-2">
          <Label htmlFor="inworld-language">Idioma</Label>
          <Input id="inworld-language" value={draft.inworld_language} onChange={event => setDraft({ ...draft, inworld_language: event.target.value })} />
        </div>
        <div className="grid gap-2">
          <Label htmlFor="inworld-model">Modelo</Label>
          <Select id="inworld-model" value={draft.inworld_model} disabled={busy || pending}
            options={[{ value: "inworld-tts-2-flash", label: "TTS 2 Flash" }, { value: "inworld-tts-2", label: "TTS 2" }]}
            onValueChange={inworld_model => setDraft({ ...draft, inworld_model })} />
        </div>
        {draft.inworld_model === "inworld-tts-2-flash" && <div className="grid gap-2">
            <Label htmlFor="inworld-delivery">Interpretación</Label>
            <Select id="inworld-delivery" value={draft.inworld_delivery} disabled={busy || pending}
              options={[{ value: "STABLE", label: "Estable" }, { value: "BALANCED", label: "Equilibrada" }, { value: "CREATIVE", label: "Creativa" }]}
              onValueChange={inworld_delivery => setDraft({ ...draft, inworld_delivery })} />
        </div>}
        <div className="grid gap-2">
          <Label htmlFor="inworld-normalization">Normalización</Label>
          <Select id="inworld-normalization" value={draft.inworld_normalization} disabled={busy || pending}
            options={[{ value: "AUTO", label: "Automática" }, { value: "ON", label: "Activada" }, { value: "OFF", label: "Desactivada" }]}
            onValueChange={inworld_normalization => setDraft({ ...draft, inworld_normalization })} />
        </div>
      </> : <>
        <div className="grid gap-2">
          <Label htmlFor="kokoro-voice">Voz de Kokoro</Label>
          <Select id="kokoro-voice" value={draft.voice} disabled={busy || pending}
            options={[{ value: "ef_dora", label: "Dora" }, { value: "em_alex", label: "Álex" }, { value: "em_santa", label: "Santa" }]}
            onValueChange={voice => setDraft({ ...draft, voice })} />
        </div>
        <div className="grid gap-2">
          <Label htmlFor="voice-unload">Liberar modelo después de (minutos)</Label>
          <Input id="voice-unload" type="number" min={1} max={120} placeholder="Mantener cargado" value={draft.unload_minutes ?? ""}
            onChange={event => setDraft({ ...draft, unload_minutes: event.target.value === "" ? null : Number(event.target.value) })} />
        </div>
      </>}
      <div className="grid gap-2">
        <Label htmlFor="voice-speed">Velocidad (%)</Label>
        <Input id="voice-speed" type="number" min={inworld ? 50 : 70} max={inworld ? 150 : 130} required
          value={draft.speed_percent} onChange={event => setDraft({ ...draft, speed_percent: Number(event.target.value) })} />
      </div>
      {snapshot.voice_save.error && <p role="alert" className="text-destructive sm:col-span-2">{snapshot.voice_save.error}</p>}
      {snapshot.voice_save.revision > 0 && !pending && !snapshot.voice_save.error && <p className="subtle text-xs sm:col-span-2">Último guardado confirmado.</p>}
      <div className="flex flex-wrap gap-2 sm:col-span-2">
        <Button size="sm" disabled={busy || pending}><Save /> {pending ? "Guardando…" : "Guardar narración"}</Button>
        <Button type="button" size="sm" variant="outline" disabled={busy || pending || snapshot.live_active}
          onClick={() => void onAction({ action: "preview_voice", settings: draft })}><Volume2 /> Probar voz</Button>
      </div>
    </form>
  </Card>
}

export function DictationForm({ settings, snapshot, busy, onAction }: {
  settings: DictationSettings; snapshot: Snapshot; busy: boolean; onAction: SettingsAction
}) {
  const [draft, setDraft] = useState(settings)
  const [microphones, setMicrophones] = useState<string[]>([])
  const [error, setError] = useState("")
  const pending = snapshot.dictation_save.pending
  const [status, tone] = modelStatus(settings.enabled ? snapshot.dictation_status : "disabled")
  useEffect(() => {
    let current = true
    request<string[]>({ action: "microphones" }).then(
      inputs => { if (current) setMicrophones(inputs) },
      error => { if (current) setError(error.message) },
    )
    return () => { current = false }
  }, [])
  const available = [...new Set([...(draft.microphone ? [draft.microphone] : []), ...microphones])]
  return <Card className="surface">
    <div className="surface-header"><h2 className="section-title">Dictado Nemotron</h2><Status label={status} tone={tone} /></div>
    <form className="grid gap-x-4 gap-y-4 p-4 sm:grid-cols-2 sm:p-5" onSubmit={event => { event.preventDefault(); void onAction({ action: "save_dictation", settings: draft }) }}>
      <div className="sm:col-span-2"><CheckboxField label="Habilitar dictado" checked={draft.enabled} disabled={busy || pending}
        onCheckedChange={enabled => setDraft({ ...draft, enabled })} /></div>
      <div className="grid gap-2">
        <Label htmlFor="dictation-shortcut">Atajo del equipo</Label>
        <Input id="dictation-shortcut" required value={draft.shortcut} onChange={event => setDraft({ ...draft, shortcut: event.target.value })} />
      </div>
      <div className="grid gap-2">
        <Label htmlFor="dictation-mic">Micrófono</Label>
        <Select id="dictation-mic" value={draft.microphone ?? ""} disabled={busy || pending}
          options={[{ value: "", label: "Predeterminado del equipo" }, ...available.map(name => ({ value: name, label: name }))]}
          onValueChange={microphone => setDraft({ ...draft, microphone: microphone || null })} />
      </div>
      <div className="grid gap-2">
        <Label htmlFor="dictation-unload">Liberar modelo después de (minutos)</Label>
        <Input id="dictation-unload" type="number" min={0} max={10} required value={draft.unload_minutes}
          onChange={event => setDraft({ ...draft, unload_minutes: Number(event.target.value) })} />
      </div>
      <div className="sm:col-span-2"><CheckboxField label="Mantener pulsado para dictar" checked={draft.hold} disabled={busy || pending}
        onCheckedChange={hold => setDraft({ ...draft, hold })} /></div>
      {(snapshot.dictation_save.error || error) && <p role="alert" className="text-destructive sm:col-span-2">{snapshot.dictation_save.error || error}</p>}
      {snapshot.dictation_save.revision > 0 && !pending && !snapshot.dictation_save.error && <p className="subtle text-xs sm:col-span-2">Último guardado confirmado.</p>}
      <div className="flex flex-wrap gap-2 sm:col-span-2">
        <Button size="sm" disabled={busy || pending}><Save /> {pending ? "Guardando…" : "Guardar dictado"}</Button>
        <Button type="button" size="sm" variant="outline" disabled={busy} onClick={() => void onAction({ action: "authorize_shortcut" })}><Keyboard /> Autorizar atajo</Button>
      </div>
    </form>
  </Card>
}
