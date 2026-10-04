import AppKit
import RushDinoCore
import SwiftUI

/// Facts at or below this confidence draw as amber edges and carry a caution in their details.
let brainLowConfidence = 0.75

/// Where each entity of the fact graph sits. The layout is a deterministic force simulation, so the
/// same facts always produce the same picture.
struct BrainGraphLayout: Equatable {
    struct Node: Equatable {
        var position: CGPoint
        var size: CGSize
        var label: String
        var degree: Int
    }

    var nodes: [String: Node] = [:]
    var hub: String?
    private(set) var bounds: CGRect = .zero

    static let labelFont = NSFont.systemFont(ofSize: 12, weight: .medium)
    static let hubFont = NSFont.systemFont(ofSize: 13, weight: .semibold)
    static let maxLabel = 28

    static func label(_ entity: String) -> String {
        entity.count > maxLabel ? String(entity.prefix(maxLabel - 1)) + "…" : entity
    }

    private static func extent(of nodes: [String: Node]) -> CGRect {
        guard let first = nodes.values.first else { return .zero }
        var rect = CGRect(origin: first.position, size: .zero)
        for node in nodes.values {
            rect = rect.union(CGRect(
                x: node.position.x - node.size.width / 2, y: node.position.y - node.size.height / 2,
                width: node.size.width, height: node.size.height
            ))
        }
        return rect
    }

    static func make(facts: [BrainFact]) -> BrainGraphLayout {
        let entities = Array(Set(facts.flatMap { [$0.subject, $0.object] })).sorted()
        guard !entities.isEmpty else { return BrainGraphLayout() }
        var degree: [String: Int] = [:]
        for fact in facts {
            degree[fact.subject, default: 0] += 1
            degree[fact.object, default: 0] += 1
        }
        let hub = entities.max { (degree[$0] ?? 0, $1) < (degree[$1] ?? 0, $0) }
        let index = Dictionary(uniqueKeysWithValues: entities.enumerated().map { ($1, $0) })
        let edges = facts.compactMap { fact -> (Int, Int)? in
            guard let a = index[fact.subject], let b = index[fact.object], a != b else { return nil }
            return (a, b)
        }

        var points = entities.enumerated().map { i, entity -> CGPoint in
            if entity == hub { return .zero }
            let angle = 2 * Double.pi * Double(i) / Double(entities.count)
            let radius = 90 + 12 * Double(entities.count).squareRoot() + Double(i % 3) * 22
            return CGPoint(x: cos(angle) * radius, y: sin(angle) * radius)
        }
        simulate(&points, edges: edges, pinned: hub.flatMap { index[$0] })

        let sizes = entities.map { entity -> CGSize in
            let font = entity == hub ? hubFont : labelFont
            let text = (label(entity) as NSString).size(withAttributes: [.font: font])
            return CGSize(width: ceil(text.width) + 22, height: ceil(text.height) + 10)
        }
        separate(&points, sizes: sizes, pinned: hub.flatMap { index[$0] })

        var layout = BrainGraphLayout(hub: hub)
        for (i, entity) in entities.enumerated() {
            layout.nodes[entity] = Node(position: points[i], size: sizes[i], label: label(entity), degree: degree[entity] ?? 0)
        }
        let box = extent(of: layout.nodes)
        for key in layout.nodes.keys {
            layout.nodes[key]?.position.x -= box.midX
            layout.nodes[key]?.position.y -= box.midY
        }
        layout.bounds = extent(of: layout.nodes)
        return layout
    }

    private static func simulate(_ points: inout [CGPoint], edges: [(Int, Int)], pinned: Int?) {
        let n = points.count
        guard n > 1 else { return }
        let ideal = 150.0
        var temperature = 60.0
        for _ in 0..<320 {
            var shift = [CGVector](repeating: .zero, count: n)
            for i in 0..<n {
                for j in (i + 1)..<n {
                    var dx = points[i].x - points[j].x
                    var dy = points[i].y - points[j].y
                    var distance = max(hypot(dx, dy), 0.01)
                    if distance < 0.5 {
                        dx = Double(i - j) * 0.5
                        dy = 0.3
                        distance = hypot(dx, dy)
                    }
                    let force = ideal * ideal / distance
                    shift[i].dx += dx / distance * force
                    shift[i].dy += dy / distance * force
                    shift[j].dx -= dx / distance * force
                    shift[j].dy -= dy / distance * force
                }
            }
            for (a, b) in edges {
                let dx = points[a].x - points[b].x
                let dy = points[a].y - points[b].y
                let distance = max(hypot(dx, dy), 0.01)
                let force = distance * distance / ideal
                shift[a].dx -= dx / distance * force
                shift[a].dy -= dy / distance * force
                shift[b].dx += dx / distance * force
                shift[b].dy += dy / distance * force
            }
            for i in 0..<n where i != pinned {
                shift[i].dx -= points[i].x * 0.8
                shift[i].dy -= points[i].y * 0.8
                let length = max(hypot(shift[i].dx, shift[i].dy), 0.01)
                let step = min(length, temperature)
                points[i].x += shift[i].dx / length * step
                points[i].y += shift[i].dy / length * step
            }
            temperature = max(temperature * 0.985, 0.5)
        }
    }

