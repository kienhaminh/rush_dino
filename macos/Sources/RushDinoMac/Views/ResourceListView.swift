import RushDinoCore
import SwiftUI

/// Workspace section backed by an existing API resource.
struct ResourceListView: View {
    let destination: Destination
    let value: JSONValue?

    var body: some View {
        PagePanel(alignment: .leading, spacing: 12) {
            PageTitle(
                text: destination.title,
                count: value?.collectionItems.count
            )
        } content: {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 8) {
                    content
                }
                .padding(.vertical, 8)
            }
        }
        .pagePadding()
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    @ViewBuilder private var content: some View {
        if let value {
            let items = value.collectionItems
            if items.isEmpty {
                Meta(text: "Nothing here yet.")
            }
            rows(items)
        } else {
            DinoLoader()
        }
    }

    private func rows(_ items: [JSONValue]) -> some View {
        ForEach(Array(items.enumerated()), id: \.offset) { _, item in
            ResourceRow(item: item)
        }
    }
}

private struct ResourceRow: View {
    let item: JSONValue
    @State private var hovering = false
    @State private var expanded = false

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(item.displayTitle).font(.system(size: Theme.body))
            if let subtitle = item.displaySubtitle {
                Meta(text: subtitle)
            }
            if expanded {
                Text(item.pretty)
                    .font(.system(size: Theme.micro, design: .monospaced))
                    .foregroundStyle(Theme.textMuted)
                    .textSelection(.enabled)
                    .padding(.top, 4)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .card(fill: hovering ? Theme.fill : .clear)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
        .onTapGesture { expanded.toggle() }
    }
}
