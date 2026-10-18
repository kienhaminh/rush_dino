import RushDinoCore
import SwiftUI

/// Studios: the installed apps, or the open one running in its sandboxed frame.
struct StudiosView: View {
    @Bindable var store: AppStore
    private var model: Studios { store.studios }

    var body: some View {
        if model.openID != nil {
            StudioDetailView(store: store)
        } else {
            list
        }
    }

    private var list: some View {
        PageScaffold(store: store, symbol: Destination.studios.symbol, title: Destination.studios.title) {
            Group {
                if model.list.isEmpty {
                    if model.loaded || store.api == nil { empty } else { ProgressView().controlSize(.small) }
                } else {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 14) {
                            Text("Apps \(Mascot.name) builds for your work, running in a sandbox.")
                                .font(.system(size: Theme.secondary))
                                .foregroundStyle(Theme.textMuted)
                            if let error = model.listError { StudioNotice(text: error) }
                            LazyVGrid(columns: [GridItem(.adaptive(minimum: 250), spacing: 12)], spacing: 12) {
                                ForEach(model.list) { studio in
                                    StudioCard(studio: studio) { open(studio.id) }
                                }
                            }
                        }
                        .padding(.horizontal, 28)
                        .padding(.top, 4)
                        .padding(.bottom, 90)
                    }
                    .scrollIndicators(.never)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .task {
            guard let api = store.api else { return }
            await model.loadList(api: api)
        }
    }

    private var empty: some View {
        LabEmptyState(
            symbol: Destination.studios.symbol, title: "No studios yet",
            message: model.listError ?? "Ask \(Mascot.name) to build one in chat, such as a music studio or a video-editing studio."
        ) {
            Button { store.revealMainChat() } label: { Text("Open chat") }
                .buttonStyle(.secondary)
        }
    }

    private func open(_ id: String) {
        guard let api = store.api else { return }
        Task { await model.open(id, api: api) }
    }
}

private struct StudioCard: View {
    let studio: StudioSummary
    let open: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: open) {
            VStack(alignment: .leading, spacing: 10) {
                Text(studio.name)
                    .font(.system(size: 14, weight: .semibold))
                    .lineLimit(1)
                Text(studio.description?.isEmpty == false ? studio.description! : "A studio built with \(Mascot.name).")
                    .font(.system(size: Theme.secondary))
                    .lineSpacing(3)
                    .foregroundStyle(Theme.textMuted)
                    .lineLimit(2, reservesSpace: true)
                    .multilineTextAlignment(.leading)
                HStack(spacing: 8) {
                    Text(studio.activeRevision.map { "Revision \($0)" } ?? "No ready revision")
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.textSubtle)
                    if studio.awaitingApproval { TagLabel(text: "Awaiting approval", tone: .attention) }
                }
            }
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .background(Theme.surface, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
            .overlay {
                RoundedRectangle(cornerRadius: Theme.Radius.lg).strokeBorder(hovering ? Theme.borderStrong : Theme.border)
            }
            .contentShape(RoundedRectangle(cornerRadius: Theme.Radius.lg))
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityLabel(studio.awaitingApproval ? "\(studio.name), awaiting approval" : studio.name)
    }
}

/// The open Studio: header, pending approval, the frame and its revisions.
struct StudioDetailView: View {
    @Bindable var store: AppStore
    private var model: Studios { store.studios }

    var body: some View {
        PageScaffold(
            store: store, symbol: Destination.studios.symbol, title: Destination.studios.title,
            subtitle: model.detail?.name, subtitleIsName: true
        ) {
            if let studio = model.detail {
                content(studio)
            } else if let error = model.detailError {
                LabEmptyState(symbol: Destination.studios.symbol, title: "Studio unavailable", message: error) {
                    Button("All studios") { model.close() }.buttonStyle(.secondary)
                }
            } else {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: model.openID) {
            // Agents publish revisions on their own; like the web page, poll so they appear and reload the frame.
            while !Task.isCancelled {
                if let api = store.api { await model.loadDetail(api: api) }
                try? await Task.sleep(for: .seconds(4))
            }
        }
        .confirmationDialog(
            "Delete \(model.detail?.name ?? "this studio")?",
            isPresented: Binding(get: { model.confirmingDelete }, set: { model.confirmingDelete = $0 }),
            titleVisibility: .visible
        ) {
            Button("Delete Studio", role: .destructive) {
                guard let api = store.api else { return }
                Task { await model.delete(api: api) }
            }
        } message: {
            Text("This removes every revision and its files. This can't be undone.")
        }
    }

    private func content(_ studio: StudioDetail) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            bar(studio)
            if let error = model.actionError ?? model.detailError { StudioNotice(text: error) }
            if let pending = studio.pendingRevision {
                StudioApprovalBanner(studio: studio, revision: pending, busy: model.busy) { approve in
                    guard let api = store.api else { return }
                    Task { await model.decide(pending, approve: approve, api: api) }
                }
            }
            HStack(alignment: .top, spacing: 12) {
                frame(studio)
                StudioRevisionList(studio: studio, busy: model.busy) { revision in
                    guard let api = store.api else { return }
                    Task { await model.activate(revision, api: api) }
                }
                .frame(width: 260)
            }
            .frame(maxHeight: .infinity)
        }
        .padding(.horizontal, 20)
        .padding(.top, 4)
        .padding(.bottom, 16)
    }

    private func bar(_ studio: StudioDetail) -> some View {
        HStack(spacing: 10) {
            Button { model.close() } label: {
                Image(systemName: "chevron.left").font(.system(size: 12, weight: .medium)).frame(width: 24, height: 24)
            }
            .buttonStyle(.icon)
            .hoverHint("All studios")
            .accessibilityLabel("All studios")
            VStack(alignment: .leading, spacing: 1) {
                Text(studio.name).font(.system(size: 15, weight: .semibold)).lineLimit(1)
                Text([studio.activeRevision.map { "Revision \($0)" } ?? "No ready revision", studio.description]
                    .compactMap { $0?.isEmpty == false ? $0 : nil }.joined(separator: " · "))
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
                    .lineLimit(1)
            }
            Spacer(minLength: 8)
            Button("Delete") { model.confirmingDelete = true }
                .buttonStyle(.ghost)
                .disabled(model.busy)
        }
    }

    @ViewBuilder private func frame(_ studio: StudioDetail) -> some View {
        let shape = RoundedRectangle(cornerRadius: Theme.Radius.lg)
        Group {
            if let notice = model.frameNotice {
                StudioFramePlaceholder(text: notice)
            } else if let api = store.api, let entry = model.entryAddress {
                StudioFrame(api: api, entry: entry) { model.frameNotice = $0 }
                    .id(entry.url)
                    .accessibilityLabel(studio.name)
            } else {
                StudioFramePlaceholder(text: "This studio has no revision you can open yet.")
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Theme.surface, in: shape)
        .clipShape(shape)
        .overlay { shape.strokeBorder(Theme.border) }
    }
}

