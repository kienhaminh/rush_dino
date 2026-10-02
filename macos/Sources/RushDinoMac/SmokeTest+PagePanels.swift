import AppKit
import RushDinoCore
import SwiftUI

@MainActor
func renderPagePanelBoundaries(_ output: URL) throws {
    for width in [480, 1180] {
        let url = output.appendingPathComponent("panel-boundary-\(width).png")
        let panel = PagePanel(bottomInset: 76) {
            Color(.sRGB, red: 1, green: 0, blue: 0, opacity: 1).frame(height: 44)
        } content: {
            Color(.sRGB, red: 0, green: 0, blue: 1, opacity: 1)
                .padding(.vertical, -100)
        }
        .background(Color(.sRGB, red: 0, green: 1, blue: 0, opacity: 1))
        try snapshot(panel, appearance: .aqua, size: NSSize(width: width, height: 400), to: url)
        guard let bitmap = NSBitmapImageRep(data: try Data(contentsOf: url)),
              let header = bitmap.colorAt(x: width / 2, y: 22)?.usingColorSpace(.deviceRGB),
              let body = bitmap.colorAt(x: width / 2, y: 150)?.usingColorSpace(.deviceRGB),
              let footer = bitmap.colorAt(x: width / 2, y: 380)?.usingColorSpace(.deviceRGB),
              header.redComponent > 0.9, header.blueComponent < 0.1,
              body.blueComponent > 0.9, body.redComponent < 0.1,
              footer.greenComponent > 0.9, footer.blueComponent < 0.1 else {
            throw APIError(message: "Panel content escaped its header or bottom boundary at width \(width)")
        }
    }
    try Data("Header and bottom reserve remain clear with overflowing content at widths 480 and 1180.\n".utf8)
        .write(to: output.appendingPathComponent("panel-boundaries.txt"))
}
