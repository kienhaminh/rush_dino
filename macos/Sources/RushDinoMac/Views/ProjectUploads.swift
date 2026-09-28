import AppKit
import RushDinoCore
import SwiftUI

/// Files of other formats in the Project's Library, searchable by their extracted text.
@MainActor
struct ProjectUploadsSection: View {
    @Bindable var store: AppStore
    let projectID: String

    @State private var uploads: [LibraryUpload] = []
    @State private var error: String?
    @State private var uploading = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                SectionTitle(text: "Uploads", count: uploads.isEmpty ? nil : uploads.count)
                Spacer()
                if uploading { ProgressView().controlSize(.mini) }
                Button { choose() } label: { Image(systemName: "square.and.arrow.up") }
                    .buttonStyle(.icon)
                    .disabled(uploading)
                    .hoverHint("Upload a PDF, Word, OpenDocument, RTF or HTML file")
            }
            if let error {
                Text(error)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
            }
            if uploads.isEmpty {
                Text("Uploaded documents are searchable by agents through their extracted text.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(uploads.enumerated()), id: \.element.id) { index, upload in
                        if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                        HStack(spacing: 10) {
                            Image(systemName: "doc.richtext")
                                .font(.system(size: Theme.micro))
                                .foregroundStyle(Theme.textMuted)
                            Text(upload.name)
                                .font(.system(size: Theme.secondary))
                                .foregroundStyle(Theme.text)
                                .lineLimit(1)
                                .truncationMode(.middle)
                            Spacer(minLength: 8)
                            Meta(text: ByteCountFormatter.string(fromByteCount: Int64(upload.bytes), countStyle: .file))
                                .hoverHint("\(upload.textBytes) bytes of extracted text")
                        }
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                    }
                }
                .card(fill: Theme.surface)
            }
        }
        .task(id: projectID) { await load() }
    }

    private func load() async {
        guard let api = store.api else { return }
        do {
            uploads = try await api.getUploads(projectID: projectID)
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
