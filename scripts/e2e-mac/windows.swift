// Lists the windows of an app (id, pid, layer, on screen, frame), to capture one with `screencapture -l <id>`:
//   swift windows.swift plume
import CoreGraphics
import Foundation
let name = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "plume"
let list = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]] ?? []
for w in list {
    guard let owner = w[kCGWindowOwnerName as String] as? String, owner.lowercased().contains(name.lowercased()) else { continue }
    let b = w[kCGWindowBounds as String] as? [String: Any] ?? [:]
    let h = (b["Height"] as? Double) ?? 0
    if h < 40 { continue }
    print("id", w[kCGWindowNumber as String] ?? 0, "pid", w[kCGWindowOwnerPID as String] ?? 0, owner, "layer", w[kCGWindowLayer as String] ?? 0, "onscreen", w[kCGWindowIsOnscreen as String] ?? false, b["X"] ?? 0, b["Y"] ?? 0, b["Width"] ?? 0, h, "alpha", w[kCGWindowAlpha as String] ?? 0)
}
