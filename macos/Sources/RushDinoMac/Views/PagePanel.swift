import SwiftUI

struct PagePanel<Header: View, Content: View>: View {
    var alignment: HorizontalAlignment = .center
    var spacing: CGFloat = 0
    var bottomInset: CGFloat = 0
    @ViewBuilder let header: Header
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: alignment, spacing: spacing) {
            header
            GeometryReader { geometry in
                VStack(spacing: 0) { content }
                    .environment(\.workspaceContentWidth, geometry.size.width)
                    .frame(width: geometry.size.width, height: geometry.size.height, alignment: .topLeading)
                    .contentShape(Rectangle())
                    .clipped()
            }
            .padding(.bottom, bottomInset)
        }
    }
}
