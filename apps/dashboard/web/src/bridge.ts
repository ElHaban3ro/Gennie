export type Conversation = { id: string; title: string; updated_at: string; last_message: string | null }
export type Assignment = {
  id: string
  title: string | null
  description: string | null
  status: string | null
  priority: string | null
  kind: string | null
  next: string | null
  updated_at: string
  method_status: string | null
  applications: string[]
}
export type TelegramAccount = {
  id: string
  name: string
  username: string | null
  access: "approved" | "blocked" | "pending"
  profile: string | null
}
export type Snapshot = {
  active_id: string | null
  selected_id: string | null
  history_revision: string
  assignments_enabled: boolean
  assignments: Assignment[]
  conversations: Conversation[]
  connection: string
  busy: boolean
  reply: string
  turn: { id: string; stopping: boolean } | null
  error: string | null
  confirmation: string | null
  acknowledgement: number
  acknowledged_text: string | null
  assistant: string | null
  model: string | null
  effort: string | null
  dictation_status: string
  voice_status: string
  voice_provider: string | null
  dictation_enabled: boolean | null
  voice_enabled: boolean | null
  telegram: { id: string | null; status: string; username: string | null; accounts: TelegramAccount[]; uncertain: number }
  models: { kind: string; state: string; detail: string | null }[]
  general: { modes: Record<string, string>; integrations: Record<string, boolean> } | null
  timezone: string
  reduced_motion: boolean
}
export type Cursor = { message_id: string; created_at: string }
export type Message = {
  id: string
  speaker: string
  text: string
  created_at: string
  starts_session: boolean
  interruption: "cancelled" | "failed" | null
  quote: { speaker: string; text: string } | null
  tools: { id: string; name: string; outcome: string }[]
}
export type History = { messages: Message[]; before: Cursor | null; selected: string | null }
export type PluginCatalogue = {
  catalogue_status?: string
  plugins?: { manifest: { id: string; name?: string; title?: string; display_name?: string; description?: string } }[]
  jobs?: { id: string | number; plugin_id: string; state: string; hidden?: boolean }[]
  mcp_sources?: { id?: string; label?: string; name?: string; enabled?: boolean; server?: { id: string; label?: string; name?: string; enabled?: boolean } }[]
}
export type EmployeeCatalogue = {
  profiles?: { id: string; name?: string; role?: string; model?: string; enabled?: boolean; effort?: string | null; instructions?: string }[]
}
export type NativeAction =
  | { action: "new_chat" | "connect" | "open_browser" }
  | { action: "select_chat"; id: string }
  | { action: "rename_assistant"; name: string }
  | { action: "send"; text: string; quote: string | null; selected: string | null }
  | { action: "set_telegram_access"; user: string; bot: string; access: "approved" | "blocked" }
type Request = NativeAction | { action: "snapshot" | "plugins" | "employees" } |
  { action: "stop"; turn: string } | { action: "history"; before: Cursor | null }

type Reply = { id: number } & ({ data: unknown } | { error: string })
declare global {
  interface Window {
    ipc?: { postMessage(message: string): void }
    gennieReceive?: (reply: Reply) => void
  }
}

let next = 0
const pending = new Map<number, (reply: Reply) => void>()
window.gennieReceive = (reply) => pending.get(reply.id)?.(reply)

export function request<T>(command: Request): Promise<T> {
  const ipc = window.ipc
  if (!ipc) return Promise.reject(new Error("Abre Gennie con cargo run para acceder al servicio local."))
  const id = ++next
  return new Promise((resolve, reject) => {
    const remove = () => {
      window.clearTimeout(timeout)
      pending.delete(id)
    }
    const timeout = window.setTimeout(() => {
      remove()
      reject(new Error("Gennie tardó en responder. Verifica el estado antes de repetir la acción."))
    }, 45_000)
    pending.set(id, (reply) => {
      remove()
      if ("error" in reply) reject(new Error(reply.error))
      else resolve(reply.data as T)
    })
    try {
      const body = JSON.stringify({ id, command })
      if (new TextEncoder().encode(body).length > 128 * 1024) throw new Error("El mensaje supera el tamaño admitido.")
      ipc.postMessage(body)
    } catch (error) {
      remove()
      reject(error)
    }
  })
}
