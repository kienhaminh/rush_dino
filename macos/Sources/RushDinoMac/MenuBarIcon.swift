import AppKit

enum MenuBarIcon {
    static let image: NSImage = {
        let image = NSImage(size: NSSize(width: 18, height: 18), flipped: true) { rect in
            guard let context = NSGraphicsContext.current?.cgContext else { return false }
            context.saveGState()
            context.translateBy(x: rect.minX, y: rect.minY)
            context.scaleBy(x: rect.width / 1024, y: rect.height / 1024)
            let head = NSBezierPath()
            for points in MenuBarIconContours.paths {
                guard let first = points.first else { continue }
                head.move(to: first)
                for i in points.indices {
                    let count = points.count
                    let previous = points[(i + count - 1) % count]
                    let current = points[i]
                    let next = points[(i + 1) % count]
                    let after = points[(i + 2) % count]
                    head.curve(
                        to: next,
                        controlPoint1: CGPoint(x: current.x + (next.x - previous.x) / 6, y: current.y + (next.y - previous.y) / 6),
                        controlPoint2: CGPoint(x: next.x - (after.x - current.x) / 6, y: next.y - (after.y - current.y) / 6)
                    )
                }
                head.close()
            }
            head.windingRule = .evenOdd
            NSColor.black.setFill()
            head.fill()
            context.restoreGState()
            return true
        }
        image.isTemplate = true
        return image
    }()
}
