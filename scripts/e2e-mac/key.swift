// Presses or releases the right Command key, as the keyboard would: `swift key.swift down|up`
import CoreGraphics
import Foundation
let down = CommandLine.arguments.dropFirst().first == "down"
let source = CGEventSource(stateID: .hidSystemState)
guard let event = CGEvent(keyboardEventSource: source, virtualKey: 54, keyDown: down) else { exit(1) }
event.type = .flagsChanged
event.flags = down ? CGEventFlags(rawValue: CGEventFlags.maskCommand.rawValue | 0x10) : []
event.post(tap: .cghidEventTap)
