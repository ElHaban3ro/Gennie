export type Conversation = { id: string; title: string; updated_at: string; last_message: string | null }
export type Assignment = {
  id: string
  title: string | null
  revision: number
  instance_id: string | null
  document: AssignmentDocument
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
  active_chat_deleted: boolean
  selected_id: string | null
  history_revision: string
  assignments_enabled: boolean
  assignment_plugin_available: boolean
  chat_available: boolean
  browser_available: boolean
  plugins_available: boolean
  live_available: boolean
  live_active: boolean
  live_local: boolean
  voice_settings: VoiceSettings | null
  dictation_settings: DictationSettings | null
  voice_save: SettingsReceipt
  dictation_save: SettingsReceipt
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
  avatar_revision: string | null
  model: string | null
  dictation_status: string
  voice_status: string
  voice_provider: string | null
  dictation_enabled: boolean | null
  voice_enabled: boolean | null
  telegram: { id: string | null; status: string; username: string | null; accounts: TelegramAccount[]; uncertain: number }
  models: { kind: string; state: string; detail: string | null }[]
  general: GeneralSettings | null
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
export type LogoSource = { kind: "web"; url: string } | { kind: "desktop"; name: string }
export type Plugin = { revision: number; manifest: { id: string; origin?: string; name?: string; title?: string; display_name?: string; description?: string; functions?: { name: string }[] } }
export type McpSource = { id: string; revision: number; label?: string; name?: string; enabled?: boolean; allowed_tools?: string[]; specification?: Record<string, unknown> }
export type PluginCatalogue = {
  catalogue_status?: string
  plugins?: Plugin[]
  jobs?: { id: string | number; plugin_id: string; origin?: string; state: string; hidden?: boolean }[]
  mcp_sources?: (McpSource & { server?: McpSource })[]
}
export type Employee = {
  id: string; name: string; role: string; revision: number; enabled: boolean; provider: string
  model: string; effort: string | null; personality: string; instructions: string
  read_files: boolean; write_files: boolean; run_commands: boolean; local_actions: boolean
}
export type EmployeeCatalogue = { profiles: Employee[] }
export type AssignmentDocument = {
  title: string; description: string; kind: string; status: string; priority: string
  timezone: string; context: string | null; reason: string | null
  notify_at: string | null; recurrence: unknown; applications: { name: string; kind: "desktop" | "web"; url?: string | null }[]
}
export type VoiceSettings = {
  provider: string; enabled: boolean; voice: string; speed_percent: number; unload_minutes: number | null
  inworld_voice: string; inworld_model: string; inworld_language: string
  inworld_delivery: string; inworld_normalization: string
}
export type GeneralSettings = {
  modes: { chat: string; transcription: string; live: string }
  integrations: Record<string, boolean>
}
export type DictationSettings = {
  enabled: boolean; shortcut: string; hold: boolean; unload_minutes: number; microphone: string | null
}
export type SettingsReceipt = { revision: number; pending: boolean; error: string | null }

export type DashboardAction =
  | { action: "new_chat" | "connect" | "open_browser" | "authorize_shortcut" }
  | { action: "select_chat" | "delete_chat"; id: string }
  | { action: "rename_chat"; id: string; title: string }
  | { action: "delete_all_chats"; confirmed: boolean }
  | { action: "set_live" | "save_motion"; enabled: boolean }
  | { action: "save_assignment"; id: string | null; revision: number | null; request_key: string; document: AssignmentDocument }
  | { action: "delete_assignment" | "prepare_assignment"; id: string; revision: number }
  | { action: "save_general"; settings: GeneralSettings }
  | { action: "save_dictation"; settings: DictationSettings }
  | { action: "save_voice" | "preview_voice"; settings: VoiceSettings }
  | { action: "set_model"; model: "voice" | "dictation"; loaded: boolean }
  | { action: "send"; text: string; quote: string | null; selected: string | null }
  | { action: "set_telegram_access"; user: string; bot: string; access: "approved" | "blocked" }
  | { action: "set_telegram_profile"; user: string; bot: string; profile: string | null }

type Request = DashboardAction
  | { action: "source_logo"; source: LogoSource }
  | { action: "snapshot" | "plugins" | "employees" | "microphones" }
  | { action: "assistant_avatar"; revision: string }
  | { action: "stop"; turn: string }
  | { action: "history"; before: Cursor | null }
  | { action: "employee_change" | "plugin_change" | "assignment_policy_change" | "assignment_proposal_change"; change: Record<string, unknown> }
  | { action: "assignment_policies"; id: string }
  | { action: "assignment_proposals"; id: string; archived: boolean }

function accessToken(): string | null {
  if (!document.querySelector('meta[name="gennie-access"][content="token"]')) return null
  const storageKey = "gennie-web-access"
  const openedAccess = new URLSearchParams(location.hash.slice(1)).get("access")
  if (openedAccess && /^[a-f0-9]{64}$/.test(openedAccess)) {
    sessionStorage.setItem(storageKey, openedAccess)
    history.replaceState(history.state, "", location.pathname + location.search)
    return openedAccess
  }
  return sessionStorage.getItem(storageKey)
}

const access = accessToken()

export async function request<T>(command: Request): Promise<T> {
  const headers: Record<string, string> = { "Content-Type": "application/json" }
  if (access) headers["X-Gennie-Access"] = access
  let response: Response
  try {
    response = await fetch("/api/command", {
      method: "POST",
      headers,
      body: JSON.stringify(command),
      signal: AbortSignal.timeout(47_000),
    })
  } catch (error) {
    if (error instanceof DOMException && error.name === "TimeoutError") {
      throw new Error("Gennie tardó en responder. Verifica el estado antes de repetir la acción.")
    }
    throw new Error("No se pudo conectar con Gennie. Comprueba que sigue en ejecución.")
  }
  if (response.status === 413) throw new Error("La operación supera el tamaño admitido.")
  const result = await response.json() as { data?: T; error?: string }
  if (!response.ok) throw new Error(result.error ?? "Gennie no pudo completar la operación.")
  return result.data as T
}
