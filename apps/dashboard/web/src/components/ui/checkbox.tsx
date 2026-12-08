import { useId, type ReactNode } from "react"
import { Check } from "lucide-react"
import { Checkbox as CheckboxPrimitive } from "radix-ui"

function CheckboxField({ label, checked, disabled, onCheckedChange }: {
  label: ReactNode
  checked: boolean
  disabled?: boolean
  onCheckedChange: (checked: boolean) => void
}) {
  const id = useId()

  return (
    <label htmlFor={id} className="flex min-h-9 cursor-pointer items-center gap-2.5 text-sm has-disabled:cursor-not-allowed has-disabled:opacity-60">
      <CheckboxPrimitive.Root
        id={id}
        type="button"
        data-slot="checkbox"
        checked={checked}
        disabled={disabled}
        onCheckedChange={value => onCheckedChange(value === true)}
        className="grid size-4 shrink-0 place-items-center rounded-[4px] border border-input bg-card shadow-xs outline-none transition-[background-color,border-color,box-shadow] hover:border-ring focus-visible:border-ring focus-visible:ring-[3px] focus-visible:ring-ring/50 data-[state=checked]:border-primary data-[state=checked]:bg-primary data-[state=checked]:text-primary-foreground"
      >
        <CheckboxPrimitive.Indicator asChild><Check size={12} strokeWidth={2.5} /></CheckboxPrimitive.Indicator>
      </CheckboxPrimitive.Root>
      {label}
    </label>
  )
}

export { CheckboxField }
