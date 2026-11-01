import AppKit
import RushDinoCore
import SwiftUI

/// A workflow as a graph: nodes in layers joined by curves, on a dotted canvas you pan and zoom.
struct WorkflowCanvas: View {
    let model: WorkflowGraphModel
    let agentName: (WorkflowNode) -> String
    let selectedID: String?
    @Binding var zoom: CGFloat
    @Binding var pan: CGSize
    var onSelect: (String) -> Void

    var body: some View {
        GeometryReader { proxy in
            ZStack(alignment: .topLeading) {
                DotGrid()
                PanSurface(
                    onPan: { pan.width += $0.width; pan.height += $0.height },
                    onZoom: { factor, point in zoom(by: factor, around: point) }
                )
                world
                    .frame(width: model.worldSize.width, height: model.worldSize.height, alignment: .topLeading)
                    .scaleEffect(zoom, anchor: .topLeading)
                    .offset(x: pan.width, y: pan.height + Self.topInset)
                    .frame(width: proxy.size.width, height: proxy.size.height, alignment: .topLeading)
            }
            .clipped()
            .background(Theme.canvas)
            .overlay(alignment: .bottomTrailing) {
                legend(canvas: proxy.size)
                    .padding(.trailing, 16)
                    .padding(.bottom, 84)
            }
        }
    }

    private func legend(canvas: CGSize) -> some View {
        VStack(alignment: .trailing, spacing: 10) {
            HStack(spacing: 6) {
                Image(systemName: "person.2").font(.system(size: 11))
                Text("\(model.agentTaskCount) agent \(model.agentTaskCount == 1 ? "task" : "tasks")")
                if model.functionCount > 0 {
                    Text("ƒ").font(.system(size: 12, weight: .medium))
                    Text("\(model.functionCount) \(model.functionCount == 1 ? "function" : "functions")")
                }
            }
            HStack(spacing: 16) {
                HStack(spacing: 14) {
                    ForEach(WorkflowCanvas.legendStates, id: \.0) { state, word in
                        let count = model.count(state)
                        if count > 0 {
                            HStack(spacing: 6) {
                                WorkflowStateDot(state: state)
                                Text("\(count) \(word)")
                            }
                        }
                    }
                }
                zoomControls(canvas: canvas)
            }
        }
        .font(.system(size: 12))
        .foregroundStyle(Theme.textSubtle)
    }

    private static let legendStates: [(WorkflowNodeState, String)] = [
        (.done, "succeeded"), (.running, "running"), (.waiting, "waiting"), (.failed, "failed"), (.pending, "pending"),
    ]

    private func zoomControls(canvas: CGSize) -> some View {
        let center = CGPoint(x: canvas.width / 2, y: canvas.height / 2)
        return HStack(spacing: 0) {
            zoomButton("minus", "Zoom out") { zoom(by: 1 / 1.2, around: center) }
            Text("\(Int((zoom * 100).rounded()))%")
                .font(.system(size: 12))
                .monospacedDigit()
                .foregroundStyle(Theme.textMuted)
                .frame(minWidth: 40)
            zoomButton("plus", "Zoom in") { zoom(by: 1.2, around: center) }
            zoomButton("arrow.up.left.and.arrow.down.right", "Fit to view") { fit(canvas) }
        }
        .padding(.horizontal, 3)
        .frame(height: 30)
        .popupSurface(radius: Theme.Radius.lg)
    }