    /// Pushes overlapping labels apart along the axis that needs the smaller move.
    private static func separate(_ points: inout [CGPoint], sizes: [CGSize], pinned: Int?) {
        let gap = 14.0
        for _ in 0..<60 {
            var moved = false
            for i in 0..<points.count {
                for j in (i + 1)..<points.count {
                    let dx = points[j].x - points[i].x
                    let dy = points[j].y - points[i].y
                    let overlapX = (sizes[i].width + sizes[j].width) / 2 + gap - abs(dx)
                    let overlapY = (sizes[i].height + sizes[j].height) / 2 + gap - abs(dy)
                    guard overlapX > 0, overlapY > 0 else { continue }
                    moved = true
                    let alongX = overlapX * 1.6 < overlapY
                    let amount = (alongX ? overlapX : overlapY) / 2
                    let sign = (alongX ? dx : dy) >= 0 ? 1.0 : -1.0
                    let weightI = i == pinned ? 0.0 : (j == pinned ? 2.0 : 1.0)
                    let weightJ = j == pinned ? 0.0 : (i == pinned ? 2.0 : 1.0)
                    if alongX {
                        points[i].x -= sign * amount * weightI
                        points[j].x += sign * amount * weightJ
                    } else {
                        points[i].y -= sign * amount * weightI
                        points[j].y += sign * amount * weightJ
                    }
                }
            }
            if !moved { break }
        }
    }
}

/// Zoom relative to the fitted view, and the pan on top of it.
struct BrainGraphViewport: Equatable {
    var zoom: CGFloat = 1
    var pan: CGSize = .zero

    static let zoomRange: ClosedRange<CGFloat> = 0.3...4
}

/// The fact graph drawn on a Canvas: entities as pills, facts as arrows labelled with their predicate.
struct BrainGraphCanvas: View {
    let layout: BrainGraphLayout
    let facts: [BrainFact]
    let selectedFactID: String?
    let selectedEntity: String?
    /// Fact ids that match the search; nil while there is no search.
    let matched: Set<String>?
    /// Space the popups cover, kept clear when the graph is fitted.
    let reserved: EdgeInsets
    @Binding var viewport: BrainGraphViewport
    let pickFact: (String) -> Void
    let pickEntity: (String) -> Void

    @State private var dragStart: CGSize?
    @State private var magnifyStart: CGFloat?

    /// Where graph coordinates land on screen for one canvas size.
    private struct Frame {
        let scale: CGFloat
        let center: CGPoint
        let pan: CGSize

        func point(_ point: CGPoint) -> CGPoint {
            CGPoint(x: center.x + point.x * scale + pan.width, y: center.y + point.y * scale + pan.height)
        }
    }

    private func frame(in size: CGSize) -> Frame {
        let bounds = layout.bounds
        let area = CGRect(
            x: reserved.leading, y: reserved.top,
            width: max(size.width - reserved.leading - reserved.trailing, 80),
            height: max(size.height - reserved.top - reserved.bottom, 80)
        )
        let fit = bounds.width > 0 && bounds.height > 0
            ? min(area.width / (bounds.width + 40), area.height / (bounds.height + 40), 1.4)
            : 1
        return Frame(scale: fit * viewport.zoom, center: CGPoint(x: area.midX, y: area.midY), pan: viewport.pan)
    }

    var body: some View {
        GeometryReader { proxy in
            let frame = frame(in: proxy.size)
            Canvas { context, _ in draw(&context, frame) }
                .contentShape(Rectangle())
                .gesture(
                    DragGesture(minimumDistance: 3)
                        .onChanged { value in
                            let start = dragStart ?? viewport.pan
                            dragStart = start
                            viewport.pan = CGSize(width: start.width + value.translation.width, height: start.height + value.translation.height)
                        }
                        .onEnded { _ in dragStart = nil }
                )
                .gesture(
                    MagnifyGesture()
                        .onChanged { value in
                            let start = magnifyStart ?? viewport.zoom
                            magnifyStart = start
                            viewport.zoom = min(max(start * value.magnification, BrainGraphViewport.zoomRange.lowerBound), BrainGraphViewport.zoomRange.upperBound)
                        }
                        .onEnded { _ in magnifyStart = nil }
                )
                .onTapGesture(coordinateSpace: .local) { location in pick(at: location, frame) }
                .background(ScrollZoom { delta, location in zoom(by: exp(delta * 0.01), around: location, in: proxy.size) })
        }
        .accessibilityHidden(true)
    }

