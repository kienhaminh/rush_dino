import SwiftUI

/// Text tabs for a page header: the active tab sits on a `selection` tint.
struct OpsTabs<Value: Hashable>: View {
    let label: String
    @Binding var selection: Value
    let options: [Value]
    let title: (Value) -> String
    var count: ((Value) -> Int?)?
    var height: CGFloat = 28

    var body: some View {
        HStack(spacing: 2) {
            ForEach(options, id: \.self) { option in
                OpsTab(title: title(option), count: count?(option), selected: option == selection, height: height) {
                    selection = option
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
    }
}

private struct OpsTab: View {
    let title: String
    let count: Int?
    let selected: Bool
    let height: CGFloat
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                Text(title)
                if let count {
                    Text("\(count)").font(.ui(12.5)).foregroundStyle(Theme.textSubtle).monospacedDigit()
                }
            }
            .font(.ui(12.5, .medium))
            .foregroundStyle(selected || hovering ? Theme.text : Theme.textSubtle)
            .padding(.horizontal, 10)
            .frame(height: height)
            .background(selected ? Theme.selection : .clear, in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

/// Small rounded state label ("At least", "No access") on its tone's surface.
struct StateTag: View {
    let text: String
    var tone: Tone = .neutral

    var body: some View {
        Text(text)
            .font(.ui(11.5, .medium))
            .foregroundStyle(tone.text)
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(tone.surface, in: RoundedRectangle(cornerRadius: 5))
    }
}

/// Heading of a block on a page: a semibold title with an optional muted caption.
struct BlockHeading: View {
    let title: String
    var caption: String?
    var monoCaption = true

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(title).font(.ui(Theme.secondary, .semibold))
            if let caption {
                Text(caption)
                    .font(monoCaption ? .mono(12) : .ui(11.5))
                    .foregroundStyle(Theme.textSubtle)
            }
        }
        .frame(minHeight: 24)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }
}

/// Grey grouped list: rows inside one `item` card, no dividers.
struct RowBlock<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        VStack(spacing: 0) {
            Group(subviews: content) { rows in
                ForEach(Array(rows.enumerated()), id: \.offset) { _, row in row }
            }
        }
        .padding(.vertical, 6)
        .background(Theme.item, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
        .clipShape(RoundedRectangle(cornerRadius: Theme.Radius.lg))
    }
}

/// Pop-up choice on a `surface` face with a down chevron, for pickers inside a page.
struct SelectField<Value: Hashable>: View {
    let label: String
    @Binding var selection: Value
    let options: [Value]
    let title: (Value) -> String
    var width: CGFloat?

    var body: some View {
        Menu {
            Picker(label, selection: $selection) {
                ForEach(options, id: \.self) { Text(title($0)).tag($0) }
            }
            .pickerStyle(.inline)
            .labelsHidden()
        } label: {
            HStack(spacing: 6) {
                Text(title(selection)).lineLimit(1).truncationMode(.tail)
                Spacer(minLength: 4)
                Image(systemName: "chevron.down")
                    .font(.ui(9, .semibold))
                    .foregroundStyle(Theme.icon)
            }
            .font(.ui(12.5))
            .foregroundStyle(Theme.text)
            .padding(.leading, 9)
            .padding(.trailing, 8)
            .frame(width: width, height: 28)
            .background(Theme.canvas, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
            .overlay(RoundedRectangle(cornerRadius: Theme.Radius.md).strokeBorder(Theme.hair2))
            .contentShape(RoundedRectangle(cornerRadius: Theme.Radius.md))
        }
        .menuStyle(.button)
        .menuIndicator(.hidden)
        .buttonStyle(.plain)
        .fixedSize(horizontal: width == nil, vertical: true)
        .accessibilityLabel(label)
        .accessibilityValue(title(selection))
    }
}
