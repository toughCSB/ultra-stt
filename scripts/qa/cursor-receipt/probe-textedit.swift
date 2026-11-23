import AppKit
import ApplicationServices

func output(_ data: [String: Any], _ code: Int32 = 0) -> Never {
    if let bytes = try? JSONSerialization.data(withJSONObject: data, options: [.sortedKeys]), let line = String(data: bytes, encoding: .utf8) { print(line) }
    exit(code)
}
func attr(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    AXUIElementSetMessagingTimeout(element, 0.2)
    var value: CFTypeRef?
    return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
}
guard CommandLine.arguments.count == 4 || CommandLine.arguments.count == 5,
      CommandLine.arguments[1] == "textedit",
      let number = Int32(CommandLine.arguments[2]), number > 0,
      CommandLine.arguments[3].range(of: "^UltraSTT-QA-[0-9a-f]{12}\\.txt$", options: .regularExpression) != nil else { output(["owned": false], 2) }
let pid = pid_t(number)
let title = CommandLine.arguments[3]
guard AXIsProcessTrusted(),
      let running = NSRunningApplication(processIdentifier: pid),
      running.bundleIdentifier == "com.apple.TextEdit" else { output(["owned": false], 2) }
let app = AXUIElementCreateApplication(pid)
guard let windows = attr(app, kAXWindowsAttribute) as? [AXUIElement] else { output(["owned": false], 2) }
let matches = windows.filter { (attr($0, kAXTitleAttribute) as? String)?.hasPrefix(title) == true }
if CommandLine.arguments.count == 5 && CommandLine.arguments[4] == "activate" && matches.count == 1 {
    _ = running.activate(options: [])
    Thread.sleep(forTimeInterval: 0.2)
}
guard matches.count == 1, let window = matches.first,
      NSWorkspace.shared.frontmostApplication?.processIdentifier == pid,
      (attr(window, kAXMinimizedAttribute) as? Bool) != true,
      (attr(window, kAXMainAttribute) as? Bool) == true,
      let focusedWindow = attr(app, kAXFocusedWindowAttribute), CFEqual(window, focusedWindow),
      let fieldRef = attr(app, kAXFocusedUIElementAttribute), CFGetTypeID(fieldRef) == AXUIElementGetTypeID() else { output(["owned": false], 2) }
let field = fieldRef as! AXUIElement
let role = attr(field, kAXRoleAttribute) as? String ?? ""
guard role == (kAXTextAreaRole as String) || role == (kAXTextFieldRole as String),
      let fieldWindow = attr(field, kAXWindowAttribute), CFEqual(window, fieldWindow),
      let value = attr(field, kAXValueAttribute) as? String else { output(["owned": false], 2) }
if CommandLine.arguments.count == 5 && CommandLine.arguments[4] == "focus-editor" {
    guard AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue) == .success else { output(["owned": false], 2) }
}
if CommandLine.arguments.count == 5 && CommandLine.arguments[4] == "set-caret" {
    guard CommandLine.arguments[4] == "set-caret", let bar = value.range(of: "|") else { output(["owned": false], 2) }
    let offset = value.utf16.distance(from: value.utf16.startIndex, to: bar.upperBound.samePosition(in: value.utf16)!)
    var selection = CFRange(location: offset, length: 0)
    guard let selected = AXValueCreate(.cfRange, &selection),
          AXUIElementSetAttributeValue(field, kAXSelectedTextRangeAttribute as CFString, selected) == .success else { output(["owned": false], 2) }
}
output(["owned": true, "focused": true, "visible": true, "value": value])