    private func zoom(by factor: CGFloat, around location: CGPoint, in size: CGSize) {
        let before = viewport.zoom
        let after = min(max(before * factor, BrainGraphViewport.zoomRange.lowerBound), BrainGraphViewport.zoomRange.upperBound)
        guard after != before else { return }
        let center = frame(in: size).center
        let ratio = after / before
        viewport.pan.width = (location.x - center.x) - ((location.x - center.x) - viewport.pan.width) * ratio
        viewport.pan.height = (location.y - center.y) - ((location.y - center.y) - viewport.pan.height) * ratio
        viewport.zoom = after
    }

    private func highlighted(_ fact: BrainFact) -> Bool {
        fact.id == selectedFactID || (selectedEntity != nil && (fact.subject == selectedEntity || fact.object == selectedEntity))
    }

    private func dimmed(_ fact: BrainFact) -> Bool {
        matched.map { !$0.contains(fact.id) } ?? false
    }

    private func selectedFact() -> BrainFact? { facts.first { $0.id == selectedFactID } }

    private func draw(_ context: inout GraphicsContext, _ frame: Frame) {
        let selected = selectedFact()
        for fact in facts {
            guard let from = layout.nodes[fact.subject], let to = layout.nodes[fact.object], fact.subject != fact.object else { continue }
            drawEdge(&context, fact: fact, from: from, to: to, frame: frame)
        }
        for (entity, node) in layout.nodes.sorted(by: { $0.key < $1.key }) {
            let on = entity == selectedEntity || (selected.map { $0.subject == entity || $0.object == entity } ?? false)
            let faded = matched.map { ids in !facts.contains { ids.contains($0.id) && ($0.subject == entity || $0.object == entity) } } ?? false
            drawNode(&context, entity: entity, node: node, frame: frame, selected: on, dim: faded)
        }
    }

    private func edgeEnds(from: BrainGraphLayout.Node, to: BrainGraphLayout.Node) -> (CGPoint, CGPoint) {
        (clip(from, toward: to.position), clip(to, toward: from.position))
    }

    private func clip(_ node: BrainGraphLayout.Node, toward target: CGPoint) -> CGPoint {
        let dx = target.x - node.position.x
        let dy = target.y - node.position.y
        guard dx != 0 || dy != 0 else { return node.position }
        let halfW = node.size.width / 2
        let halfH = node.size.height / 2
        let t = min(abs(dx) > 0 ? halfW / abs(dx) : .infinity, abs(dy) > 0 ? halfH / abs(dy) : .infinity)
        return CGPoint(x: node.position.x + dx * t, y: node.position.y + dy * t)
    }

