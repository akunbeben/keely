// keely-preview: shows one file in the Quick Look panel, as Space does in Finder.
// Closing the panel exits and gives the focus back. So does the end of stdin, which Keely holds
// open: the panel goes away when Keely quits or previews another file.
//
// Usage: keely-preview <file> <title>
import AppKit
import Quartz

let args = CommandLine.arguments
guard args.count == 3 else { exit(2) }

final class Item: NSObject, QLPreviewItem {
    let previewItemURL: URL!
    let previewItemTitle: String!
    init(_ path: String, _ title: String) {
        previewItemURL = URL(fileURLWithPath: path)
        previewItemTitle = title
    }
}

final class Preview: NSObject, NSApplicationDelegate, QLPreviewPanelDataSource {
    let item = Item(args[1], args[2])
    let caller = NSWorkspace.shared.frontmostApplication
    var visible: NSKeyValueObservation?

    func applicationDidFinishLaunching(_: Notification) {
        guard let panel = QLPreviewPanel.shared() else { exit(3) }
        NSApp.activate(ignoringOtherApps: true)
        panel.makeKeyAndOrderFront(nil)
        visible = panel.observe(\.isVisible) { [weak self] panel, _ in
            if !panel.isVisible { self?.close() }
        }
    }

    /// Only an active preview hands the focus back: the user may have moved to another app.
    func close() {
        if NSApp.isActive, let caller {
            if #available(macOS 14, *) { NSApp.yieldActivation(to: caller) }
            caller.activate()
        }
        NSApp.terminate(nil)
    }

    // The panel finds its controller through the responder chain, which ends at this delegate.
    override func acceptsPreviewPanelControl(_: QLPreviewPanel!) -> Bool { true }
    override func beginPreviewPanelControl(_ panel: QLPreviewPanel!) { panel.dataSource = self }
    override func endPreviewPanelControl(_ panel: QLPreviewPanel!) { panel.dataSource = nil }

    func numberOfPreviewItems(in _: QLPreviewPanel!) -> Int { 1 }
    func previewPanel(_: QLPreviewPanel!, previewItemAt _: Int) -> QLPreviewItem! { item }
}

Thread.detachNewThread {
    while !FileHandle.standardInput.availableData.isEmpty {}
    exit(0)
}

let preview = Preview()
NSApplication.shared.setActivationPolicy(.accessory)
NSApp.delegate = preview
NSApp.run()
