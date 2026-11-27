import SwiftUI

/// Grey `fill` track with a `surface` face under the chosen segment.
struct SegmentedControl<Value: Hashable>: View {
    let label: String
    @Binding var selection: Value
    let options: [Value]
    let title: (Value) -> String
    var symbol: ((Value) -> String)?

    @Environment(\.controlSize) private var controlSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.isEnabled) private var isEnabled
    @Namespace private var pill

    var body: some View {
        let metrics = ControlMetrics(controlSize)
        HStack(spacing: 1) {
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
                .buttonStyle(SegmentButtonStyle(selected: option == selection, metrics: metrics))
                .matchedGeometryEffect(id: option, in: pill, isSource: true)
                .accessibilityAddTraits(option == selection ? .isSelected : [])
            }
        }
        .background {
            RoundedRectangle(cornerRadius: 5)
                .fill(Theme.surface)
                .controlShadow()
                .matchedGeometryEffect(id: selection, in: pill, isSource: false)
                .opacity(isEnabled ? 1 : 0.45)
        }
        .padding(2)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: 7))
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

    func makeBody(configuration: Configuration) -> some View {
        SegmentBody(configuration: configuration, selected: selected, metrics: metrics)
    }
}

private struct SegmentBody: View {
    let configuration: ButtonStyleConfiguration
    let selected: Bool
    let metrics: ControlMetrics

    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.isFocused) private var isFocused
    @State private var hovering = false

    var body: some View {
        configuration.label
            .font(.ui(max(metrics.font - 0.5, 11), .medium))
            .labelStyle(.titleAndIcon)
            .lineLimit(1)
            .foregroundStyle(selected || hovering ? Theme.text : Theme.textSubtle)
            .padding(.horizontal, metrics.padding - 2)
            .frame(maxWidth: .infinity, minHeight: metrics.height - 4)
            .background(configuration.isPressed ? Theme.press : .clear, in: RoundedRectangle(cornerRadius: 5))
            .focusRing(isFocused, radius: 5)
            .opacity(isEnabled ? 1 : 0.45)
            .contentShape(Rectangle())
            .onHover { hovering = $0 }
    }
}
