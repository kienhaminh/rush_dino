import AppKit
import RushDinoCore
import SwiftUI

/// Whole-disk usage from the last scan: a breadcrumb over the current folder
/// and its children largest first. Folders open on click; items can be
/// revealed, handed to the agent, or moved to the Trash.
struct DiskUsageView: View {
    @Bindable var store: AppStore
    @State private var pendingTrash: String?

    private var home: String { FileManager.default.homeDirectoryForCurrentUser.path }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let error = store.diskUsageError {
                Text(error).font(.system(size: Theme.secondary)).foregroundStyle(Theme.danger).padding(.bottom, 8)
            }
            scanBar
            if let listing = store.diskUsage, listing.scan.finishedAt != nil {
                breadcrumb(listing)
                summary(listing)
                let children = visibleChildren(listing)
                sizeBar(children)
                RowBlock {
                    ForEach(Array(children.enumerated()), id: \.element.id) { index, entry in
                        DiskUsageRow(
                            entry: entry,
                            total: listing.sizeBytes,
                            tint: Self.tint(index),
                            path: child(listing, entry),
                            canTrash: entry.kind != "group"
                                && DiskTrashPolicy.refusal(path: child(listing, entry), home: home) == nil,
                            open: { store.openDiskFolder(child(listing, entry)) },
                            ask: {
                                Task {
                                    await store.startBackgroundAction(
                                        prompt: AppStore.folderReviewPrompt(child(listing, entry)),
                                        title: "Review \(entry.name)",
                                        kind: .diskReview
                                    )
                                }
                            },
                            trash: { pendingTrash = child(listing, entry) }
                        )
                    }
                }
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

    /// The four largest items take the series colours; the rest stay neutral.
    private static func tint(_ index: Int) -> Color {
        index < 4 ? Theme.Series.all[index] : Theme.textSubtle.opacity(0.5)
    }

    @ViewBuilder private var scanBar: some View {
        let scan = store.diskUsage?.scan
        HStack(spacing: 10) {
            if scan?.scanning == true, let scan {
                ProgressView().controlSize(.small)
                caption("Scanning… \(scan.entries.formatted()) items · \(Bytes.format(scan.bytes))")
            } else if let finished = scan?.finishedAt {
                caption("Scanned \(finished.prefix(19).replacingOccurrences(of: "T", with: " ")) UTC · \(scan?.entries.formatted() ?? "0") items")
            } else {
                Text("Scan the whole disk to see which folders use the most space. macOS may ask for access to some folders; grant RushDino Full Disk Access for a complete picture.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
            Button {
                Task { await store.startDiskScan() }
            } label: {
                Label(scan?.finishedAt == nil ? "Scan Disk" : "Rescan", systemImage: "arrow.clockwise")
            }
            .disabled(scan?.scanning == true)
        }
        .frame(minHeight: 30)
        .padding(.top, 2)
        .padding(.bottom, 18)
    }

    private func caption(_ text: String) -> some View {
        Text(text).font(.system(size: 12, design: .monospaced)).foregroundStyle(Theme.textSubtle)
    }

    private func breadcrumb(_ listing: DiskUsageListing) -> some View {
        let root = listing.scan.root
        let relative = listing.path.hasPrefix(root) ? String(listing.path.dropFirst(root.count)) : ""
        let names = relative.split(separator: "/").map(String.init)
        return HStack(spacing: 6) {
            crumb("Disk", path: root, current: names.isEmpty)
            ForEach(Array(names.enumerated()), id: \.offset) { index, name in
                Image(systemName: "chevron.right").font(.system(size: 9, weight: .semibold)).foregroundStyle(Theme.textSubtle)
                crumb(name, path: join(root, names[...index].joined(separator: "/")), current: index == names.count - 1)
            }
        }
        .frame(minHeight: 24)
    }

    @ViewBuilder
    private func crumb(_ title: String, path: String, current: Bool) -> some View {
        if current {
            Text(title)
                .font(.system(size: Theme.secondary, weight: .semibold))
                .foregroundStyle(Theme.text)
        } else {
            Button(title) { store.openDiskFolder(path) }
                .buttonStyle(.plain)
                .font(.system(size: Theme.secondary, weight: .regular))
                .foregroundStyle(Theme.textSubtle)
        }
    }

    private func summary(_ listing: DiskUsageListing) -> some View {
        var parts = ["\(Bytes.format(listing.sizeBytes)) in \(listing.items.formatted()) items"]
        if let unaccounted = listing.unaccountedBytes, unaccounted > 0 {
            parts.append("\(Bytes.format(unaccounted)) not seen (system, snapshots, folders without access)")
        }
        if listing.scan.unreadable > 0 {
            parts.append("\(listing.scan.unreadable.formatted()) folders without access")
        }
        return Text(parts.joined(separator: " · "))
            .font(.system(size: 12))
            .foregroundStyle(Theme.textSubtle)
            .padding(.top, 6)
            .padding(.bottom, 14)
    }

    /// One bar of the folder's items, each segment as wide as the item is large.
    private func sizeBar(_ children: [DiskUsageEntry]) -> some View {
        let total = Double(max(children.reduce(Int64(0)) { $0 + $1.sizeBytes }, 1))
        return GeometryReader { geometry in
            let gaps = CGFloat(max(children.count - 1, 0)) * 2
            HStack(spacing: 2) {
                ForEach(Array(children.enumerated()), id: \.element.id) { index, entry in
                    Rectangle()
                        .fill(Self.tint(index))
                        .frame(width: max((geometry.size.width - gaps) * entry.sizeBytes.asDouble / total, 2))
                        .help(entry.kind == "group" ? "\(entry.items.formatted()) smaller items" : entry.name)
                }
            }
        }
        .frame(height: 8)
        .clipShape(RoundedRectangle(cornerRadius: 4))
        .padding(.bottom, 16)
        .accessibilityHidden(true)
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

private extension Int64 {
    var asDouble: Double { Double(self) }
}

private struct DiskUsageRow: View {
    let entry: DiskUsageEntry
    let total: Int64
    let tint: Color
    let path: String
    let canTrash: Bool
    let open: () -> Void
    let ask: () -> Void
    let trash: () -> Void
    @State private var hovering = false

    private var fraction: Double { total > 0 ? Double(entry.sizeBytes) / Double(total) : 0 }
    private var isGroup: Bool { entry.kind == "group" }

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: entry.isFolder ? "folder" : isGroup ? "ellipsis" : "doc")
                .font(.system(size: 13))
                .foregroundStyle(Theme.icon)
                .frame(width: 15)
            Text(isGroup ? "\(entry.items.formatted()) smaller items" : entry.name)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(isGroup ? Theme.textSubtle : Theme.text)
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(maxWidth: .infinity, alignment: .leading)
            ZStack(alignment: .leading) {
                Capsule().fill(Theme.selection)
                Capsule().fill(tint).frame(width: max(132 * fraction, 2))
            }
            .frame(width: 132, height: 4)
            Text(Bytes.format(entry.sizeBytes))
                .font(.system(size: 12.5, design: .monospaced))
                .foregroundStyle(Theme.textMuted)
                .frame(width: 78, alignment: .trailing)
            actions
                .frame(width: 78, alignment: .trailing)
                .opacity(hovering && !isGroup ? 1 : 0)
                .allowsHitTesting(hovering && !isGroup)
            Image(systemName: "chevron.right")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(Theme.textSubtle)
                .frame(width: 14)
                .opacity(entry.isFolder ? 1 : 0)
        }
        .padding(.horizontal, 14)
        .frame(height: 38)
        .background(hovering && entry.isFolder ? Theme.hover : .clear)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
        .onTapGesture { if entry.isFolder { open() } }
        .help(isGroup ? "Entries under 1 MB, or beyond the 50 largest" : path)
        .contextMenu {
            if !isGroup {
                if entry.isFolder { Button("Open", action: open) }
                Button("Reveal in Finder", action: reveal)
                Button("Ask Agent About This", action: ask)
                Divider()
                Button("Move to Trash…", role: .destructive, action: trash)
                    .disabled(!canTrash)
            }
        }
    }

    private var actions: some View {
        HStack(spacing: 0) {
            actionButton("arrow.up.forward.square", "Reveal in Finder", reveal)
            actionButton("sparkles", "Ask Agent About This", ask)
            actionButton("trash", "Move to Trash…", trash).disabled(!canTrash)
        }
    }

    private func actionButton(_ symbol: String, _ label: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).font(.system(size: 12))
        }
        .buttonStyle(.icon)
        .controlSize(.small)
        .hoverHint(label)
        .accessibilityLabel(label)
    }

    private func reveal() {
        NSWorkspace.shared.selectFile(path, inFileViewerRootedAtPath: "")
    }
}
