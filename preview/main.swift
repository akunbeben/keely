// keely-preview: shows one file in the Quick Look panel, as Space does in Finder.
// Closing the panel exits and gives the focus back. So does the end of stdin, which Keely holds
// open: the panel goes away when Keely quits or previews another file.
//
// It also draws a file's thumbnail, as a PNG on stdout, and fails when the file has none.
//
// Usage: keely-preview show <file> <title>
//        keely-preview thumbnail <file> <pixels>
import AppKit
import Quartz
import QuickLookThumbnailing

let args = CommandLine.arguments
guard args.count == 4 else { exit(2) }

/// Longest wait for a thumbnail: a file on a slow disk must not hold up the next one.
let thumbnailTimeout = 10.0

/// `image` in 8-bit sRGB: an HDR photo's thumbnail has 16 bits a channel, which Keely can't show.
func eightBit(_ image: CGImage) -> CGImage? {
    guard let space = CGColorSpace(name: CGColorSpace.sRGB),
          let canvas = CGContext(
              data: nil, width: image.width, height: image.height, bitsPerComponent: 8, bytesPerRow: 0,
              space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    else { return nil }
    canvas.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
    return canvas.makeImage()
}

func drawThumbnail(_ path: String, side: Double) -> Never {
    let request = QLThumbnailGenerator.Request(
        fileAt: URL(fileURLWithPath: path), size: CGSize(width: side, height: side), scale: 1,
        representationTypes: .thumbnail)
    QLThumbnailGenerator.shared.generateBestRepresentation(for: request) { thumbnail, _ in
        guard let drawn = thumbnail?.cgImage, let image = eightBit(drawn),
              let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
        else { exit(1) }
        FileHandle.standardOutput.write(png)
        exit(0)
    }
    Thread.sleep(forTimeInterval: thumbnailTimeout)
    exit(1)
}

if args[1] == "thumbnail" {
    guard let side = Double(args[3]) else { exit(2) }
    drawThumbnail(args[2], side: side)
}

final class Item: NSObject, QLPreviewItem {
    let previewItemURL: URL!
    let previewItemTitle: String!
    init(_ path: String, _ title: String) {
        previewItemURL = URL(fileURLWithPath: path)
        previewItemTitle = title
    }
}

final class Preview: NSObject, NSApplicationDelegate, QLPreviewPanelDataSource {
    let item = Item(args[2], args[3])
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
