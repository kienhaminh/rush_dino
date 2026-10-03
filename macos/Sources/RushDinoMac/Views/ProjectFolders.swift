import AppKit
import RushDinoCore
import SwiftUI

/// The directories a Project works in.
@MainActor
struct ProjectFoldersSection: View {
    @Bindable var store: AppStore
    let project: ProjectSummary

    private var folders: [ProjectFolder] {
        store.projectDetail?.folders ?? project.folders ?? []
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            PageSectionHeader("Folders", count: folders.isEmpty ? nil : folders.count) {
                Button { addFolderWithPicker() } label: { Image(systemName: "plus").font(.system(size: 12)) }
                    .buttonStyle(.icon)
                    .controlSize(.small)
                    .hoverHint("Add folder")
            }
            if folders.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    Text("No folders yet. Add the directories this project works in.")
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.textSubtle)
                        .fixedSize(horizontal: false, vertical: true)
                    Button("Add Folder…") { addFolderWithPicker() }
                        .controlSize(.small)
                }
            } else {
                VStack(spacing: 0) {
                    ForEach(folders) { folder in
                        FolderRow(folder: folder) {
                            Task { await store.removeProjectFolder(projectID: project.id, folderID: folder.id) }
                        }
                    }
                }
            }
        }
    }

    private func addFolderWithPicker() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = true
        panel.canCreateDirectories = true
        panel.prompt = "Add to Project"
        panel.message = "Choose folder(s) to add to \(project.name)"
        guard panel.runModal() == .OK else { return }
        for url in panel.urls {
            Task { await store.addProjectFolder(projectID: project.id, path: url.path) }
        }
    }
}

private struct FolderRow: View {
    let folder: ProjectFolder
    let remove: () -> Void
    @State private var hovering = false

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "folder")
                .font(.system(size: 14))
                .foregroundStyle(Theme.icon)
                .frame(width: 16)
            VStack(alignment: .leading, spacing: 1) {
                Text(folder.name)
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .lineLimit(1)
                Text(NSString(string: folder.path).abbreviatingWithTildeInPath)
                    .font(.system(size: 11.5, design: .monospaced))
                    .foregroundStyle(Theme.textSubtle)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            Spacer(minLength: 8)
            HStack(spacing: 8) {
                action("arrow.up.forward.square", help: "Reveal in Finder") {
                    NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: folder.path)
                }
                action("doc.on.doc", help: "Copy path") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(folder.path, forType: .string)
                }
                action("xmark", help: "Remove from project", perform: remove)
            }
            .opacity(hovering ? 1 : 0)
        }
        .padding(.vertical, 6)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
    }

    private func action(_ symbol: String, help: String, perform: @escaping () -> Void) -> some View {
        Button(action: perform) {
            Image(systemName: symbol)
                .font(.system(size: 11))
                .foregroundStyle(Theme.textSubtle)
        }
        .buttonStyle(.plain)
        .hoverHint(help)
    }
}
