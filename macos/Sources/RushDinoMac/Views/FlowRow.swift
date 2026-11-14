import SwiftUI

/// Left-to-right wrapping row.
struct FlowRow<Content: View>: View {
    var spacing: CGFloat = 6
    @ViewBuilder var content: Content

    var body: some View { FlowLayout(spacing: spacing) { content } }
}
