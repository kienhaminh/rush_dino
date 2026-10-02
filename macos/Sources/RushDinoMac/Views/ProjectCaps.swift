import RushDinoCore
import SwiftUI

/// Today's spend against this Project's effective caps, with its override.
struct ProjectCapsSection: View {
    @Bindable var store: AppStore
    let project: ProjectSummary
    @State private var editing = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                SectionTitle(text: "Daily caps")
                Spacer()
                Button { editing = true } label: { AppIcon(.pen, size: 16) }
                    .buttonStyle(.icon)
                    .hoverHint("Edit daily caps")
                    .accessibilityLabel("Edit daily caps")
            }
            VStack(alignment: .leading, spacing: 6) {
                if let entry = store.limitsToday?.project(project.id) {
                    CapRow(entry: entry)
                } else {
                    Meta(text: "Spend not loaded yet.")
                }
                Meta(text: overrideLine)
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .card(fill: Theme.surface)
        }
        .sheet(isPresented: $editing) {
            ProjectCapsSheet(store: store, project: project, isPresented: $editing)
        }
    }

    private var overrideLine: String {
        let usd = project.dailyUsdCap.map(SpendFormat.usd) ?? "default"
        let tokens = project.dailyTokensCap.map(SpendFormat.tokens) ?? "default"
        return "Override: \(usd) · \(tokens) tokens"
    }
}

private struct ProjectCapsSheet: View {
    @Bindable var store: AppStore
    let project: ProjectSummary
    @Binding var isPresented: Bool
    @State private var usd: String
    @State private var tokens: String

    init(store: AppStore, project: ProjectSummary, isPresented: Binding<Bool>) {
        self.store = store
        self.project = project
        _isPresented = isPresented
        _usd = State(initialValue: project.dailyUsdCap.map { String($0) } ?? "")
        _tokens = State(initialValue: project.dailyTokensCap.map { String($0) } ?? "")
    }

    private var parsedUsd: Double?? {
        guard let value = Self.parse(usd, Double.init) else { return nil }
        guard let cap = value else { return .some(nil) }
        return cap.isFinite && cap >= 0 ? .some(cap) : nil
    }

    private var parsedTokens: Int?? {
        guard let value = Self.parse(tokens, Int.init) else { return nil }
        guard let cap = value else { return .some(nil) }
        return cap >= 0 ? .some(cap) : nil
    }

    /// `.some(nil)` for an empty field (use the default), nil for invalid input.
    private static func parse<T>(_ text: String, _ convert: (String) -> T?) -> T?? {
        let trimmed = text.trimmingCharacters(in: .whitespaces)
        if trimmed.isEmpty { return .some(nil) }
        return convert(trimmed).map { .some($0) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Daily caps for \(project.name)").font(.system(size: Theme.headline, weight: .semibold))
            Text("Leave a field empty to use the default from [limits]. Caps reset at local midnight.")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
            Form {
                TextField("USD per day", text: $usd, prompt: Text("default"))
                TextField("Tokens per day", text: $tokens, prompt: Text("default"))
            }
            if parsedUsd == nil || parsedTokens == nil {
                Text("Enter a non-negative number, or leave the field empty.")
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.danger)
            }
            HStack {
                Spacer()
                Button("Cancel") { isPresented = false }
                    .keyboardShortcut(.cancelAction)
                Button("Save") {
                    guard let usdCap = parsedUsd, let tokenCap = parsedTokens else { return }
                    Task {
                        if await store.setProjectCaps(project.id, dailyUsdCap: usdCap, dailyTokensCap: tokenCap) {
                            isPresented = false
                        }
                    }
                }
                .buttonStyle(.primary)
                .keyboardShortcut(.defaultAction)
                .disabled(parsedUsd == nil || parsedTokens == nil || store.projectCommandPending)
            }
        }
        .padding(24)
        .frame(width: 420)
    }
}
