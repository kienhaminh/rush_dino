import AppKit
import RushDinoCore
import SceneKit
import SwiftUI

struct KnowledgeGraphView: View {
    let facts: [BrainFact]
    let selectedFactID: String?
    let onSelectFact: (String) -> Void
    @State private var cameraRequest = GraphCameraRequest()

    var body: some View {
        KnowledgeGraphScene(facts: facts, selectedFactID: selectedFactID,
                            cameraRequest: cameraRequest, onSelectFact: onSelectFact)
            .overlay(alignment: .bottomLeading) {
                HStack(spacing: 2) {
                    cameraButton("Zoom in", icon: .plus, action: .closer)
                    cameraButton("Zoom out", icon: .minus, action: .farther)
                    Divider().frame(height: 16)
                    cameraButton("Fit graph", icon: .expand, action: .fit)
                }
                .padding(4)
                .background(Theme.surface, in: RoundedRectangle(cornerRadius: 8))
                .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.border, lineWidth: 0.5) }
                .padding(12)
            }
            .accessibilityLabel("Knowledge graph. Drag to rotate, scroll to zoom. Select facts in the Facts list for keyboard access.")
    }

    private func cameraButton(_ title: String, icon: AppIcon.Name, action: GraphCameraRequest.Action) -> some View {
        Button {
            cameraRequest = GraphCameraRequest(action: action)
        } label: {
            AppIcon(icon, size: 16).frame(width: 24, height: 24)
        }
        .buttonStyle(.plain).help(title).accessibilityLabel(title)
    }
}

private struct GraphCameraRequest: Equatable {
    enum Action { case fit, closer, farther }
    var id = UUID()
    var action: Action = .fit
}

