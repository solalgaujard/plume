// A window with one text view that takes the keyboard focus and writes its content to a file twice a second:
// a place to dictate into for end-to-end tests, without asking the system to control another app.
//   swift textwin.swift <output file> <seconds> [initial text]
import AppKit
let out = CommandLine.arguments[1]
let seconds = Double(CommandLine.arguments[2]) ?? 20
let app = NSApplication.shared
app.setActivationPolicy(.regular)
// Cmd+V and Cmd+C reach a text view through the Edit menu: a window without a menu would ignore them.
let menu = NSMenu()
let editItem = NSMenuItem()
let edit = NSMenu(title: "Edit")
edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
editItem.submenu = edit
menu.addItem(editItem)
app.mainMenu = menu
let window = NSWindow(contentRect: NSRect(x: 200, y: 500, width: 560, height: 220), styleMask: [.titled, .closable], backing: .buffered, defer: false)
window.title = "Plume test field"
let scroll = NSScrollView(frame: window.contentView!.bounds)
let text = NSTextView(frame: scroll.bounds)
text.font = .systemFont(ofSize: 15)
text.isAutomaticQuoteSubstitutionEnabled = false
text.isAutomaticDashSubstitutionEnabled = false
text.isAutomaticSpellingCorrectionEnabled = false
if CommandLine.arguments.count > 3 { text.string = CommandLine.arguments[3]; text.setSelectedRange(NSRange(location: text.string.utf16.count, length: 0)) }
scroll.documentView = text
window.contentView = scroll
window.makeKeyAndOrderFront(nil)
window.makeFirstResponder(text)
app.activate(ignoringOtherApps: true)
Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { _ in try? text.string.write(toFile: out, atomically: true, encoding: .utf8) }
DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { try? text.string.write(toFile: out, atomically: true, encoding: .utf8); exit(0) }
app.run()
