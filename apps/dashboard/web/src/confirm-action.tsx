import { useState } from "react"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger } from "@/components/ui/dialog"

export function ConfirmAction({ label, description, disabled, onConfirm }: {
  label: string; description: string; disabled?: boolean; onConfirm: () => Promise<boolean>
}) {
  const [open, setOpen] = useState(false)
  const [pending, setPending] = useState(false)
  const [error, setError] = useState("")
  async function confirm() {
    setPending(true)
    setError("")
    try {
      if (await onConfirm()) setOpen(false)
      else setError("La operación no se completó. Revisa el aviso de Gennie.")
    } catch (error) {
      setError((error as Error).message)
    } finally {
      setPending(false)
    }
  }
  return <Dialog open={open} onOpenChange={value => { if (!pending) { setOpen(value); setError("") } }}>
    <DialogTrigger asChild><Button type="button" variant="outline" size="sm" disabled={disabled}>{label}</Button></DialogTrigger>
    {open && <DialogContent>
      <DialogHeader><DialogTitle>{label}</DialogTitle><DialogDescription>{description}</DialogDescription></DialogHeader>
      {error && <p role="alert" className="text-destructive">{error}</p>}
      <DialogFooter>
        <Button variant="outline" disabled={pending} onClick={() => setOpen(false)}>Cancelar</Button>
        <Button variant="destructive" disabled={pending} onClick={() => void confirm()}>{pending ? "Eliminando…" : "Eliminar"}</Button>
      </DialogFooter>
    </DialogContent>}
  </Dialog>
}