private struct StudioFramePlaceholder: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: Theme.secondary))
            .foregroundStyle(Theme.textMuted)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

private struct StudioNotice: View {
    let text: String

    var body: some View {
        Label(text, systemImage: "exclamationmark.triangle")
            .font(.system(size: 12.5))
            .foregroundStyle(Theme.danger)
    }
}

/// Asks the operator to widen what the Studio may reach.
struct StudioApprovalBanner: View {
    let studio: StudioDetail
    let revision: StudioRevision
    let busy: Bool
    let decide: (Bool) -> Void

    private var author: String {
        revision.author.hasPrefix("agent:") ? "Agent \(revision.author.dropFirst("agent:".count))" : revision.author
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Revision \(revision.revision) needs your approval")
                .font(.system(size: 13, weight: .semibold))
            Text("\(author) asks this studio to reach:")
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.textMuted)
            VStack(alignment: .leading, spacing: 3) {
                ForEach(revision.requestedDomains(beyond: studio.approvedPermissions), id: \.self) { domain in
                    Text("https://\(domain)").font(.system(size: 12, design: .monospaced))
                }
            }
            Text("The studio keeps running revision \(studio.activeRevision.map(String.init) ?? "none") until you decide.")
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.textMuted)
            HStack(spacing: 8) {
                Button("Approve") { decide(true) }.buttonStyle(.primary)
                Button("Reject") { decide(false) }.buttonStyle(.secondary)
            }
            .disabled(busy)
            .padding(.top, 2)
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.attentionSurface, in: RoundedRectangle(cornerRadius: Theme.Radius.lg))
        .overlay { RoundedRectangle(cornerRadius: Theme.Radius.lg).strokeBorder(Theme.attentionFill.opacity(0.35)) }
        .accessibilityElement(children: .contain)
    }
}

/// Every listed revision; any ready one that is not running can be switched to.
struct StudioRevisionList: View {
    let studio: StudioDetail
    let busy: Bool
    let activate: (StudioRevision) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Revisions")
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(Theme.textMuted)
                .accessibilityAddTraits(.isHeader)
                .padding(.bottom, 8)
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(studio.revisions) { revision in
                        row(revision)
                        if revision.id != studio.revisions.last?.id { Rectangle().fill(Theme.border).frame(height: 1) }
                    }
                }
            }
            .scrollIndicators(.never)
        }
        .frame(maxHeight: .infinity, alignment: .top)
    }

    private func row(_ revision: StudioRevision) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text("Revision \(revision.revision)").font(.system(size: 13, weight: .semibold))
                Spacer()
                if revision.active {
                    TagLabel(text: "Active", tone: .live)
                } else {
                    TagLabel(text: revision.status.title, tone: revision.status == .awaitingApproval ? .attention : .neutral)
                }
            }
            Text("\(revision.author) · \(revision.fileCount) files · \(created(revision))")
                .font(.system(size: 11.5))
                .foregroundStyle(Theme.textSubtle)
            if !revision.permissions.network.isEmpty {
                Text("Network: \(revision.permissions.network.joined(separator: ", "))")
                    .font(.system(size: 11.5))
                    .foregroundStyle(Theme.textSubtle)
            }
            if revision.canActivate {
                Button("Use this revision") { activate(revision) }
                    .buttonStyle(.secondary)
                    .controlSize(.small)
                    .disabled(busy)
                    .padding(.top, 2)
            }
        }
        .padding(.vertical, 10)
    }

    private func created(_ revision: StudioRevision) -> String {
        ServerDate.parse(revision.createdAt)?.formatted(date: .abbreviated, time: .shortened) ?? revision.createdAt
    }
}
