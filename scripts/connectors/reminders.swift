import EventKit
import Foundation

private let listTool = "read_reminders"
private let scopeTool = "read_reminders_scope"
private let scopesTool = "list_reminder_scopes"
private let maxRows = 500

private let outputSchema: [String: Any] = [
    "type": "object", "required": ["status", "data", "tracking", "truncated"],
    "properties": [
        "status": ["const": "ok"],
        "truncated": ["type": "boolean"],
        "tracking": ["type": "object"],
        "data": ["type": "object", "properties": [
            "rows": ["type": "array", "items": ["type": "object", "properties": [
                "id": ["type": "string"],
                "status": ["enum": ["pending", "completed"]],
                "due_at": ["oneOf": [
                    ["type": ["string", "null"]],
                    ["type": "object", "required": ["date"], "additionalProperties": false,
                     "properties": ["date": ["type": "string", "format": "date"]]],
                ]],
                "title": ["type": "string"],
                "notes": ["type": "string"],
                "list": ["type": "string"],
                "modified_at": ["type": ["string", "null"]],
                "priority": ["type": "integer"],
            ]]],
        ]],
    ],
]

private func readTool(_ name: String, _ description: String, _ field: String) -> [String: Any] {
    [
        "name": name, "description": description, "annotations": ["readOnlyHint": true],
        "inputSchema": [
            "type": "object", "additionalProperties": false, "required": [field],
            "properties": [field: ["type": "string", "minLength": 1, "maxLength": 128]],
        ],
        "outputSchema": outputSchema,
    ]
}

private let tools: [[String: Any]] = [
    readTool(listTool, "Lee pendientes y completados de una lista por su identificador de EventKit.", "list_id"),
    readTool(scopeTool, "Lee pendientes y completados de todas las listas de una cuenta autorizada de Recordatorios por source_id.", "source_id"),
    ["name": scopesTool, "description": "Enumera los nombres e identificadores de cuentas y listas de Recordatorios sin devolver sus tareas.",
     "annotations": ["readOnlyHint": true], "inputSchema": ["type": "object", "additionalProperties": false, "properties": [:]]],
]

private func deadline(_ components: DateComponents?, formatter: ISO8601DateFormatter) -> Any {
    guard let components else { return NSNull() }
    if components.hour == nil, components.minute == nil, components.second == nil,
       let year = components.year, let month = components.month, let day = components.day,
       (1...9999).contains(year), (1...12).contains(month), (1...31).contains(day) {
        return ["date": String(format: "%04d-%02d-%02d", year, month, day)]
    }
    guard components.hour != nil, components.minute != nil else { return NSNull() }
    var calendar = components.calendar ?? Calendar.current
    calendar.timeZone = components.timeZone ?? TimeZone.current
    return calendar.date(from: components).map { formatter.string(from: $0) } as Any? ?? NSNull()
}

private func result(rows: [[String: Any]], complete: Bool) -> [String: Any] {
    [
        "status": "ok", "truncated": !complete,
        "tracking": [
            "collection": "rows", "key": "id", "identity": "stable",
            "coverage": complete ? "complete" : "incomplete",
        ],
        "data": ["rows": rows],
    ]
}

private func readLists(_ lists: [EKCalendar], from store: EKEventStore) async -> [String: Any] {
    // Un ámbito vacío conocido no se debe pasar al predicado de todas las listas.
    guard !lists.isEmpty else { return result(rows: [], complete: true) }
    let reminders: [EKReminder]? = await withCheckedContinuation { continuation in
        let predicate = store.predicateForReminders(in: lists)
        store.fetchReminders(matching: predicate) { items in
            continuation.resume(returning: items)
        }
    }
    guard let reminders, reminders.count <= maxRows else { return result(rows: [], complete: false) }
    let formatter = ISO8601DateFormatter()
    let rows: [[String: Any]] = reminders.map { reminder in
        [
            "id": reminder.calendarItemIdentifier,
            "title": String((reminder.title ?? "").prefix(200)),
            "notes": String((reminder.notes ?? "").prefix(500)),
            "list": String(reminder.calendar.title.prefix(120)),
            "modified_at": reminder.lastModifiedDate.map { formatter.string(from: $0) } as Any? ?? NSNull(),
            "priority": reminder.priority,
            "status": reminder.isCompleted ? "completed" : "pending",
            "due_at": deadline(reminder.dueDateComponents, formatter: formatter),
        ]
    }
    return result(rows: rows, complete: true)
}

@available(macOS 14, *)
private func read(_ name: String, _ identifier: String, from store: EKEventStore) async -> [String: Any] {
    guard (try? await store.requestFullAccessToReminders()) == true else {
        return result(rows: [], complete: false)
    }
    let lists = store.calendars(for: .reminder)
    if name == scopesTool {
        return ["status": "ok", "data": ["lists": lists.map { list in
            ["list_id": list.calendarIdentifier, "list": list.title,
             "source_id": list.source.sourceIdentifier, "source": list.source.title]
        }]]
    }
    if name == scopeTool, store.source(withIdentifier: identifier) != nil {
        return await readLists(lists.filter { $0.source.sourceIdentifier == identifier }, from: store)
    }
    if name == listTool, let list = lists.first(where: { $0.calendarIdentifier == identifier }) {
        return await readLists([list], from: store)
    }
    return result(rows: [], complete: false)
}

private func reply(_ id: Any, _ body: [String: Any]) throws {
    var message = body
    message["jsonrpc"] = "2.0"
    message["id"] = id
    let bytes = try JSONSerialization.data(withJSONObject: message, options: [.sortedKeys])
    FileHandle.standardOutput.write(bytes)
    FileHandle.standardOutput.write(Data([10]))
}

@main
private struct RemindersConnector {
    static func main() async throws {
        let store = EKEventStore()
        while let line = readLine() {
            guard let body = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any],
                let id = body["id"]
            else { continue }
            switch body["method"] as? String {
            case "initialize":
                let params = body["params"] as? [String: Any]
                let supported = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"]
                let version = params?["protocolVersion"] as? String
                try reply(id, ["result": [
                    "protocolVersion": version.flatMap { supported.contains($0) ? $0 : nil } ?? "2025-06-18",
                    "capabilities": ["tools": [:]],
                    "serverInfo": ["name": "gennie-reminders", "version": "2"],
                ]])
            case "ping":
                try reply(id, ["result": [:]])
            case "tools/list":
                try reply(id, ["result": ["tools": tools]])
            case "tools/call":
                let params = body["params"] as? [String: Any]
                let name = params?["name"] as? String ?? ""
                let arguments = params?["arguments"] as? [String: Any] ?? [:]
                let field = name == scopeTool ? "source_id" : "list_id"
                let identifier = arguments[field] as? String ?? ""
                let validID = (1...128).contains(identifier.count)
                    && !identifier.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains)
                guard (name == scopesTool && arguments.isEmpty)
                    || ([listTool, scopeTool].contains(name) && arguments.count == 1 && validID)
                else {
                    try reply(id, ["error": ["code": -32602, "message": "Indica una lista o una cuenta de Recordatorios válida para la herramienta."]])
                    continue
                }
                let output: [String: Any]
                if #available(macOS 14, *) {
                    output = await read(name, identifier, from: store)
                } else {
                    output = result(rows: [], complete: false)
                }
                try reply(id, ["result": ["content": [], "structuredContent": output, "isError": false]])
            default:
                try reply(id, ["error": ["code": -32601, "message": "Método no disponible."]])
            }
        }
    }
}
