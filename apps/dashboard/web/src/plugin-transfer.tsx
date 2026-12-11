import { useState } from "react"
import { Upload } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"
import { Input } from "@/components/ui/input"
import { Label } from "@/components/ui/label"

type PortablePlugin = {
  format: "gennie.web-plugin"
  version: 1
  manifest: { id: string; name: string; origin: string; functions: unknown[] }
}

const validId = (id: string) => /^[a-z][a-z0-9_]{0,63}$/.test(id)

function portablePlugin(value: unknown): PortablePlugin {
  const portable = value as Partial<PortablePlugin> | null
  const manifest = portable?.manifest
  if (portable?.format !== "gennie.web-plugin" || portable.version !== 1 || !manifest
      || typeof manifest.id !== "string" || !validId(manifest.id)
      || typeof manifest.name !== "string" || typeof manifest.origin !== "string"
      || !Array.isArray(manifest.functions) || manifest.functions.length === 0) {
    throw new Error("Selecciona un archivo de plugin web exportado por Gennie.")
  }
  return portable as PortablePlugin
}

export function downloadPlugin(value: unknown) {
  const portable = portablePlugin(value)
  const url = URL.createObjectURL(new Blob([JSON.stringify(portable)], { type: "application/json" }))
  const link = document.createElement("a")
  link.href = url
  link.download = `${portable.manifest.id}.gennie-plugin.json`
  document.body.append(link)
  link.click()
  link.remove()
  window.setTimeout(() => URL.revokeObjectURL(url), 1_000)
}

export function PluginImport({ existingIds, onImport, onClose }: {
  existingIds: string[]
  onImport: (value: PortablePlugin, id: string) => Promise<void>
  onClose: () => void
}) {
  const [portable, setPortable] = useState<PortablePlugin | null>(null)
  const [id, setId] = useState("")
  const [error, setError] = useState("")
  const [reading, setReading] = useState(false)
  const [saving, setSaving] = useState(false)
  const conflict = existingIds.includes(id)
  const idError = conflict ? "Ya existe un plugin con ese identificador. Elige otro para importar una copia."
    : !validId(id) ? "Usa hasta 64 letras minúsculas, números o guiones bajos. Empieza con una letra." : ""

  async function readFile(file: File) {
    setPortable(null)
    setError("")
    setReading(true)
    try {
      if (file.size > 128 * 1024) throw new Error("El archivo supera el límite de 128 KiB.")
      let value: unknown
      try { value = JSON.parse(await file.text()) } catch { throw new Error("No se pudo leer el archivo JSON.") }
      const next = portablePlugin(value)
      setPortable(next)
      setId(next.manifest.id)
    } catch (error) {
      setError((error as Error).message)
    } finally {
      setReading(false)
    }
  }

  return <Dialog open onOpenChange={open => { if (!open && !saving) onClose() }}>
    <DialogContent>
      <DialogHeader>
        <DialogTitle>Importar plugin web</DialogTitle>
        <DialogDescription>Selecciona un archivo exportado por Gennie. Las funciones deberán verificarse aquí antes de ejecutarlas.</DialogDescription>
      </DialogHeader>
      <form className="grid gap-3" onSubmit={async event => {
        event.preventDefault()
        if (!portable || idError || saving) return
        setSaving(true)
        setError("")
        try { await onImport(portable, id) } catch (error) {
          setError((error as Error).message)
          setSaving(false)
        }
      }}>
        <Label htmlFor="plugin-import-file">Archivo del plugin</Label>
        <Input id="plugin-import-file" type="file" accept=".json,application/json" disabled={reading || saving}
          onChange={event => {
            const file = event.currentTarget.files?.[0]
            if (file) void readFile(file)
          }} />
        {portable && <>
          <div className="min-w-0 text-sm">
            <p className="break-words font-medium">{portable.manifest.name}</p>
            <p className="break-words text-muted-foreground">{portable.manifest.origin} · {portable.manifest.functions.length} {portable.manifest.functions.length === 1 ? "función" : "funciones"}</p>
          </div>
          <Label htmlFor="plugin-import-id">Identificador en este catálogo</Label>
          <Input id="plugin-import-id" value={id} disabled={saving} maxLength={64}
            spellCheck={false} autoCapitalize="none" aria-invalid={!!idError}
            aria-describedby={idError ? "plugin-import-id-error" : undefined}
            onChange={event => { setId(event.target.value); setError("") }} />
          {idError && <p id="plugin-import-id-error" className="text-sm text-muted-foreground">{idError}</p>}
        </>}
        {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
        <DialogFooter>
          <Button type="button" variant="outline" disabled={saving} onClick={onClose}>Cancelar</Button>
          <Button type="submit" disabled={!portable || !!idError || reading || saving}><Upload />{saving ? "Importando…" : "Importar plugin"}</Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
}
