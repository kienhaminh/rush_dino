import AppKit
import RushDinoCore
import SwiftUI

/// Files of other formats in the Project's Library, searchable by their extracted text.
@MainActor
struct ProjectUploadsSection: View {
    @Bindable var store: AppStore
    let projectID: String
    var query = ""

    @State private var error: String?
    @State private var uploading = false

    private var all: [LibraryUpload] { store.projectUploads[projectID] ?? [] }

    private var uploads: [LibraryUpload] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return needle.isEmpty ? all : all.filter { $0.name.localizedCaseInsensitiveContains(needle) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            PageSectionHeader("Uploads", count: all.isEmpty ? nil : all.count) {
                if uploading { ProgressView().controlSize(.mini) }
                Button { choose() } label: { Image(systemName: "square.and.arrow.up").font(.system(size: 12)) }
                    .buttonStyle(.icon)
                    .controlSize(.small)
                    .disabled(uploading)
                    .hoverHint("Upload a PDF, Word, OpenDocument, RTF or HTML file")
            }
            if let error {
                Text(error).font(.system(size: 12)).foregroundStyle(Theme.danger)
            }
            if uploads.isEmpty {
                Text("Uploaded documents are searchable by agents through their extracted text.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
            } else {
                VStack(spacing: 0) {
                    ForEach(uploads) { upload in
                        HoverRow {
                            HStack(spacing: 10) {
                                Image(systemName: "doc.richtext").font(.system(size: 13)).foregroundStyle(Theme.icon).frame(width: 16)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(upload.name)
                                        .font(.system(size: 13.5, weight: .medium))
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                    Text("Upload · \(ByteCountFormatter.string(fromByteCount: Int64(upload.bytes), countStyle: .file))")
                                        .font(.system(size: 11.5))
                                        .foregroundStyle(Theme.textSubtle)
                                }
                                Spacer(minLength: 8)
                                Text(Stamp.relative(upload.uploadedAt))
                                    .font(.system(size: 11.5))
                                    .foregroundStyle(Theme.textSubtle)
                            }
                        }
                        .hoverHint("\(upload.textBytes) bytes of extracted text")
                    }
                }
            }
        }
        .task(id: projectID) { await load() }
    }

    private func load() async {
        do {
            try await store.refreshProjectUploads(projectID)
        } catch {
            self.error = "Failed to load uploads: \(error.localizedDescription)"
        }
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = false
        panel.allowsMultipleSelection = true
        panel.allowedContentTypes = LibraryUploadText.contentTypes
        panel.prompt = "Upload"
        panel.message = "Choose documents to add to this Project's Library"
        guard panel.runModal() == .OK, let api = store.api else { return }
        let urls = panel.urls
        uploading = true
        error = nil
        Task {
            defer { uploading = false }
            var failures: [String] = []
            for url in urls {
                do {
                    let text = try await LibraryUploadText.extract(from: url)
                    try await api.upload(projectID: projectID, path: url.path, text: text)
                } catch {
                    failures.append("\(url.lastPathComponent): \(error.localizedDescription)")
                }
            }
            if !failures.isEmpty { self.error = "Upload refused: " + failures.joined(separator: "; ") }
            await load()
        }
    }
}