    private func zoomButton(_ symbol: String, _ label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: 11, weight: .medium)).frame(width: 26, height: 26)
        }
        .buttonStyle(.icon)
        .accessibilityLabel(label)
    }

    private func fit(_ canvas: CGSize) {
        let world = model.worldSize
        guard world.width > 0, world.height > 0 else { return }
        zoom = min(max(min(canvas.width / world.width, canvas.height / world.height, 1), Self.zoomRange.lowerBound), 1)
        pan = .zero
    }

    private var world: some View {
        ZStack(alignment: .topLeading) {
            Canvas { context, _ in drawEdges(context) }
                .allowsHitTesting(false)
            ForEach(model.items) { item in
                let origin = model.origin(item)
                WorkflowNodeCard(
                    item: item,
                    agent: assignmentName(item.node),
                    showsAgentAvatar: item.node.capability != "function",
                    status: model.statusLine(item),
                    selected: selectedID == item.id
                ) { onSelect(item.id) }
                .help(item.node.id)
                .offset(x: origin.x, y: origin.y)
            }
        }
    }

    private func assignmentName(_ node: WorkflowNode) -> String {
        switch node.capability {
        case "function": "Function · \(node.function ?? "Unconfigured")"
        case "agent_session": "Agent session · \(agentName(node))"
        default: agentName(node)
        }
    }

    private func zoom(by factor: CGFloat, around point: CGPoint) {
        let next = min(max(zoom * factor, Self.zoomRange.lowerBound), Self.zoomRange.upperBound)
        let applied = next / zoom
        pan = CGSize(
            width: point.x - (point.x - pan.width) * applied,
            height: (point.y - Self.topInset) - ((point.y - Self.topInset) - pan.height) * applied
        )
        zoom = next
    }

    static let zoomRange: ClosedRange<CGFloat> = 0.4...2
    /// Keeps the first row of nodes clear of the actions popup.
    private static let topInset: CGFloat = 36

    private func drawEdges(_ context: GraphicsContext) {
        let selected = selectedID
        var labels: [(CGPoint, String)] = []
        for target in model.items {
            for sourceID in target.node.dependsOn {
                guard let source = model.item(sourceID) else { continue }
                let from = model.origin(source)
                let to = model.origin(target)
                let start = CGPoint(x: from.x + WorkflowGraphModel.nodeWidth, y: from.y + WorkflowGraphModel.nodeHeight / 2)
                let end = CGPoint(x: to.x, y: to.y + WorkflowGraphModel.nodeHeight / 2)
                let reach = max(28, (end.x - start.x) * 0.5)
                let control1 = CGPoint(x: start.x + reach, y: start.y)
                let control2 = CGPoint(x: end.x - reach, y: end.y)
                var curve = Path()
                curve.move(to: start)
                curve.addCurve(to: CGPoint(x: end.x - 1, y: end.y), control1: control1, control2: control2)

                let highlighted = source.id == selected || target.id == selected
                let tone = Self.edgeTone(target.state, highlighted: highlighted)
                context.stroke(curve, with: .color(tone.color), style: tone.style)

                var head = Path()
                head.move(to: CGPoint(x: -6, y: -3.4))
                head.addLine(to: .zero)
                head.addLine(to: CGPoint(x: -6, y: 3.4))
                let angle = atan2(end.y - control2.y, end.x - control2.x)
                let transform = CGAffineTransform(translationX: end.x, y: end.y).rotated(by: angle)
                context.stroke(
                    head.applying(transform), with: .color(tone.arrow),
                    style: StrokeStyle(lineWidth: 1.4, lineCap: .round, lineJoin: .round)
                )
                if highlighted, end.x - start.x >= labelWidth(source, target) + 12, let name = linkName(source, target) {
                    labels.append((CGPoint(x: (start.x + end.x) / 2, y: (start.y + end.y) / 2), name))
                }
            }
        }
        for (center, name) in labels {
            let width = CGFloat(name.count) * 6.3 + 16
            let pill = CGRect(x: center.x - width / 2, y: center.y - 9, width: width, height: 18)
            context.fill(Path(roundedRect: pill, cornerRadius: 9), with: .color(Theme.surface))
            context.stroke(Path(roundedRect: pill, cornerRadius: 9), with: .color(Theme.borderStrong))
            context.draw(
                Text(name).font(.system(size: 10.5, design: .monospaced)).foregroundStyle(Theme.textMuted),
                at: center
            )
        }
    }

    private func linkName(_ source: WorkflowNodeItem, _ target: WorkflowNodeItem) -> String? {
        source.node.outputs.first { target.node.inputs.contains($0) }.map(plainName)
    }

    private func labelWidth(_ source: WorkflowNodeItem, _ target: WorkflowNodeItem) -> CGFloat {
        CGFloat(linkName(source, target)?.count ?? 0) * 6.3 + 16
    }

    private static func edgeTone(_ state: WorkflowNodeState, highlighted: Bool) -> (color: Color, arrow: Color, style: StrokeStyle) {
        if highlighted {
            return (Theme.accent, Theme.accent, StrokeStyle(lineWidth: 1.75, lineCap: .round))
        }
        switch state {
        case .running:
            return (Theme.accent, Theme.accent, StrokeStyle(lineWidth: 1.25, lineCap: .round, dash: [5, 4]))
        case .done:
            return (Theme.textSubtle.opacity(0.5), Theme.textSubtle.opacity(0.7), StrokeStyle(lineWidth: 1.25, lineCap: .round))
        default:
            return (
                Theme.textSubtle.opacity(0.45), Theme.textSubtle.opacity(0.6),
                StrokeStyle(lineWidth: 1.25, lineCap: .round, dash: [2, 4])
            )
        }
    }
}

