import SwiftUI

/// Pop-up choice drawn as a secondary button showing the current value.
struct MenuPicker<Value: Hashable>: View {
    let label: String
    @Binding var selection: Value
    let options: [Value]
    let title: (Value) -> String

    init(_ label: String, selection: Binding<Value>, options: [Value], title: @escaping (Value) -> String) {
        self.label = label
        _selection = selection
        self.options = options
        self.title = title
    }

    var body: some View {
        Menu {
            Picker(label, selection: $selection) {
                ForEach(options, id: \.self) { Text(title($0)).tag($0) }
            }
            .pickerStyle(.inline)
            .labelsHidden()
            .toggleStyle(.automatic)
        } label: {
            MenuButtonLabel(text: title(selection))
        }
        .menuButton()
        .accessibilityLabel(label)
        .accessibilityValue(title(selection))
    }
}

/// A menu's label: the text and a down chevron.
struct MenuButtonLabel: View {
    let text: String

    var body: some View {
        HStack(spacing: 6) {
            Text(text).lineLimit(1).truncationMode(.tail)
            Image(systemName: "chevron.down")
                .font(.system(size: 9, weight: .semibold))
                .foregroundStyle(Theme.icon)
        }
    }
}

extension View {
    /// Draws a `Menu` as a secondary button.
    func menuButton() -> some View {
        menuStyle(.button).buttonStyle(.secondary).menuIndicator(.hidden)
    }
}