    private func drawEdge(_ context: inout GraphicsContext, fact: BrainFact, from: BrainGraphLayout.Node, to: BrainGraphLayout.Node, frame: Frame) {
        let (start, end) = edgeEnds(from: from, to: to)
        let a = frame.point(start)
        let b = frame.point(end)
        let on = highlighted(fact)
        let dim = dimmed(fact)
        let low = fact.confidence < brainLowConfidence
        let base: Color = on ? Theme.accent : (low ? Theme.attentionFill : Theme.textSubtle)
        let color = base.opacity(on ? 1 : dim ? 0.12 : low ? 0.9 : 0.6)
        var line = Path()
        line.move(to: a)
        line.addLine(to: b)
        context.stroke(line, with: .color(color), lineWidth: on ? 1.5 : 1)

        let angle = atan2(b.y - a.y, b.x - a.x)
        let arrowLength: CGFloat = on ? 7 : 5.5
        let tip = CGPoint(x: a.x + (b.x - a.x) * 0.8, y: a.y + (b.y - a.y) * 0.8)
        var arrow = Path()
        arrow.move(to: tip)
        arrow.addLine(to: CGPoint(x: tip.x - cos(angle - 0.45) * arrowLength, y: tip.y - sin(angle - 0.45) * arrowLength))
        arrow.addLine(to: CGPoint(x: tip.x - cos(angle + 0.45) * arrowLength, y: tip.y - sin(angle + 0.45) * arrowLength))
        arrow.closeSubpath()
        context.fill(arrow, with: .color(color))

        let label = Text(fact.predicate.replacingOccurrences(of: "_", with: " "))
            .font(.system(size: 9.5, weight: on ? .semibold : .regular))
            .foregroundColor(on ? Theme.accentText : Theme.textSubtle)
        let resolved = context.resolve(label)
        let textSize = resolved.measure(in: CGSize(width: 400, height: 40))
        let mid = CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2)
        let rect = CGRect(x: mid.x - textSize.width / 2 - 3, y: mid.y - textSize.height / 2 - 1, width: textSize.width + 6, height: textSize.height + 2)
        context.fill(Path(roundedRect: rect, cornerRadius: 3), with: .color(Theme.canvas.opacity(dim ? 0.4 : 0.9)))
        context.opacity = dim ? 0.3 : 1
        context.draw(resolved, at: mid, anchor: .center)
        context.opacity = 1
    }

    private func drawNode(_ context: inout GraphicsContext, entity: String, node: BrainGraphLayout.Node, frame: Frame, selected: Bool, dim: Bool) {
        let hub = entity == layout.hub
        let scale = frame.scale
        let center = frame.point(node.position)
        let size = CGSize(width: node.size.width * scale, height: node.size.height * scale)
        let rect = CGRect(x: center.x - size.width / 2, y: center.y - size.height / 2, width: size.width, height: size.height)
        let path = Path(roundedRect: rect, cornerRadius: min(size.height / 2, 12 * scale))
        context.opacity = dim ? 0.28 : 1
        context.fill(path, with: .color(hub ? Theme.accentSurface : Theme.surface))
        let border: Color = selected ? Theme.accent : hub ? Theme.accent.opacity(0.4) : Theme.borderStrong
        context.stroke(path, with: .color(border), lineWidth: selected ? 2 : 1)
        let text = Text(node.label)
            .font(.system(size: (hub ? 13 : 12) * scale, weight: hub ? .semibold : .medium))
            .foregroundColor(hub ? Theme.accentText : Theme.text)
        context.draw(text, at: center, anchor: .center)
        context.opacity = 1
    }

    private func pick(at location: CGPoint, _ frame: Frame) {
        let scale = frame.scale
        for (entity, node) in layout.nodes {
            let center = frame.point(node.position)
            let rect = CGRect(
                x: center.x - node.size.width * scale / 2, y: center.y - node.size.height * scale / 2,
                width: node.size.width * scale, height: node.size.height * scale
            )
            if rect.contains(location) {
                pickEntity(entity)
                return
            }
        }
        var best: (id: String, distance: CGFloat)?
        for fact in facts {
            guard let from = layout.nodes[fact.subject], let to = layout.nodes[fact.object], fact.subject != fact.object else { continue }
            let (start, end) = edgeEnds(from: from, to: to)
            let distance = Self.distance(from: location, toSegment: frame.point(start), frame.point(end))
            if distance < 7, distance < (best?.distance ?? .infinity) { best = (fact.id, distance) }
        }
        if let best { pickFact(best.id) }
    }

    private static func distance(from point: CGPoint, toSegment a: CGPoint, _ b: CGPoint) -> CGFloat {
        let dx = b.x - a.x
        let dy = b.y - a.y
        let lengthSquared = dx * dx + dy * dy
        guard lengthSquared > 0 else { return hypot(point.x - a.x, point.y - a.y) }
        let t = max(0, min(1, ((point.x - a.x) * dx + (point.y - a.y) * dy) / lengthSquared))
        return hypot(point.x - (a.x + t * dx), point.y - (a.y + t * dy))
    }

    /// Current zoom as a percentage of the fitted view.
    static func percent(_ viewport: BrainGraphViewport) -> String {
        "\(Int((viewport.zoom * 100).rounded()))%"
    }
}

/// Reports scroll-wheel movement over its area without taking part in hit testing.
private struct ScrollZoom: NSViewRepresentable {
    let onScroll: (CGFloat, CGPoint) -> Void

    func makeNSView(context: Context) -> TrackingView { TrackingView() }

    func updateNSView(_ view: TrackingView, context: Context) {
        view.onScroll = onScroll
    }

    final class TrackingView: NSView {
        var onScroll: (CGFloat, CGPoint) -> Void = { _, _ in }
        private var monitor: Any?

        override var isFlipped: Bool { true }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let monitor { NSEvent.removeMonitor(monitor) }
            monitor = nil
            guard window != nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .scrollWheel) { [weak self] event in
                guard let self, event.window === self.window else { return event }
                let point = self.convert(event.locationInWindow, from: nil)
                guard self.bounds.contains(point) else { return event }
                self.onScroll(event.scrollingDeltaY, point)
                return nil
            }
        }

        deinit {
            if let monitor { NSEvent.removeMonitor(monitor) }
        }
    }
}
