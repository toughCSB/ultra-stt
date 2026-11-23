// Scoped synthetic TextEdit receiver smoke. No clipboard or product process.
// Uses the same bounded CGEvent Unicode chunks as qa/mac-repair-20261118/SendInputProbe.swift.
import AppKit
import ApplicationServices

func output(_ result: [String: Any], _ code: Int32 = 0) -> Never {
    if let data = try? JSONSerialization.data(withJSONObject: result, options: [.sortedKeys]),
       let value = String(data: data, encoding: .utf8) { print(value) }
    exit(code)
}
func attr(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    AXUIElementSetMessagingTimeout(element, 0.2)
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
}
func geometry(_ element: AXUIElement) -> CGRect? {
    guard let position = attr(element, kAXPositionAttribute), CFGetTypeID(position) == AXValueGetTypeID(),
          let size = attr(element, kAXSizeAttribute), CFGetTypeID(size) == AXValueGetTypeID() else { return nil }
    var point = CGPoint.zero
    var extent = CGSize.zero
    guard AXValueGetValue(position as! AXValue, .cgPoint, &point),
          AXValueGetValue(size as! AXValue, .cgSize, &extent),
          extent.width > 60, extent.height > 40 else { return nil }
    return CGRect(origin: point, size: extent)
}
guard CommandLine.arguments.count == 4,
      ["send", "restore"].contains(CommandLine.arguments[1]),
      let pid = Int32(CommandLine.arguments[2]), pid > 0,
      let bytes = try? Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[3])),
      let fixture = try? JSONSerialization.jsonObject(with: bytes) as? [String: Any],
      let title = fixture["title"] as? String,
      title.range(of: "^UltraSTT-QA-[0-9a-f]{12}\\.txt$", options: .regularExpression) != nil,
      let baseline = fixture["baseline"] as? String, baseline.count < 100,
      let expected = fixture["expected"] as? String, expected.count < 100,
      let runID = fixture["run_id"] as? String,
      title == "UltraSTT-QA-\(runID).txt",
      let bar = baseline.range(of: "|"),
      expected.hasPrefix(String(baseline[..<bar.upperBound])),
      expected.hasSuffix(String(baseline[bar.upperBound...])),
      let running = NSRunningApplication(processIdentifier: pid_t(pid)),
      running.bundleIdentifier == "com.apple.TextEdit", AXIsProcessTrusted() else {
    output(["status": "refused", "reason": "invalid_owned_fixture_or_process"], 2)
}
let prefix = String(baseline[..<bar.upperBound])
let suffix = String(baseline[bar.upperBound...])
let inserted = String(expected.dropFirst(prefix.count).dropLast(suffix.count))
let app = AXUIElementCreateApplication(pid_t(pid))
guard let ownedWindows = attr(app, kAXWindowsAttribute) as? [AXUIElement],
      ownedWindows.filter({ (attr($0, kAXTitleAttribute) as? String) == title }).count == 1 else {
    output(["status": "refused", "reason": "owned_window_not_unique"], 2)
}
_ = running.activate(options: [])
Thread.sleep(forTimeInterval: 0.12)
func ownedField() -> AXUIElement? {
    guard NSWorkspace.shared.frontmostApplication?.processIdentifier == pid,
          let windows = attr(app, kAXWindowsAttribute) as? [AXUIElement] else { return nil }
    let matches = windows.filter { (attr($0, kAXTitleAttribute) as? String) == title }
    guard matches.count == 1, let window = matches.first,
          (attr(window, kAXMinimizedAttribute) as? Bool) != true,
          let focusedWindow = attr(app, kAXFocusedWindowAttribute), CFEqual(window, focusedWindow),
          let fieldRef = attr(app, kAXFocusedUIElementAttribute), CFGetTypeID(fieldRef) == AXUIElementGetTypeID() else { return nil }
    let field = fieldRef as! AXUIElement
    guard (attr(field, kAXRoleAttribute) as? String) == (kAXTextAreaRole as String),
          let fieldWindow = attr(field, kAXWindowAttribute), CFEqual(window, fieldWindow),
          geometry(field) != nil else { return nil }
    return field
}
guard let field = ownedField(), let current = attr(field, kAXValueAttribute) as? String else {
    output(["status": "refused", "reason": "ownership_or_focus_lost"], 2)
}
if CommandLine.arguments[1] == "restore" {
    guard current == expected || current == baseline else {
        output(["status": "refused", "reason": "unexpected_owned_content"], 2)
    }
    guard AXUIElementSetAttributeValue(field, kAXValueAttribute as CFString, baseline as CFString) == .success,
          (attr(field, kAXValueAttribute) as? String) == baseline else {
        output(["status": "refused", "reason": "owned_restore_failed"], 2)
    }
    output(["status": "owned_baseline_restored", "run_id": runID])
}
guard current == baseline, !inserted.isEmpty, let bounds = geometry(field) else {
    output(["status": "refused", "reason": "baseline_changed"], 2)
}
// A click inside the verified owned editor gives TextEdit real key focus.
let click = CGPoint(x: bounds.minX + 20, y: bounds.minY + 20)
guard let down = CGEvent(mouseEventSource: CGEventSource(stateID: .combinedSessionState), mouseType: .leftMouseDown, mouseCursorPosition: click, mouseButton: .left),
      let up = CGEvent(mouseEventSource: CGEventSource(stateID: .combinedSessionState), mouseType: .leftMouseUp, mouseCursorPosition: click, mouseButton: .left),
      ownedField() != nil else { output(["status": "refused", "reason": "click_preflight_failed"], 2) }
down.post(tap: .cghidEventTap)
up.post(tap: .cghidEventTap)
Thread.sleep(forTimeInterval: 0.15)
guard let focused = ownedField(), (attr(focused, kAXValueAttribute) as? String) == baseline else {
    output(["status": "refused", "reason": "focus_after_click_failed"], 2)
}
var range = CFRange(location: prefix.utf16.count, length: 0)
guard let selected = AXValueCreate(.cfRange, &range),
      AXUIElementSetAttributeValue(focused, kAXSelectedTextRangeAttribute as CFString, selected) == .success else {
    output(["status": "refused", "reason": "caret_unavailable"], 2)
}
let characters = Array(inserted)
var sent = ""
for start in stride(from: 0, to: characters.count, by: 20) {
    let chunk = String(characters[start..<min(start + 20, characters.count)])
    guard let target = ownedField(),
          (attr(target, kAXValueAttribute) as? String) == prefix + sent + suffix,
          let event = CGEvent(keyboardEventSource: CGEventSource(stateID: .combinedSessionState), virtualKey: 0, keyDown: true) else {
        output(["status": "refused", "reason": "ownership_or_partial_value_changed"], 2)
    }
    let units = Array(chunk.utf16)
    event.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
    event.post(tap: .cghidEventTap)
    sent += chunk
    var matched = false
    for _ in 0..<40 {
        Thread.sleep(forTimeInterval: 0.025)
        guard let currentField = ownedField(), let value = attr(currentField, kAXValueAttribute) as? String else {
            output(["status": "refused", "reason": "focus_lost_after_chunk"], 2)
        }
        if value == prefix + sent + suffix { matched = true; break }
    }
    if !matched { output(["status": "refused", "reason": "chunk_not_received_exactly"], 2) }
}
output(["status": "synthetic_exact_receiver", "run_id": runID, "method": "scoped_cgevent_unicode_chunks"])
