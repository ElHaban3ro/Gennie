import EventKit
import Foundation

private let toolName = "read_reminders"
private let maxRows = 250

private let tools: [[String: Any]] = [[
    "name": toolName,
    "description": "Lee el estado y vencimiento de los recordatorios de una sola lista de macOS por su identificador de EventKit.",
    "annotations": ["readOnlyHint": true],
    "inputSchema": [
        "type": "object", "additionalProperties": false, "required": ["list_id"],
        "properties": ["list_id": ["type": "string", "minLength": 1, "maxLength": 128]],
    ],
    "outputSchema": [
        "type": "object", "required": ["status", "data", "tracking", "truncated"],
        "properties": [
            "status": ["const": "ok"],
            "truncated": ["type": "boolean"],
            "tracking": ["type": "object"],
            "data": ["type": "object", "properties": [
                "rows": ["type": "array", "items": ["type": "object", "properties": [
                    "id": ["type": "string"],
                    "status": ["enum": ["pending", "completed"]],
                    "due_at": ["type": ["string", "null"]],
                    "title": ["type": "string"],
                ]]],
            ]],
        ],
    ],
]]

private func deadline(_ components: DateComponents?) -> String? {
    guard let components, components.hour != nil, components.minute != nil else { return nil }
    var calendar = components.calendar ?? Calendar.current
    calendar.timeZone = components.timeZone ?? TimeZone.current
    return calendar.date(from: components).map { ISO8601DateFormatter().string(from: $0) }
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

@available(macOS 14, *)
private func readList(_ listID: String, from store: EKEventStore) async -> [String: Any] {
    guard (try? await store.requestFullAccessToReminders()) == true,
        let list = store.calendar(withIdentifier: listID),
        list.allowedEntityTypes.contains(.reminder)
    else { return result(rows: [], complete: false) }
    let reminders: [EKReminder]? = await withCheckedContinuation { continuation in
        let predicate = store.predicateForReminders(in: [list])
        store.fetchReminders(matching: predicate) { items in
            continuation.resume(returning: items)
        }
    }
    guard let reminders else { return result(rows: [], complete: false) }
    let complete = reminders.count <= maxRows
    let rows: [[String: Any]] = reminders.prefix(maxRows).map { reminder in
        [
            "id": reminder.calendarItemIdentifier,
            "title": String((reminder.title ?? "").prefix(200)),
            "status": reminder.isCompleted ? "completed" : "pending",
            "due_at": deadline(reminder.dueDateComponents) as Any? ?? NSNull(),
        ]
    }
    return result(rows: rows, complete: complete)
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
                    "serverInfo": ["name": "gennie-reminders", "version": "1"],
                ]])
            case "ping":
                try reply(id, ["result": [:]])
            case "tools/list":
                try reply(id, ["result": ["tools": tools]])
            case "tools/call":
                guard let params = body["params"] as? [String: Any], params["name"] as? String == toolName,
                    let arguments = params["arguments"] as? [String: Any], arguments.count == 1,
                    let listID = arguments["list_id"] as? String, (1...128).contains(listID.count),
                    !listID.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains)
                else {
                    try reply(id, ["error": ["code": -32602, "message": "Indica el identificador de una lista de Recordatorios."]])
                    continue
                }
                let output: [String: Any]
                if #available(macOS 14, *) {
                    output = await readList(listID, from: store)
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
