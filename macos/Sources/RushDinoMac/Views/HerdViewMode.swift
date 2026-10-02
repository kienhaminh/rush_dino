import SwiftUI

enum HerdViewMode: String, CaseIterable, Identifiable {
    static let storageKey = "herdViewMode"

    case list, grid

    var id: String { rawValue }
    var title: String { self == .list ? "List" : "Grid" }
    var symbol: AppIcon.Name { self == .list ? .list : .grid }
}

struct HerdViewModePicker: View {
    @Binding var selection: HerdViewMode

    var body: some View {
        SegmentedControl("Herd view mode", selection: $selection, title: \.title, symbol: \.symbol)
            .controlSize(.small)
            .fixedSize()
    }
}
