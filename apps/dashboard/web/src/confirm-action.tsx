import { useState } from "react"
import { Trash2 } from "lucide-react"
import { Button } from "@/components/ui/button"
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog"

type Confirmation = { label: string; description: string; onConfirm: () => Promise<boolean> }

export function ConfirmActionDialog({ label, description, onConfirm, open, onOpenChange, returnFocus }: Confirmation & {
  open: boolean; onOpenChange: (open: boolean) => void; returnFocus?: () => void
}) {
  const [pending, setPending] = useState(false)
  const [error, setError] = useState("")
  function setOpen(value: boolean) {
    setError("")
    onOpenChange(value)
  }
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
  return <Dialog open={open} onOpenChange={value => { if (!pending) setOpen(value) }}>
    {open && <DialogContent onCloseAutoFocus={returnFocus && (event => { event.preventDefault(); returnFocus() })}>
      <DialogHeader><DialogTitle>{label}</DialogTitle><DialogDescription>{description}</DialogDescription></DialogHeader>
      {error && <p role="alert" className="text-destructive">{error}</p>}
      <DialogFooter>
        <Button variant="outline" disabled={pending} onClick={() => setOpen(false)}>Cancelar</Button>
        <Button variant="destructive" disabled={pending} onClick={() => void confirm()}><Trash2 /> {pending ? "Eliminando…" : "Eliminar"}</Button>
      </DialogFooter>
    </DialogContent>}
  </Dialog>
}
