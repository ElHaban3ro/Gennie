import type { ComponentProps } from "react"
import { Check, ChevronDown, ChevronUp } from "lucide-react"
import { Select as SelectPrimitive } from "radix-ui"
import { cn } from "cn"

type SelectOption = { value: string; label: string }
type SelectProps = Pick<ComponentProps<typeof SelectPrimitive.Trigger>, "id" | "aria-label" | "aria-describedby" | "disabled" | "className"> & {
  value: string
  options: SelectOption[]
  onValueChange: (value: string) => void
}

// El catálogo puede usar una cadena vacía para la opción predeterminada.
const prefix = "option:"

function Select({ value, options, onValueChange, disabled, className, ...trigger }: SelectProps) {
  const choices = options.some(option => option.value === value) ? options : [{ value, label: value }, ...options]

  return (
    <SelectPrimitive.Root value={prefix + value} onValueChange={next => onValueChange(next.slice(prefix.length))} disabled={disabled}>
      <SelectPrimitive.Trigger
        data-slot="select-trigger"
        className={cn(
          "flex h-9 w-full min-w-0 items-center justify-between gap-2 rounded-lg border border-input bg-field px-3 text-left text-base shadow-xs outline-none transition-[background-color,border-color,box-shadow] md:text-sm",
          "hover:border-ring/60 focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/25 data-[state=open]:border-ring disabled:cursor-not-allowed disabled:opacity-50",
          className,
        )}
        {...trigger}
      >
        <span className="min-w-0 flex-1 truncate"><SelectPrimitive.Value /></span>
        <SelectPrimitive.Icon asChild><ChevronDown size={15} className="shrink-0 text-muted-foreground" /></SelectPrimitive.Icon>
      </SelectPrimitive.Trigger>
      <SelectPrimitive.Portal>
        <SelectPrimitive.Content
          data-slot="select-content"
          position="popper"
          sideOffset={5}
          collisionPadding={10}
          className="z-60 max-h-(--radix-select-content-available-height) w-(--radix-select-trigger-width) overflow-hidden rounded-lg border border-border bg-popover text-popover-foreground shadow-md"
        >
          <SelectPrimitive.ScrollUpButton className="flex justify-center py-1 text-muted-foreground"><ChevronUp size={14} /></SelectPrimitive.ScrollUpButton>
          <SelectPrimitive.Viewport className="p-1">
            {choices.map(option => (
              <SelectPrimitive.Item
                key={option.value}
                value={prefix + option.value}
                className="relative flex min-h-8 cursor-default items-center rounded-sm py-1.5 pr-8 pl-2.5 text-sm outline-none select-none data-[highlighted]:bg-accent data-[state=checked]:font-medium"
              >
                <SelectPrimitive.ItemText>{option.label}</SelectPrimitive.ItemText>
                <SelectPrimitive.ItemIndicator className="absolute right-2.5 flex items-center"><Check size={15} /></SelectPrimitive.ItemIndicator>
              </SelectPrimitive.Item>
            ))}
          </SelectPrimitive.Viewport>
          <SelectPrimitive.ScrollDownButton className="flex justify-center py-1 text-muted-foreground"><ChevronDown size={14} /></SelectPrimitive.ScrollDownButton>
        </SelectPrimitive.Content>
      </SelectPrimitive.Portal>
    </SelectPrimitive.Root>
  )
}

export { Select }
