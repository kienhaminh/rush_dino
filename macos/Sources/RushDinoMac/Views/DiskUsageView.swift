import AppKit
import RushDinoCore
import SwiftUI

/// Whole-disk usage from the last scan: a breadcrumb over the current folder
/// and its children largest first. Folders open on click; items can be
/// revealed, handed to the agent, or moved to the Trash.
struct DiskUsageView: View {
    @Bindable var store: AppStore
    @State private var pendingTrash: String?
    @Environment(\.workspaceContentWidth) private var contentWidth

    private var home: String { FileManager.default.homeDirectoryForCurrentUser.path }
    private var compact: Bool { contentWidth < 620 }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let error = store.diskUsageError {
                Meta(text: error).foregroundStyle(Theme.danger)
            }
            scanBar
            if let listing = store.diskUsage, listing.scan.finishedAt != nil {
                breadcrumb(listing)
                summary(listing)
                VStack(spacing: 0) {
                    HStack(spacing: 10) {
                        Text("Item")
                            .frame(maxWidth: .infinity, alignment: .leading)
                        if !compact {
                            Text("Relative size").frame(width: 120, alignment: .leading)
                        }
                        Text("Size").frame(width: 80, alignment: .trailing)
                        Color.clear.frame(width: compact ? 0 : 92, height: 1)
                    }
                    .font(.system(size: Theme.micro, weight: .medium))
                    .foregroundStyle(Theme.textMuted)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 8)
                    Rectangle().fill(Theme.border).frame(height: 1)

                    ForEach(Array(visibleChildren(listing).enumerated()), id: \.element.id) { index, entry in
                        if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                        DiskUsageRow(
                            entry: entry,
                            total: listing.sizeBytes,
                            path: child(listing, entry),
                            canTrash: entry.kind != "group"
                                && DiskTrashPolicy.refusal(path: child(listing, entry), home: home) == nil,
                            open: { store.openDiskFolder(child(listing, entry)) },
                            ask: { store.askInMainChat(AppStore.folderReviewPrompt(child(listing, entry))) },
                            trash: { pendingTrash = child(listing, entry) }
                        )
                    }
                }
                .card(fill: Theme.surface)
            }
        }
        .task { await store.loadDiskUsage(path: store.diskUsage?.path) }
        .confirmationDialog(
            "Move \((pendingTrash as NSString?)?.lastPathComponent ?? "this item") to the Trash?",
            isPresented: Binding(get: { pendingTrash != nil }, set: { if !$0 { pendingTrash = nil } }),
            titleVisibility: .visible,
            presenting: pendingTrash
        ) { path in
            Button("Move to Trash", role: .destructive) { store.trashDiskItem(path) }
        } message: { path in
            Text("\(path) goes to the Trash. The space is freed once the Trash is emptied.")
        }
    }

    @ViewBuilder private var scanBar: some View {
        let scan = store.diskUsage?.scan
        HStack(spacing: 10) {
            if scan?.scanning == true, let scan {
                ProgressView().controlSize(.small)
                Meta(text: "Scanning… \(scan.entries.formatted()) items · \(Bytes.format(scan.bytes))")
            } else if let finished = scan?.finishedAt {
                Meta(text: "Scanned \(finished.prefix(19).replacingOccurrences(of: "T", with: " ")) UTC · \(scan?.entries.formatted() ?? "0") items")
            } else {
                Text("Scan the whole disk to see which folders use the most space. macOS may ask for access to some folders; grant RushDino Full Disk Access for a complete picture.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer()
            Button(scan?.finishedAt == nil ? "Scan Disk" : "Rescan") {
                Task { await store.startDiskScan() }
            }
            .disabled(scan?.scanning == true)
        }
    }

    private func breadcrumb(_ listing: DiskUsageListing) -> some View {
        let root = listing.scan.root
        let relative = listing.path.hasPrefix(root) ? String(listing.path.dropFirst(root.count)) : ""
        let names = relative.split(separator: "/").map(String.init)
        return HStack(spacing: 4) {
            crumb("Disk", path: root, current: names.isEmpty)
            ForEach(Array(names.enumerated()), id: \.offset) { index, name in
                AppIcon(.chevR, size: 9).foregroundStyle(Theme.textMuted)
                crumb(name, path: join(root, names[...index].joined(separator: "/")), current: index == names.count - 1)
            }
        }
    }

    private func crumb(_ title: String, path: String, current: Bool) -> some View {
        Button(title) { store.openDiskFolder(path) }
            .buttonStyle(.plain)
            .font(.system(size: Theme.secondary, weight: current ? .semibold : .regular))
            .foregroundStyle(current ? Theme.text : Theme.textMuted)
            .disabled(current)
    }

    private func summary(_ listing: DiskUsageListing) -> some View {
        var parts = ["\(Bytes.format(listing.sizeBytes)) in \(listing.items.formatted()) items"]
        if let unaccounted = listing.unaccountedBytes, unaccounted > 0 {
            parts.append("\(Bytes.format(unaccounted)) not seen (system, snapshots, folders without access)")
        }
        if listing.scan.unreadable > 0 {
            parts.append("\(listing.scan.unreadable.formatted()) folders without access")
        }
        return Meta(text: parts.joined(separator: " · "))
    }

    private func visibleChildren(_ listing: DiskUsageListing) -> [DiskUsageEntry] {
        listing.children.filter { !store.trashedPaths.contains(child(listing, $0)) }
    }

    private func child(_ listing: DiskUsageListing, _ entry: DiskUsageEntry) -> String {
        join(listing.path, entry.name)
    }

    private func join(_ parent: String, _ name: String) -> String {
        name.isEmpty ? parent : (parent.hasSuffix("/") ? parent + name : parent + "/" + name)
    }
}

private struct DiskUsageRow: View {
    let entry: DiskUsageEntry
    let total: Int64
    let path: String
    let canTrash: Bool
    let open: () -> Void
    let ask: () -> Void
    let trash: () -> Void
    @State private var hovering = false
    @Environment(\.workspaceContentWidth) private var contentWidth

    private var compact: Bool { contentWidth < 620 }

    private var fraction: Double { total > 0 ? Double(entry.sizeBytes) / Double(total) : 0 }

    var body: some View {
        HStack(spacing: 10) {
            if entry.isFolder {
                Button(action: open) { entrySummary }
                    .buttonStyle(.plain)
            } else {
                entrySummary
            }
            if entry.kind != "group" {
                HStack(spacing: 1) {
                    Button(action: ask) { AppIcon(.sparkle) }
                        .buttonStyle(.icon).hoverHint("Ask Agent about this item")
                        .accessibilityLabel("Ask Agent about this item")
                    Button {
                        NSWorkspace.shared.selectFile(path, inFileViewerRootedAtPath: "")
                    } label: { AppIcon(.arrowNE) }
                        .buttonStyle(.icon).hoverHint("Reveal in Finder")
                        .accessibilityLabel("Reveal in Finder")
                    Button(role: .destructive, action: trash) { AppIcon(.trash) }
                        .buttonStyle(.icon).hoverHint("Move to Trash")
                        .accessibilityLabel("Move to Trash")
                        .disabled(!canTrash)
                }
                .fixedSize()
                .opacity(hovering ? 1 : 0)
                .allowsHitTesting(hovering)
                .accessibilityHidden(!hovering)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, compact ? 9 : 5)
        .background(hovering ? Theme.fill : .clear)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
        .help(entry.kind == "group" ? "Entries under 1 MB, or beyond the 50 largest" : path)
        .contextMenu {
            if entry.kind != "group" {
                if entry.isFolder { Button("Open", action: open) }
                Button("Reveal in Finder") {
                    NSWorkspace.shared.selectFile(path, inFileViewerRootedAtPath: "")
                }
                Button("Ask Agent About This", action: ask)
                Divider()
                Button("Move to Trash…", role: .destructive, action: trash)
                    .disabled(!canTrash)
            }
        }
    }

    private var entrySummary: some View {
        HStack(spacing: 10) {
            AppIcon(entry.isFolder ? .folder : entry.kind == "group" ? .dots : .doc, size: Theme.secondary)
                .foregroundStyle(entry.isFolder ? Theme.accentText : Theme.icon)
                .frame(width: 16)
            VStack(alignment: .leading, spacing: compact ? 5 : 0) {
                Text(entry.kind == "group" ? "\(entry.items.formatted()) smaller items" : entry.name)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(entry.kind == "group" ? Theme.textMuted : Theme.text)
                    .lineLimit(1)
                    .truncationMode(.middle)
                if compact {
                    Meter(value: fraction, tone: fraction > 0.25 ? .attention : .success)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
            if !compact {
                Meter(value: fraction, tone: fraction > 0.25 ? .attention : .success)
                    .frame(width: 120)
            }
            Text(Bytes.format(entry.sizeBytes))
                .font(.system(size: Theme.secondary, design: .monospaced))
                .foregroundStyle(Theme.textMuted)
                .frame(width: 80, alignment: .trailing)
            AppIcon(.chevR, size: 9)
                .foregroundStyle(Theme.icon)
                .opacity(entry.isFolder && !compact ? 1 : 0)
                .frame(width: compact ? 0 : 12)
        }
        .contentShape(Rectangle())
    }

}
