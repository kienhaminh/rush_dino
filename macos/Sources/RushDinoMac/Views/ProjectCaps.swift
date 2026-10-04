import RushDinoCore
import SwiftUI

/// Today's spend against this Project's effective caps, with its override.
struct ProjectCapsSection: View {
    @Bindable var store: AppStore
    let project: ProjectSummary
    @State private var editing = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            PageSectionHeader("Daily cap") {
                Button("Edit") { editing = true }
                    .buttonStyle(.ghost)
                    .controlSize(.small)
                    .hoverHint("Edit daily cap")
            }
            if let entry = store.limitsToday?.project(project.id) {
                usage("Cost", used: SpendFormat.usd(entry.usedUsd), cap: entry.capUsd.map(SpendFormat.usd),
                      fraction: entry.capUsd.map { $0 > 0 ? entry.usedUsd / $0 : 1 }, exceeded: entry.usdExceeded)
            } else {
                Text("Spend not loaded yet.").font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
            }
            Text(overrideLine).font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
        }
        .sheet(isPresented: $editing) {
            ProjectCapsSheet(store: store, project: project, isPresented: $editing)
        }
    }

    private func usage(_ label: String, used: String, cap: String?, fraction: Double?, exceeded: Bool) -> some View {
        VStack(spacing: 6) {
            HStack {
                Text(label).foregroundStyle(Theme.textMuted)
                Spacer()
                HStack(spacing: 4) {
                    Text(used).fontWeight(.medium)
                    if let cap { Text("/ \(cap)").foregroundStyle(Theme.textSubtle) }
                }
                .monospacedDigit()
            }
            .font(.system(size: 12))
            if let fraction { UsageTrack(fraction: fraction, tone: exceeded ? Theme.danger : Theme.textMuted) }
        }
    }

    private var overrideLine: String {
        "Override: \(project.dailyUsdCap.map(SpendFormat.usd) ?? "default")"
    }
}

private struct ProjectCapsSheet: View {
    @Bindable var store: AppStore
    let project: ProjectSummary
    @Binding var isPresented: Bool
    @State private var usd: String

    init(store: AppStore, project: ProjectSummary, isPresented: Binding<Bool>) {
        self.store = store
        self.project = project
        _isPresented = isPresented
        _usd = State(initialValue: project.dailyUsdCap.map { String($0) } ?? "")
    }

    /// `.some(nil)` for an empty field (use the default), nil for invalid input.
    private var parsedUsd: Double?? {
        let trimmed = usd.trimmingCharacters(in: .whitespaces)
        if trimmed.isEmpty { return .some(nil) }
        guard let cap = Double(trimmed), cap.isFinite, cap >= 0 else { return nil }
        return .some(cap)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Daily cap for \(project.name)").font(.system(size: Theme.headline, weight: .semibold))
            Text("Leave the field empty to use the default from [limits]. The cap counts API-key calls to priced models and resets at local midnight.")
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
            Form {
                TextField("USD per day", text: $usd, prompt: Text("default"))
            }
            if parsedUsd == nil {
                Text("Enter a non-negative number, or leave the field empty.")
                    .font(.system(size: Theme.micro))
                    .foregroundStyle(Theme.danger)
            }
            HStack {
                Spacer()
                Button("Cancel") { isPresented = false }
                    .keyboardShortcut(.cancelAction)
                Button("Save") {
                    guard let usdCap = parsedUsd else { return }
                    Task {
                        if await store.setProjectCaps(project.id, dailyUsdCap: usdCap) {
                            isPresented = false
                        }
                    }
                }
                .buttonStyle(.primary)
                .keyboardShortcut(.defaultAction)
                .disabled(parsedUsd == nil || store.projectCommandPending)
            }
        }
        .padding(24)
        .frame(width: 420)
    }
}
