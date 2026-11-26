import SwiftUI

/// An agent's display-name initial, falling back to its ID.
struct AgentAvatar: View {
    let id: String
    var name: String? = nil
    var size: CGFloat = 44

    private var initial: String {
        let displayName = name?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let label = displayName.isEmpty ? id.trimmingCharacters(in: .whitespacesAndNewlines) : displayName
        return label.first.map { String($0).uppercased() } ?? "?"
    }

    var body: some View {
        Text(initial)
            .font(.ui(size * 0.42, .medium))
            .foregroundStyle(Theme.accentText)
            .frame(width: size, height: size)
            .background(Theme.accentSurface, in: Circle())
            .accessibilityHidden(true)
    }
}
