import AppKit
import RushDinoCore
import SwiftUI

/// Library files every conversation of the Project loads, within a token cap.
@MainActor
struct ProjectPinsSection: View {
    @Bindable var store: AppStore
    let projectID: String

    @State private var pins: PinnedDocuments?
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                SectionTitle(text: "Pinned")
                if let pins { Meta(text: "~\(pins.estimatedTokens) of \(pins.capTokens) tokens") }
                Spacer()
                Button { choose() } label: { AppIcon(.pin, size: 16) }
                    .buttonStyle(.icon)
                    .hoverHint("Pin a Library file")
                    .accessibilityLabel("Pin a Library file")
            }
            if let error {
                Text(error)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
            }
            if let items = pins?.items, !items.isEmpty {
                VStack(spacing: 0) {
                    ForEach(Array(items.enumerated()), id: \.element) { index, path in
                        if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                        HStack(spacing: 10) {
                            AppIcon(.pin, size: 12)
                                .foregroundStyle(Theme.accentText)
                            Text(path)
                                .font(.system(size: Theme.micro, design: .monospaced))
                                .foregroundStyle(Theme.text)
                                .lineLimit(1)
                                .truncationMode(.middle)
                            Spacer(minLength: 8)
                            Button { unpin(path) } label: {
                                AppIcon(.x, size: 12)
                            }
                            .buttonStyle(.icon)
                            .controlSize(.mini)
                            .accessibilityLabel("Unpin \(path)")
                            .hoverHint("Unpin")
                        }
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                    }
                }
                .card(fill: Theme.surface)
            } else {
                Text("The Glossary and approved Specs are pinned automatically. Pin other Library files here.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
            }
        }
        .task(id: projectID) { await load() }
    }

    private func load() async {
        guard let api = store.api else { return }
        do {
            pins = try await api.getPins(projectID: projectID)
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
