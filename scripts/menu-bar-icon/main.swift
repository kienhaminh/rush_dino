import AppKit

final class IconCanvas: NSView {
    override var isFlipped: Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        let image = MenuBarIcon.image.copy() as! NSImage
        image.isTemplate = false
        image.draw(in: bounds)
    }
}

let output = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
precondition(MenuBarIcon.image.isTemplate)
precondition(MenuBarIcon.image.size == NSSize(width: 18, height: 18))
let canvas = IconCanvas(frame: NSRect(x: 0, y: 0, width: 18, height: 18))
try canvas.dataWithPDF(inside: canvas.bounds).write(to: output.appendingPathComponent("rushdino-menu-bar.pdf"))

for scale in 1...3 {
    let pixels = 18 * scale
    let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
        isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
    )!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
    NSGraphicsContext.current!.cgContext.scaleBy(x: CGFloat(scale), y: CGFloat(scale))
    canvas.displayIgnoringOpacity(canvas.bounds, in: NSGraphicsContext.current!)
    NSGraphicsContext.restoreGraphicsState()
    let suffix = scale == 1 ? "" : "@\(scale)x"
    try bitmap.representation(using: .png, properties: [:])!.write(
        to: output.appendingPathComponent("rushdino-menu-bar\(suffix).png")
    )
}

print("Exported template icon: 18 pt, PNG at 1×/2×/3× and vector PDF to \(output.path)")

if CommandLine.arguments.contains("--show") {
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    item.button!.image = MenuBarIcon.image
    item.button!.setAccessibilityLabel("RushDino Icon Preview")
    let menu = NSMenu()
    menu.addItem(withTitle: "RushDino Icon Preview", action: nil, keyEquivalent: "")
    menu.addItem(withTitle: "Quit Icon Preview", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
    item.menu = menu
    precondition(item.button!.image!.isTemplate)
    print("Native NSStatusItem mounted with the production template image")
    fflush(stdout)
    app.run()
}
