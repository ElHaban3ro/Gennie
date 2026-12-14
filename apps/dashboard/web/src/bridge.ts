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
  script_target?: { kind: "script"; plugin_id: string; key: number; function: string; revision: number } | null
  applications: string[]
}
export type TelegramAccount = {
  id: string
  name: string
  username: string | null
  access: "approved" | "blocked" | "pending"
  profile: string | null
}
export type AssistantChat = {
  id: string
  name: string
  avatar_revision: string | null
  enabled: boolean
  active_id: string | null
  active_session_started_at: string | null
  active_session_empty: boolean
  active_chat_deleted: boolean
  last_message: string | null
  updated_at: string | null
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
  tool_plugins?: ToolPlugin[]
  running_employee_ids?: string[]
  voice_settings: VoiceSettings | null
  voice_save: SettingsReceipt
  assignments: Assignment[]
  conversations: Conversation[]
  assistant_chats: AssistantChat[]
  reply_assistant_id: string | null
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
  voice_status: string
  voice_provider: string | null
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
  external_channel: boolean
  conversation_id: string
  session_started_at: string
  interruption: "cancelled" | "failed" | null
  quote: { speaker: string; text: string } | null
  assignment_notice?: { kind: string; id: string; asked: boolean; run_id: string; assignment_id: string } | null
  tools: { id: string; name: string; outcome: string }[]
}
export type History = { messages: Message[]; before: Cursor | null; assistant: string }
export type LogoSource = { kind: "web"; url: string } | { kind: "desktop"; name: string }
export type McpSource = { id: string; revision: number; label?: string; name?: string; enabled?: boolean; allowed_tools?: string[]; specification?: Record<string, unknown> }
export type ToolPlugin = { id: string; name: string; description: string; available: boolean; requirement: string }
export type PluginCatalogue = {
  mcp_sources?: (McpSource & { server?: McpSource })[]
}
export type Employee = {
  id: string; name: string; role: string; revision: number; enabled: boolean; provider: string
  model: string; effort: string | null; personality: string; instructions: string
  read_files: boolean; write_files: boolean; run_commands: boolean; local_actions: boolean
}
export type EmployeeCatalogue = {
  profiles: Employee[]
  ca2web_instructions?: { analysis: string; build: string; check: string }
  ca2web_boss_instructions?: string
}
export type AssignmentDocument = {
  title: string; description: string; kind: string; status: string; priority: string
  timezone: string; context: string | null; reason: string | null
  notify_at: string | null; recurrence: unknown; applications: { name: string; kind: "desktop" | "web"; url?: string | null }[]
  monitoring?: { version: "v1"; source: { arguments: Record<string, unknown> }; guide_provider?: "jev" | "openai_decisions" | null } | null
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
export type SettingsReceipt = { revision: number; pending: boolean; error: string | null }

export type DashboardAction =
  | { action: "connect" | "open_browser" }
  | { action: "new_chat"; assistant: string }
  | { action: "select_chat" | "delete_chat"; id: string }
  | { action: "rename_chat"; id: string; title: string }
  | { action: "delete_all_chats"; confirmed: boolean }
  | { action: "save_motion"; enabled: boolean }
  | { action: "save_assignment"; id: string | null; revision: number | null; request_key: string; document: AssignmentDocument }
  | { action: "delete_assignment" | "prepare_assignment"; id: string; revision: number }
  | { action: "save_general"; settings: GeneralSettings }
  | { action: "save_voice" | "preview_voice"; settings: VoiceSettings }
  | { action: "set_model"; model: "voice"; loaded: boolean }
  | { action: "send"; assistant: string; text: string; quote: string | null; selected: string | null }
  | { action: "set_telegram_access"; user: string; bot: string; access: "approved" | "blocked" }
  | { action: "set_telegram_profile"; user: string; bot: string; profile: string | null }

type Request = DashboardAction
  | { action: "browser_debug"; request: { action: "list"; failures: boolean; plugin?: string; job?: number } | { action: "set"; enabled: boolean } | { action: "image"; id: string } }
  | { action: "source_logo"; source: LogoSource }
  | { action: "snapshot" | "plugins" | "employees" | "proactivity_activity" }
  | { action: "employee_traces"; id: string }
  | { action: "assistant_avatar"; assistant?: string; revision: string }
  | { action: "stop"; turn: string }
  | { action: "history"; assistant: string; before: Cursor | null }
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

export const sessionEnded = "gennie-session-ended"

export type LocalProfile = { username: string; display_name: string }
export type LocalSession = Omit<LocalProfile, "display_name"> & {
  display_name: string | null
  is_admin: boolean
  must_change_password: boolean
}

type AuthRequests = {
  login: { input: { username: string; password: string }; result: LocalSession }
  session: { input: Record<string, never>; result: LocalSession }
  password: { input: { current_password: string; new_password: string }; result: LocalSession }
  logout: { input: Record<string, never>; result: null }
  profile: { input: LocalProfile; result: LocalSession }
  users: { input: Record<string, never>; result: LocalSession[] }
  "create-user": { input: LocalProfile & { password: string }; result: LocalSession }
}

export class RequestError extends Error {
  constructor(readonly status: number, message: string) {
    super(message)
  }
}

let sessionGeneration = 0
let sessionMutation: Promise<unknown> | undefined

export function advanceSession() {
  sessionGeneration += 1
}

export async function authRequest<K extends keyof AuthRequests>(
  action: K, input: AuthRequests[K]["input"],
): Promise<AuthRequests[K]["result"]> {
  const response = post<AuthRequests[K]["result"]>(`/api/auth/${action}`, input)
  if (action !== "password" && action !== "logout") return response

  const mutation = response.then(result => {
    advanceSession()
    return result
  })
  sessionMutation = mutation
  try {
    return await mutation
  } finally {
    if (sessionMutation === mutation) sessionMutation = undefined
  }
}

export async function request<T>(command: Request, signal?: AbortSignal): Promise<T> {
  const generation = sessionGeneration
  const longScript = command.action === "plugin_change" &&
    ["script_run", "script_generate", "script_generate_boss"].includes(String(command.change.action))
  try {
    return await post<T>("/api/command", command, signal, !longScript)
  } catch (error) {
    if (error instanceof RequestError && error.status === 401) {
      // El sondeo puede llegar con la cookie anterior mientras se confirma el cambio.
      await sessionMutation?.catch(() => undefined)
      if (generation === sessionGeneration) window.dispatchEvent(new Event(sessionEnded))
      else if (command.action === "snapshot") return post<T>("/api/command", command, signal)
    }
    throw error
  }
}

async function post<T>(path: string, body: object, signal?: AbortSignal, useRequestTimeout = true): Promise<T> {
  const headers: Record<string, string> = { "Content-Type": "application/json" }
  if (access) headers["X-Gennie-Access"] = access
  let response: Response
  const timeout = useRequestTimeout ? AbortSignal.timeout(47_000) : undefined
  try {
    response = await fetch(path, {
      method: "POST",
      headers,
      body: JSON.stringify(body),
      signal: signal && timeout ? AbortSignal.any([signal, timeout]) : signal ?? timeout,
    })
  } catch (error) {
    if (error instanceof DOMException && error.name === "TimeoutError") {
      throw new Error("Gennie tardó en responder. Verifica el estado antes de repetir la acción.")
    }
    throw new Error("No se pudo conectar con Gennie. Comprueba que sigue en ejecución.")
  }
  if (response.status === 413) throw new RequestError(413, "La operación supera el tamaño admitido.")
  const result = await response.json().catch(() => null) as { data?: T; error?: string } | null
  if (!response.ok) throw new RequestError(response.status, result?.error ?? "Gennie no pudo completar la operación.")
  return result?.data as T
}
