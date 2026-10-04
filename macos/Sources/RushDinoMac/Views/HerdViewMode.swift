import SwiftUI

enum HerdViewMode: String, CaseIterable, Identifiable {
    static let storageKey = "herdViewMode"

    case grid, list

    var id: String { rawValue }
    var title: String { self == .list ? "List" : "Grid" }
    var symbol: String { self == .list ? "list.bullet" : "square.grid.2x2" }
}

/// Icon-only Grid / List switch: a `fill` track with a `surface` pill under the chosen mode.
struct HerdViewModePicker: View {
    @Binding var selection: HerdViewMode
    var label = "Agents view mode"

    var body: some View {
        HStack(spacing: 1) {
            ForEach(HerdViewMode.allCases) { mode in
                Button {
                    selection = mode
                } label: {
                    Image(systemName: mode.symbol)
                        .font(.system(size: 12))
                        .foregroundStyle(selection == mode ? Theme.text : Theme.textSubtle)
                        .frame(width: 30, height: 24)
                        .background {
                            if selection == mode {
                                RoundedRectangle(cornerRadius: Theme.Radius.sm)
                                    .fill(Theme.surface)
                                    .overlay(RoundedRectangle(cornerRadius: Theme.Radius.sm).strokeBorder(Theme.border))
                                    .shadow(color: .black.opacity(0.06), radius: 1, y: 1)
                            }
                        }
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(mode.title)
                .accessibilityLabel(mode.title)
                .accessibilityAddTraits(selection == mode ? .isSelected : [])
            }
        }
        .padding(2)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(label)
    }
}
