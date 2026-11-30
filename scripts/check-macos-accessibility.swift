/// Compile with swiftc and run from a host with macOS Accessibility access.
import AppKit
import ApplicationServices

func attribute(_ element: AXUIElement, _ key: String) -> CFTypeRef? {
    var value: CFTypeRef?
    let result = AXUIElementCopyAttributeValue(element, key as CFString, &value)
    return result == .success ? value : nil
}

func frame(_ element: AXUIElement) -> String {
    guard let position = attribute(element, kAXPositionAttribute),
          let size = attribute(element, kAXSizeAttribute),
          CFGetTypeID(position) == AXValueGetTypeID(),
          CFGetTypeID(size) == AXValueGetTypeID() else { return "" }
    var p = CGPoint.zero
    var s = CGSize.zero
    guard AXValueGetValue(position as! AXValue, .cgPoint, &p),
          AXValueGetValue(size as! AXValue, .cgSize, &s) else { return "" }
    return String(format: " frame=(%.1f, %.1f, %.1f, %.1f)", p.x, p.y, s.width, s.height)
}

let args = Array(CommandLine.arguments.dropFirst())
guard args.count == 1 || args.count == 3, let pid = args.first.flatMap(Int32.init), pid > 0 else {
    print("Usage: check-macos-accessibility PID [--press NAME | --increment NAME | --decrement NAME]")
    exit(2)
}
let actionNames = ["--press": kAXPressAction, "--increment": kAXIncrementAction, "--decrement": kAXDecrementAction]
let action = args.count == 3 ? actionNames[args[1]] : nil
guard args.count == 1 || action != nil else {
    print("Unknown action: \(args[1])")
    exit(2)
}
let target = args.count == 3 ? args[2] : nil
guard AXIsProcessTrusted() else {
    print("AXIsProcessTrusted() = false")
    exit(1)
}

let app = AXUIElementCreateApplication(pid)
var windows: CFTypeRef?
let result = AXUIElementCopyAttributeValue(app, kAXWindowsAttribute as CFString, &windows)
guard result == .success, let windows = windows as? [AXUIElement] else {
    print("AXWindows error \(result.rawValue)")
    exit(1)
}
let realWindows = windows.filter { attribute($0, kAXRoleAttribute) as? String == kAXWindowRole }
guard !realWindows.isEmpty else {
    let roles = windows.map { attribute($0, kAXRoleAttribute) as? String ?? "unknown" }
    print("AXWindows returned no AXWindow elements. Returned roles: \(roles)")
    exit(1)
}

var visited: Set<AXUIElement> = []
var matches: [AXUIElement] = []
func walk(_ element: AXUIElement, depth: Int) {
    guard visited.insert(element).inserted else { return }
    let role = attribute(element, kAXRoleAttribute) as? String ?? "?"
    let title = attribute(element, kAXTitleAttribute) as? String ?? ""
    let description = attribute(element, kAXDescriptionAttribute) as? String ?? ""
    let value = attribute(element, kAXValueAttribute).map { String(describing: $0) } ?? ""
    let valueDescription = attribute(element, "AXValueDescription") as? String ?? ""
    let enabled = attribute(element, kAXEnabledAttribute).map { String(describing: $0) } ?? ""
    let selected = attribute(element, kAXSelectedAttribute).map { String(describing: $0) } ?? ""
    var names: CFArray?
    AXUIElementCopyActionNames(element, &names)
    let actions = names as? [String] ?? []
    print(String(repeating: "  ", count: depth) + "\(role) title=\(title.debugDescription) description=\(description.debugDescription) value=\(value.debugDescription) valueDescription=\(valueDescription.debugDescription) enabled=\(enabled) selected=\(selected)\(frame(element)) \(actions)")
    if let target, let action, [title, description].contains(target), actions.contains(action) {
        matches.append(element)
    }
    for child in attribute(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
        walk(child, depth: depth + 1)
    }
}
for window in realWindows {
    walk(window, depth: 0)
}
if let target, let action {
    guard matches.count == 1, let element = matches.first else {
        print("\(matches.count) elements named \(target.debugDescription) support \(action)")
        exit(3)
    }
    let result = AXUIElementPerformAction(element, action as CFString)
    print("\(action) for \(target.debugDescription): \(result.rawValue)")
    exit(result == .success ? 0 : 4)
}
