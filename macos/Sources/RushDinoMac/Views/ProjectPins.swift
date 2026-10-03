import AppKit
import RushDinoCore
import SwiftUI

/// Library files every conversation of the Project loads, within a token cap.
@MainActor
struct ProjectPinsSection: View {
    @Bindable var store: AppStore
    let projectID: String

    @State private var error: String?

    private var pins: PinnedDocuments? { store.projectPins[projectID] }

    private static func count(_ value: Int) -> String {
        value.formatted(.number.locale(Locale(identifier: "en_US")))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            PageSectionHeader(
                "Pinned",
                note: pins.map { "~\(Self.count($0.estimatedTokens)) of \(Self.count($0.capTokens)) tokens" }
            ) {
                Button { choose() } label: { Image(systemName: "pin").font(.system(size: 12)) }
                    .buttonStyle(.icon)
                    .controlSize(.small)
                    .hoverHint("Pin a Library file")
            }
            if let pins, pins.capTokens > 0 {
                UsageTrack(fraction: Double(pins.estimatedTokens) / Double(pins.capTokens), tone: Theme.accent)
            }
            if let error {
                Text(error).font(.system(size: 12)).foregroundStyle(Theme.danger)
            }
            if let items = pins?.items, !items.isEmpty {
                VStack(spacing: 0) {
                    ForEach(items, id: \.self) { path in
                        HStack(spacing: 8) {
                            Image(systemName: "pin").font(.system(size: 11)).foregroundStyle(Theme.icon)
                            Text(path)
                                .font(.system(size: 12, design: .monospaced))
                                .foregroundStyle(Theme.textMuted)
                                .lineLimit(1)
                                .truncationMode(.middle)
                            Spacer(minLength: 8)
                            Button { unpin(path) } label: {
                                Image(systemName: "xmark").font(.system(size: 10))
                            }
                            .buttonStyle(.icon)
                            .controlSize(.mini)
                            .hoverHint("Unpin")
                        }
                        .padding(.vertical, 2)
                    }
                }
            } else {
                Text("The Glossary and approved Specs are pinned automatically. Pin other Library files here.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .task(id: projectID) { await load() }
    }

    private func load() async {
        do {
            try await store.refreshProjectPins(projectID)
            error = nil
        } catch {
            self.error = "Failed to load pins: \(error.localizedDescription)"
        }
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.prompt = "Pin"
        panel.message = "Choose a text file in this Project's Library"
        guard panel.runModal() == .OK, let url = panel.url, let api = store.api else { return }
        Task {
            do {
                try await api.pin(projectID: projectID, path: url.path)
            } catch {
                self.error = "Pin refused: \(error.localizedDescription)"
            }
            await load()
        }
    }

    private func unpin(_ path: String) {
        guard let api = store.api else { return }
        Task {
            do {
                try await api.unpin(projectID: projectID, path: path)
            } catch {
                self.error = "Unpin failed: \(error.localizedDescription)"
            }
            await load()
        }
    }
}
