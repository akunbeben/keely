// keely-call: starts a voice or video call in the official WhatsApp app and hides its main window.
// The bridge cannot place calls, so keely opens the chat in WhatsApp (whatsapp://send)
// and runs this to press the chat's call button through Accessibility. Once the call window is
// up, WhatsApp's main window closes; the call keeps running in its own window.
//
// Usage: keely-call <phone digits> <chat name> voice|video
// Nothing is pressed unless WhatsApp shows that chat, so a slow or wrong chat never gets a call.
import AppKit

let args = CommandLine.arguments
guard args.count == 4 else { exit(2) }
let (phone, name, video) = (args[1], args[2], args[3] == "video")
let wait: TimeInterval = 15

// Asks macOS for Accessibility access the first time; the chat stays open in WhatsApp meanwhile.
guard AXIsProcessTrustedWithOptions([kAXTrustedCheckOptionPrompt.takeUnretainedValue(): true] as CFDictionary) else { exit(3) }

func attr(_ e: AXUIElement, _ a: String) -> AnyObject? {
    var v: AnyObject?
    return AXUIElementCopyAttributeValue(e, a as CFString, &v) == .success ? v : nil
}
func text(_ e: AXUIElement, _ a: String) -> String { attr(e, a) as? String ?? "" }
func kids(_ e: AXUIElement, _ a: String = "AXChildren") -> [AXUIElement] { attr(e, a) as? [AXUIElement] ?? [] }
func press(_ e: AXUIElement) -> Bool { AXUIElementPerformAction(e, "AXPress" as CFString) == .success }

/// The element with an accessibility identifier, skipping the long chat and message lists.
func find(_ e: AXUIElement, _ id: String) -> AXUIElement? {
    for k in kids(e) {
        switch text(k, "AXIdentifier") {
        case id: return k
        case "ChatListView_TableView", "ChatMessagesTableView": continue
        default: if let f = find(k, id) { return f }
        }
    }
    return nil
}

func windows() -> [AXUIElement] {
    guard let app = NSRunningApplication.runningApplications(withBundleIdentifier: "net.whatsapp.WhatsApp").first,
          app.processIdentifier > 0 else { return [] }
    return kids(AXUIElementCreateApplication(app.processIdentifier), "AXWindows")
}

/// WhatsApp's header shows the contact's name (with direction marks, sometimes ", verified
/// user"), or the number when it is not a saved contact.
func sameChat(_ header: String) -> Bool {
    let marks = CharacterSet(charactersIn: "\u{200E}\u{200F}\u{202A}\u{202B}\u{202C}\u{202D}\u{202E}\u{2066}\u{2067}\u{2068}\u{2069}")
    let h = String(header.unicodeScalars.filter { !marks.contains($0) }).trimmingCharacters(in: .whitespaces)
    let digits = h.filter(\.isASCII).filter(\.isNumber)
    return (!name.isEmpty && (h == name || h.hasPrefix(name + ","))) || (digits.count >= 8 && digits == phone)
}

func poll<T>(_ f: () -> T?) -> T? {
    let end = Date().addingTimeInterval(wait)
    while Date() < end {
        if let v = f() { return v }
        Thread.sleep(forTimeInterval: 0.25)
    }
    return nil
}

let id = video ? "NavigationBar_VideoCallButton" : "NavigationBar_CallButton"
guard let (main, button) = poll({ () -> (AXUIElement, AXUIElement)? in
    for w in windows() {
        if let h = find(w, "NavigationBar_HeaderViewButton"), sameChat(text(h, "AXDescription")), let b = find(w, id) { return (w, b) }
    }
    return nil
}) else { exit(4) }
guard press(button) else { exit(5) }

// Close the main window only once the call has its own window, so a call that fails to start
// leaves WhatsApp in view.
guard poll({ windows().contains { !CFEqual($0, main) } ? true : nil }) != nil,
      let close = attr(main, "AXCloseButton") else { exit(6) }
_ = press(close as! AXUIElement)