private struct DotGrid: View {
    var body: some View {
        Canvas { context, size in
            let spacing: CGFloat = 22
            var path = Path()
            var y: CGFloat = spacing / 2
            while y < size.height {
                var x: CGFloat = spacing / 2
                while x < size.width {
                    path.addEllipse(in: CGRect(x: x - 0.7, y: y - 0.7, width: 1.4, height: 1.4))
                    x += spacing
                }
                y += spacing
            }
            context.fill(path, with: .color(Theme.text.opacity(0.15)))
        }
        .allowsHitTesting(false)
    }
}

/// One workflow node: state icon and title, who does it, and where it stands.
private struct WorkflowNodeCard: View {
    let item: WorkflowNodeItem
    let agent: String
    let showsAgentAvatar: Bool
    let status: String
    let selected: Bool
    let action: () -> Void
    @State private var hovering = false

    private var ring: Color {
        if selected { return Theme.accent }
        switch item.state {
        case .waiting: return Theme.attentionFill
        case .failed: return Theme.danger
        default: return hovering ? Theme.textSubtle : Theme.borderStrong
        }
    }

    private var halo: Color? {
        if selected { return item.state == .waiting ? Theme.attentionSurface : Theme.accentSurface }
        return item.state == .waiting ? Theme.attentionSurface : nil
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 11)
        Button(action: action) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .top, spacing: 7) {
                    WorkflowStateIcon(state: item.state)
                        .padding(.top, 1)
                    Text(item.title)
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(Theme.text)
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                }
                HStack(spacing: 6) {
                    if showsAgentAvatar {
                        AgentAvatar(id: item.node.agentId ?? "", size: 16)
                            .overlay {
                                if item.state == .running {
                                    RoundedRectangle(cornerRadius: 4.3).strokeBorder(Theme.accent, lineWidth: 1.5)
                                }
                            }
                            .opacity(item.state == .pending ? 0.5 : 1)
                    } else {
                        Text("ƒ")
                            .font(.system(size: 14, weight: .medium))
                            .foregroundStyle(Theme.textMuted)
                            .frame(width: 16)
                    }
                    Text(agent)
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.textMuted)
                        .lineLimit(1)
                }
                Text(status)
                    .font(.system(size: 11))
                    .foregroundStyle(item.state == .waiting ? Theme.attention : Theme.textSubtle)
                    .lineLimit(1)
            }
            .padding(.horizontal, 14)
            .frame(width: WorkflowGraphModel.nodeWidth, height: WorkflowGraphModel.nodeHeight, alignment: .leading)
            .background(item.state == .pending && !selected ? Color.clear : Theme.surface, in: shape)
            .background {
                if let halo {
                    shape.inset(by: -3.5).stroke(halo, lineWidth: 3.5)
                }
            }
            .overlay { shape.strokeBorder(ring, lineWidth: selected ? 1.5 : 1) }
            .overlay { ports }
            .shadow(color: .black.opacity(item.state == .pending ? 0 : 0.05), radius: 1, y: 1)
            .contentShape(shape)
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(item.title), \(agent), \(status)")
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private var ports: some View {
        let lit = selected || item.state == .running
        return HStack {
            port(lit)
            Spacer()
            port(lit)
        }
        .padding(.horizontal, -3.5)
    }

    private func port(_ lit: Bool) -> some View {
        Circle()
            .fill(Theme.surface)
            .overlay(Circle().strokeBorder(lit ? Theme.accent : Theme.borderStrong, lineWidth: lit ? 1.25 : 1))
            .frame(width: 7, height: 7)
    }
}

