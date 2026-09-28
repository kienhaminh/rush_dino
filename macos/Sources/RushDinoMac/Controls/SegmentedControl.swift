import SwiftUI

/// Recessed selector: a neutral key slides to the chosen segment. Never indigo, so a view keeps one accent.
struct SegmentedControl<Value: Hashable>: View {
    let label: String
    @Binding var selection: Value
    let options: [Value]
    let title: (Value) -> String
    var symbol: ((Value) -> String)?

    @Environment(\.controlSize) private var controlSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Namespace private var puck

    var body: some View {
        let metrics = ControlMetrics(controlSize)
        HStack(spacing: 2) {
            ForEach(options, id: \.self) { option in
                Button {
                    selection = option
                } label: {
                    if let symbol {
                        Label(title(option), systemImage: symbol(option))
                    } else {
                        Text(title(option))
                    }
                }
                .buttonStyle(SegmentButtonStyle(selected: option == selection, metrics: metrics, puck: puck))
                .accessibilityAddTraits(option == selection ? .isSelected : [])
            }
        }
        .padding(2)
        .background { Well(radius: metrics.radius + 2, outline: Theme.borderStrong) }
        .animation(controlMotion(reduceMotion, 0.2), value: selection)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
    }
}

extension SegmentedControl where Value: CaseIterable, Value.AllCases == [Value] {
    init(_ label: String, selection: Binding<Value>, title: @escaping (Value) -> String, symbol: ((Value) -> String)? = nil) {
        self.init(label: label, selection: selection, options: Value.allCases, title: title, symbol: symbol)
    }
}

private struct SegmentButtonStyle: ButtonStyle {
    let selected: Bool
    let metrics: ControlMetrics
    let puck: Namespace.ID

    func makeBody(configuration: Configuration) -> some View {
        SegmentBody(configuration: configuration, selected: selected, metrics: metrics, puck: puck)
    }
}

private struct SegmentBody: View {
    let configuration: ButtonStyleConfiguration
    let selected: Bool
    let metrics: ControlMetrics
    let puck: Namespace.ID

    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.controlPreview) private var preview
    @State private var hovering = false

    var body: some View {
        let depth = metrics.depth
        let pressed = configuration.isPressed || (selected && preview == .pressed)
        configuration.label
            .font(.system(size: metrics.font, weight: selected ? .semibold : .medium))
            .labelStyle(.titleAndIcon)
            .lineLimit(1)
            .foregroundStyle(selected || hovering ? Theme.text : Theme.textMuted)
            .padding(.horizontal, metrics.padding)
            .frame(maxWidth: .infinity, minHeight: metrics.height - 2)
            .offset(y: selected && pressed ? depth : 0)
            .padding(.bottom, depth)
            .background {
                if selected {
                    KeyCap(
                        face: Theme.key,
                        highlight: Theme.keyHighlight,
                        lip: Theme.keyLip,
                        outline: Theme.borderStrong,
                        radius: metrics.radius,
                        depth: depth,
                        pressed: pressed
                    )
                    .matchedGeometryEffect(id: "puck", in: puck)
                }
            }
            .opacity(isEnabled ? 1 : 0.45)
            .contentShape(Rectangle())
            .onHover { hovering = $0 }
    }
}
