import { useRef, useState, type ReactElement, type ReactNode } from "react"
import { ChevronDown, Ellipsis, Trash2, type LucideIcon } from "lucide-react"
import { ContextMenu, DropdownMenu } from "radix-ui"
import { Button } from "@/components/ui/button"
import { ConfirmActionDialog } from "./confirm-action"

type ConfirmedAction = { confirm: { description: string; run: () => Promise<boolean> } }
export type RowAction = { label: string; disabled?: boolean; icon?: LucideIcon } & (ConfirmedAction | { run: () => void })

const contentClass = "z-60 min-w-44 max-w-[calc(100vw-1rem)] max-h-[var(--radix-popper-available-height)] overflow-auto rounded-xl border border-input bg-popover p-1.5 text-popover-foreground shadow-xl"
const itemClass = "flex min-h-9 cursor-pointer items-center gap-2.5 rounded-md px-2.5 py-1.5 text-[13px] outline-none data-highlighted:bg-accent data-highlighted:text-accent-foreground data-disabled:opacity-50"

function useActionMenu(actions: RowAction[]) {
  const button = useRef<HTMLButtonElement>(null)
  const [confirmation, setConfirmation] = useState<(RowAction & ConfirmedAction) | null>(null)
  function select(action: RowAction) {
    if ("confirm" in action) setConfirmation(action)
    else action.run()
  }
  function restoreFocus() {
    if (document.activeElement === document.body) button.current?.focus({ preventScroll: true })
  }
  function closeAutoFocus(event: Event) {
    event.preventDefault()
    restoreFocus()
  }
  function items(Item: typeof DropdownMenu.Item | typeof ContextMenu.Item) {
    return actions.map(action => {
      const destructive = "confirm" in action
      const Icon = action.icon ?? (destructive ? Trash2 : undefined)
      return <Item key={action.label} disabled={action.disabled} onSelect={() => select(action)}
        className={`${itemClass} ${destructive ? "text-destructive data-highlighted:text-destructive" : ""}`}>
        {Icon && <Icon size={15} className="shrink-0" aria-hidden="true" />}
        {action.label}
      </Item>
    })
  }
  const dialog = confirmation && <ConfirmActionDialog open label={confirmation.label} description={confirmation.confirm.description}
    onConfirm={confirmation.confirm.run} onOpenChange={() => setConfirmation(null)} returnFocus={restoreFocus} />
  return { button, select, closeAutoFocus, items, dialog }
}

export function ActionMenu({ label, actions, icon: Icon, iconOnly = false, align = "start" }: {
  label: string; actions: RowAction[]; icon: LucideIcon; iconOnly?: boolean; align?: "start" | "end"
}) {
  const { button, closeAutoFocus, items, dialog } = useActionMenu(actions)
  return <DropdownMenu.Root modal={false}>
    <DropdownMenu.Trigger asChild>
      <Button ref={button} type="button" variant={iconOnly ? "ghost" : "outline"} size={iconOnly ? "icon-sm" : "sm"}
        aria-label={label} title={iconOnly ? label : undefined}>
        <Icon aria-hidden="true" />
        {!iconOnly && <>{label}<ChevronDown className="size-3 text-muted-foreground" aria-hidden="true" /></>}
      </Button>
    </DropdownMenu.Trigger>
    <DropdownMenu.Portal>
      <DropdownMenu.Content className={contentClass} align={align} sideOffset={4} collisionPadding={8}
        onCloseAutoFocus={closeAutoFocus}>{items(DropdownMenu.Item)}</DropdownMenu.Content>
    </DropdownMenu.Portal>
    {dialog}
  </DropdownMenu.Root>
}

export function RowActions({ label, actions, children, direct, onOpen }: {
  label: string; actions: RowAction[]; children: (control: ReactNode) => ReactElement
  direct?: true | { icon: ReactNode }
  onOpen?: () => void
}) {
  const [dropdown, setDropdown] = useState(false)
  const { button, select, closeAutoFocus, items, dialog } = useActionMenu(actions)
  const single = direct && actions.length === 1 ? actions[0] : undefined
  const inlineIcon = typeof direct === "object" ? direct.icon : undefined
  const Icon = single?.icon ?? (single && "confirm" in single ? Trash2 : undefined)
  if (!actions.length) return children(null)

  const control = single
    ? <Button ref={button} type="button" variant={inlineIcon ? "ghost" : "outline"} size={inlineIcon ? "icon-xs" : "sm"}
        aria-label={single.label} disabled={single.disabled} onClick={() => select(single)}>
        {inlineIcon || <>{Icon && <Icon aria-hidden="true" />}{single.label}</>}
      </Button>
    : <DropdownMenu.Trigger asChild>
        <Button ref={button} type="button" variant="ghost" size="icon-sm" aria-label={`Acciones de ${label}`} title={`Acciones de ${label}`}><Ellipsis /></Button>
      </DropdownMenu.Trigger>

  return <DropdownMenu.Root modal={false} open={dropdown} onOpenChange={setDropdown}>
    <ContextMenu.Root modal={false} onOpenChange={open => { if (open) setDropdown(false) }}>
      <ContextMenu.Trigger asChild className={onOpen ? "cursor-pointer hover:bg-muted/50" : undefined} onClick={event => {
        const target = event.target
        if (event.ctrlKey || !(target instanceof Element) || !event.currentTarget.contains(target)) return
        if (!target.closest("button, a, input, select, textarea, [role='button'], [role='combobox']")) onOpen?.()
      }} onKeyDown={event => {
        if (single || !(event.key === "ContextMenu" || (event.shiftKey && event.key === "F10"))) return
        event.preventDefault()
        setDropdown(true)
      }}>{children(control)}</ContextMenu.Trigger>
      <ContextMenu.Portal>
        <ContextMenu.Content aria-label={`Acciones de ${label}`} className={contentClass} collisionPadding={8}
          onCloseAutoFocus={closeAutoFocus}>{items(ContextMenu.Item)}</ContextMenu.Content>
      </ContextMenu.Portal>
    </ContextMenu.Root>
    {!single && <DropdownMenu.Portal>
      <DropdownMenu.Content className={contentClass} align="end" sideOffset={4} collisionPadding={8}
        onCloseAutoFocus={closeAutoFocus}>{items(DropdownMenu.Item)}</DropdownMenu.Content>
    </DropdownMenu.Portal>}
    {dialog}
  </DropdownMenu.Root>
}
