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
            .font(.system(size: size * 0.4, weight: .medium))
            .foregroundStyle(Theme.textMuted)
            .frame(width: size, height: size)
            .background(Theme.fill, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
            .overlay {
                RoundedRectangle(cornerRadius: Theme.Radius.lg).strokeBorder(Theme.border)
            }
            .accessibilityHidden(true)
    }
}
