import SwiftUI

/// The Learning page has nothing to show until Dreaming records changes (ADR 0035).
struct LearningView: View {
    var body: some View {
        LabEmptyState(
            symbol: "sparkles",
            title: "Nothing learned yet",
            message: "Changes RushDino makes to its memory and guidance will appear here."
        )
        .background(Theme.canvas)
    }
}