/// State glyph shared by the graph and the popup.
struct WorkflowStateIcon: View {
    let state: WorkflowNodeState
    var size: CGFloat = 15

    var body: some View {
        ZStack {
            switch state {
            case .done:
                Circle().fill(Tone.success.mark.opacity(0.12))
                Circle().strokeBorder(Tone.success.mark, lineWidth: 1.5)
                Tick().stroke(Tone.success.mark, style: stroke)
            case .running:
                Circle().strokeBorder(Theme.accentSurface, lineWidth: 1.5)
                Circle().trim(from: 0, to: 0.25).stroke(Theme.accent, style: stroke).rotationEffect(.degrees(-90))
            case .pending:
                Circle().strokeBorder(Theme.textSubtle, style: StrokeStyle(lineWidth: 1.5, dash: [2.3, 2.7]))
            case .waiting:
                Circle().fill(Theme.attentionSurface)
                Circle().strokeBorder(Theme.attentionFill, lineWidth: 1.5)
                Capsule().fill(Theme.attentionFill).frame(width: 1.5, height: size * 0.24).offset(y: -size * 0.1)
                Circle().fill(Theme.attentionFill).frame(width: 1.6, height: 1.6).offset(y: size * 0.2)
            case .failed:
                Circle().fill(Theme.dangerSurface)
                Circle().strokeBorder(Theme.danger, lineWidth: 1.5)
                Cross().stroke(Theme.danger, style: stroke)
            }
        }
        .frame(width: size, height: size)
        .padding(0.75)
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    private var stroke: StrokeStyle { StrokeStyle(lineWidth: 1.5, lineCap: .round, lineJoin: .round) }
}

private struct Tick: Shape {
    func path(in rect: CGRect) -> Path {
        Path { path in
            path.move(to: CGPoint(x: rect.width * 0.32, y: rect.height * 0.52))
            path.addLine(to: CGPoint(x: rect.width * 0.45, y: rect.height * 0.65))
            path.addLine(to: CGPoint(x: rect.width * 0.68, y: rect.height * 0.38))
        }
    }
}

private struct Cross: Shape {
    func path(in rect: CGRect) -> Path {
        Path { path in
            path.move(to: CGPoint(x: rect.width * 0.36, y: rect.height * 0.36))
            path.addLine(to: CGPoint(x: rect.width * 0.64, y: rect.height * 0.64))
            path.move(to: CGPoint(x: rect.width * 0.64, y: rect.height * 0.36))
            path.addLine(to: CGPoint(x: rect.width * 0.36, y: rect.height * 0.64))
        }
    }
}

/// AppKit surface under the graph: the window is movable by its background, so SwiftUI drags here would move it.
private struct PanSurface: NSViewRepresentable {
    var onPan: (CGSize) -> Void
    var onZoom: (CGFloat, CGPoint) -> Void

    func makeNSView(context: Context) -> SurfaceView { SurfaceView() }

    func updateNSView(_ view: SurfaceView, context: Context) {
        view.onPan = onPan
        view.onZoom = onZoom
    }

    final class SurfaceView: NSView {
        var onPan: (CGSize) -> Void = { _ in }
        var onZoom: (CGFloat, CGPoint) -> Void = { _, _ in }

        override var mouseDownCanMoveWindow: Bool { false }
        override var isFlipped: Bool { true }

        override func resetCursorRects() {
            addCursorRect(bounds, cursor: .openHand)
        }

        override func mouseDragged(with event: NSEvent) {
            onPan(CGSize(width: event.deltaX, height: event.deltaY))
        }

        override func scrollWheel(with event: NSEvent) {
            if event.modifierFlags.contains(.command) {
                onZoom(1 + event.scrollingDeltaY * 0.01, convert(event.locationInWindow, from: nil))
            } else {
                onPan(CGSize(width: event.scrollingDeltaX, height: event.scrollingDeltaY))
            }
        }

        override func magnify(with event: NSEvent) {
            onZoom(1 + event.magnification, convert(event.locationInWindow, from: nil))
        }
    }
}