private struct KnowledgeGraphScene: NSViewRepresentable {
    let facts: [BrainFact]
    let selectedFactID: String?
    let cameraRequest: GraphCameraRequest
    let onSelectFact: (String) -> Void
    @Environment(\.colorScheme) private var colorScheme

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> SCNView {
        let view = SCNView()
        view.scene = context.coordinator.scene
        view.pointOfView = context.coordinator.camera
        view.allowsCameraControl = true
        view.defaultCameraController.interactionMode = .orbitTurntable
        view.defaultCameraController.inertiaEnabled = false
        view.antialiasingMode = .multisampling4X
        view.addGestureRecognizer(NSClickGestureRecognizer(target: context.coordinator, action: #selector(Coordinator.selectFact(_:))))
        return view
    }

    func updateNSView(_ view: SCNView, context: Context) {
        let coordinator = context.coordinator
        coordinator.onSelectFact = onSelectFact
        let signature = facts.map { "\($0.id)|\($0.subject)|\($0.predicate)|\($0.object)|\($0.confidence)" }
        let changed = signature != coordinator.signature
        let dark = colorScheme == .dark
        if changed || coordinator.selectedFactID != selectedFactID || coordinator.dark != dark {
            coordinator.signature = signature
            coordinator.selectedFactID = selectedFactID
            coordinator.dark = dark
            coordinator.draw(facts, view: view, relayout: changed)
        }
        if coordinator.cameraRequest != cameraRequest {
            coordinator.cameraRequest = cameraRequest
            switch cameraRequest.action {
            case .fit: coordinator.fit(view)
            case .closer: coordinator.camera.simdPosition *= 0.8
            case .farther: coordinator.camera.simdPosition *= 1.25
            }
        }
    }

    @MainActor final class Coordinator: NSObject {
        let scene = SCNScene()
        let camera = SCNNode()
        private let content = SCNNode()
        var signature: [String]?
        var selectedFactID: String?
        var cameraRequest: GraphCameraRequest?
        var dark = false
        var onSelectFact: (String) -> Void = { _ in }
        private var positions: [String: SIMD3<Float>] = [:]
        private var radius: Float = 15

        override init() {
            super.init()
            camera.camera = SCNCamera()
            camera.camera?.fieldOfView = 42
            camera.camera?.zNear = 0.1
            camera.camera?.zFar = 1000
            scene.rootNode.addChildNode(camera)
            scene.rootNode.addChildNode(content)
            camera.position = SCNVector3(0, 0, 60)
        }

        func draw(_ facts: [BrainFact], view: SCNView, relayout: Bool) {
            content.childNodes.forEach { $0.removeFromParentNode() }
            let entities = Array(Set(facts.flatMap { [$0.subject, $0.object] })).sorted()
            if relayout { positions = GraphSpatialLayout.positions(entities: entities, facts: facts) }
            let background = NSColor(hex: dark ? 0x17181C : 0xFFFFFF)
            let foreground = NSColor(hex: dark ? 0xAFB1B6 : 0x4A4B50)
            let accent = NSColor(hex: dark ? 0x929EFE : 0x4749B7)
            view.backgroundColor = background
            scene.background.contents = background
            let selected = facts.first { $0.id == selectedFactID }
            for fact in facts {
                guard let start = positions[fact.subject], let end = positions[fact.object] else { continue }
                let color = fact.id == selectedFactID ? accent : fact.confidence < 0.75
                    ? NSColor(hex: dark ? 0xF2B361 : 0x845503) : foreground.withAlphaComponent(0.45)
                let delta = end - start
                let length = simd_length(delta)
                if length > 0.1 {
                    let line = SCNNode(geometry: SCNCylinder(radius: fact.id == selectedFactID ? 0.035 : 0.018,
                                                            height: CGFloat(length)))
                    line.simdPosition = (start + end) / 2
                    line.simdOrientation = simd_quatf(from: SIMD3<Float>(0, 1, 0), to: delta / length)
                    line.geometry?.firstMaterial = material(color)
                    line.name = fact.id
                    content.addChildNode(line)
                    let arrow = SCNNode(geometry: SCNCone(topRadius: 0, bottomRadius: 0.15, height: 0.45))
                    arrow.simdPosition = start + delta * 0.72
                    arrow.simdOrientation = line.simdOrientation
                    arrow.geometry?.firstMaterial = material(color)
                    arrow.name = fact.id
                    content.addChildNode(arrow)
                }
                let label = textNode(fact.predicate.replacingOccurrences(of: "_", with: " "),
                                     color: fact.id == selectedFactID ? accent : foreground,
                                     background: nil, height: 0.65)
                label.simdPosition = (start + end) / 2 + SIMD3<Float>(0, 0.55, 0)
                label.name = fact.id
                content.addChildNode(label)
            }
            for entity in entities {
                let highlighted = selected?.subject == entity || selected?.object == entity
                let label = textNode(entity, color: highlighted ? accent : foreground,
                                     background: NSColor(hex: dark ? 0x25262B : 0xF5F5F6), height: 1.35)
                label.simdPosition = positions[entity] ?? .zero
                label.name = facts.first { $0.subject == entity || $0.object == entity }?.id
                content.addChildNode(label)
            }
            radius = max(10, positions.values.map { simd_length($0) }.max() ?? 10)
            if relayout { fit(view) }
        }

        func fit(_ view: SCNView) {
            let aspect = Float(max(0.5, view.bounds.width / max(1, view.bounds.height)))
            camera.simdPosition = SIMD3<Float>(0, 0, radius * 3 / min(1, aspect))
            camera.eulerAngles = SCNVector3Zero
            view.defaultCameraController.target = SCNVector3Zero
        }

        @objc func selectFact(_ gesture: NSClickGestureRecognizer) {
            guard let view = gesture.view as? SCNView,
                  let id = view.hitTest(gesture.location(in: view), options: nil).first?.node.name else { return }
            onSelectFact(id)
        }

        private func material(_ color: NSColor) -> SCNMaterial {
            let material = SCNMaterial()
            material.lightingModel = .constant
            material.diffuse.contents = color
            material.isDoubleSided = true
            return material
        }

        private func textNode(_ text: String, color: NSColor, background: NSColor?, height: CGFloat) -> SCNNode {
            let attributes: [NSAttributedString.Key: Any] = [.font: NSFont.systemFont(ofSize: 26, weight: background == nil ? .regular : .medium), .foregroundColor: color]
            let rendered = NSAttributedString(string: String(text.prefix(64)), attributes: attributes)
            let size = NSSize(width: rendered.size().width + 28, height: 48)
            let image = NSImage(size: size, flipped: false) { rect in
                if let background {
                    background.setFill()
                    NSBezierPath(roundedRect: rect, xRadius: 24, yRadius: 24).fill()
                }
                rendered.draw(at: NSPoint(x: 14, y: (48 - rendered.size().height) / 2))
                return true
            }
            let plane = SCNPlane(width: height * size.width / size.height, height: height)
            let surface = SCNMaterial()
            surface.lightingModel = .constant
            surface.diffuse.contents = image
            surface.isDoubleSided = true
            plane.firstMaterial = surface
            let node = SCNNode(geometry: plane)
            node.constraints = [SCNBillboardConstraint()]
            return node
        }
    }
}
