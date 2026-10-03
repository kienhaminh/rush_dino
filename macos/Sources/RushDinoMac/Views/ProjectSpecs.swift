import RushDinoCore
import SwiftUI

/// A Project's Specs as rows, revisions awaiting the operator's decision first. Opening one reviews it.
@MainActor
struct ProjectSpecsList: View {
    @Bindable var store: AppStore
    let projectID: String
    /// Specs whose path is pinned get a pin mark.
    var pinned: Set<String> = []
    var query = ""
    var onlyAwaiting = false

    @State private var error: String?
    @State private var reviewing: SpecSummary?

    private var specs: [SpecSummary] {
        store.projectSpecs[projectID] ?? []
    }

    private var shown: [SpecSummary] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return specs
            .filter { (!onlyAwaiting || $0.awaitsApproval)
                && (needle.isEmpty || $0.title.localizedCaseInsensitiveContains(needle) || $0.slug.localizedCaseInsensitiveContains(needle)) }
            .sorted { (rank($0), $0.slug) < (rank($1), $1.slug) }
    }

    private func rank(_ spec: SpecSummary) -> Int {
        spec.awaitsApproval ? 0 : spec.retired ? 2 : 1
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let error {
                Text(error)
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.danger)
                    .padding(.bottom, 6)
            }
            if specs.isEmpty {
                Text("No Specs yet. The PM drafts one when a request changes a feature or area, or generates them on request.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
                    .padding(.vertical, 6)
            }
            ForEach(shown) { spec in
                SpecRow(spec: spec, pinned: pinned.contains(spec.path)) { reviewing = spec }
            }
        }
        .task(id: projectID) {
            while !Task.isCancelled {
                await load()
                do { try await Task.sleep(nanoseconds: 5_000_000_000) } catch { return }
            }
        }
        .sheet(item: $reviewing) { spec in
            SpecReviewSheet(store: store, projectID: projectID, slug: spec.slug) {
                reviewing = nil
                Task { await load() }
            }
            .hintHost()
        }
    }

    private func load() async {
        guard let api = store.api else { return }
        do {
            let specs = try await api.getSpecs(projectID: projectID)
            guard !Task.isCancelled else { return }
            store.projectSpecs[projectID] = specs
            error = nil
        } catch {
            self.error = "Failed to load Specs: \(error.localizedDescription)"
        }
    }
}

private struct SpecRow: View {
    let spec: SpecSummary
    let pinned: Bool
    let open: () -> Void

    var body: some View {
        HoverRow(action: open) {
            HStack(spacing: 10) {
                Image(systemName: "doc.text")
                    .font(.system(size: 13))
                    .foregroundStyle(Theme.icon)
                    .frame(width: 16)
                HStack(spacing: 6) {
                    Text(spec.title)
                        .font(.system(size: 13.5, weight: .medium))
                        .foregroundStyle(spec.retired ? Theme.textMuted : Theme.text)
                        .lineLimit(1)
                    Text(spec.slug)
                        .font(.system(size: 11.5, design: .monospaced))
                        .foregroundStyle(Theme.textSubtle)
                        .lineLimit(1)
                }
                Spacer(minLength: 8)
                if spec.drift > 0 {
                    TagLabel(text: "Drift ×\(spec.drift)", tone: .danger)
                        .hoverHint("Runs failed this Spec's criteria without a new revision")
                }
                if spec.retired {
                    TagLabel(text: "Retired")
                        .hoverHint("No longer pinned or bindable; reinstate it from the Spec")
                } else if spec.awaitsApproval {
                    TagLabel(text: "Awaiting approval", tone: .attention)
                } else if spec.openState == "draft" {
                    TagLabel(text: "Draft")
                }
                if pinned {
                    Image(systemName: "pin").font(.system(size: 11)).foregroundStyle(Theme.textMuted).accessibilityLabel("Pinned")
                }
                if let current = spec.current {
                    Text("r\(current)")
                        .font(.system(size: 11.5, design: .monospaced))
                        .foregroundStyle(Theme.textSubtle)
                        .frame(minWidth: 20, alignment: .trailing)
                }
            }
        }
    }
}

/// The submitted revision against the approved one, with the operator's decision.
@MainActor
private struct SpecReviewSheet: View {
    @Bindable var store: AppStore
    let projectID: String
    let slug: String
    let close: () -> Void

    @State private var detail: SpecDetail?
    @State private var note = ""
    @State private var error: String?
    @State private var deciding = false
    @State private var changing = false

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text(detail?.title ?? slug)
                    .font(.system(size: 16, weight: .semibold))
                Spacer()
                Button(action: close) {
                    Image(systemName: "xmark")
                        .font(.system(size: 12, weight: .semibold))
                }
                .buttonStyle(.icon)
                .hoverHint("Close")
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 16)

            Rectangle().fill(Theme.border).frame(height: 1)

            if let error {
                Text(error)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
                    .padding(.horizontal, 20)
                    .padding(.top, 12)
            }

            if let detail {
                content(detail)
            } else {
                DinoLoader()
            }
        }
        .frame(width: 720, height: 620)
        .background(Theme.canvas)
        .task { await load() }
    }

    @ViewBuilder
    private func content(_ detail: SpecDetail) -> some View {
        let shown = detail.submitted ?? detail.approved ?? detail.revisions.first
        VStack(alignment: .leading, spacing: 12) {
            if !detail.drift.isEmpty {
                Text("Spec drift: " + detail.drift.map { "\($0.criterion) ×\($0.occurrences)" }.joined(separator: ", "))
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .foregroundStyle(Theme.danger)
            }
            if let shown {
                Meta(text: caption(shown, detail: detail))
                if let previous = shown.note, shown.state != "approved" {
                    Text("Last note: \(previous)")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.attention)
                }
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(lines(shown, detail: detail).enumerated()), id: \.offset) { _, line in
                            diffLine(line)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(10)
                }
                .card(fill: Theme.surface)
            }
            if let submitted = detail.submitted {
                TextField("Note (required to request changes or reject)", text: $note, axis: .vertical)
                    .textFieldStyle(.field)
                    .lineLimit(2...4)
                HStack {
                    Button("Reject", role: .destructive) { decide(submitted, .reject) }
                        .disabled(deciding || trimmedNote.isEmpty)
                    Spacer()
                    Button("Request Changes") { decide(submitted, .requestChanges) }
                        .disabled(deciding || trimmedNote.isEmpty)
                    Button("Approve") { decide(submitted, .approve) }
                        .buttonStyle(.primary)
                        .disabled(deciding)
                }
            } else if detail.retiredAt != nil {
                HStack {
                    Spacer()
                    Button("Reinstate") { lifecycle(retire: false) }
                        .disabled(changing)
                        .hoverHint("Pin this Spec again and let new Plans bind it")
                }
            } else {
                HStack {
                    Spacer()
                    Button("Retire") { lifecycle(retire: true) }
                        .disabled(changing)
                        .hoverHint("The area is gone: stop pinning this Spec and binding new Plans to it, and reject any open draft. Reversible.")
                }
            }
        }
        .padding(20)
    }

    private var trimmedNote: String { note.trimmingCharacters(in: .whitespacesAndNewlines) }

    private func caption(_ revision: SpecRevision, detail: SpecDetail) -> String {
        switch revision.state {
        case "submitted":
            let base = revision.baseNumber.map { "changes to r\($0)" } ?? "first revision"
            return "Awaiting approval · \(base) · \(revision.criteria.joined(separator: ", "))"
        case "approved" where detail.retiredAt != nil:
            return "Retired · last approved r\(revision.number ?? 0) · \(detail.path)"
        case "approved":
            return "Approved r\(revision.number ?? 0) · \(detail.path)"
        default:
            return revision.state.capitalized
        }
    }

    private func lines(_ shown: SpecRevision, detail: SpecDetail) -> [DiffLine] {
        guard shown.state == "submitted", let base = detail.approved else {
            return shown.content.components(separatedBy: "\n").map { DiffLine(kind: .same, text: $0) }
        }
        return LineDiff.lines(from: base.content, to: shown.content)
    }

    private func diffLine(_ line: DiffLine) -> some View {
        let (marker, tint): (String, Color) = switch line.kind {
        case .same: (" ", Theme.text)
        case .added: ("+", Theme.success)
        case .removed: ("−", Theme.danger)
        }
        return Text("\(marker) \(line.text)")
            .font(.system(size: Theme.secondary, design: .monospaced))
            .foregroundStyle(tint)
            .frame(maxWidth: .infinity, alignment: .leading)
            .textSelection(.enabled)
    }

    private func load() async {
        guard let api = store.api else { return }
        do {
            detail = try await api.getSpec(projectID: projectID, slug: slug)
        } catch {
            self.error = "Failed to load the Spec: \(error.localizedDescription)"
        }
    }

    private func lifecycle(retire: Bool) {
        guard let api = store.api else { return }
        changing = true
        Task {
            defer { changing = false }
            do {
                if retire {
                    try await api.retireSpec(projectID: projectID, slug: slug)
                } else {
                    try await api.reinstateSpec(projectID: projectID, slug: slug)
                }
                close()
            } catch {
                self.error = "\(retire ? "Retire" : "Reinstate") failed: \(error.localizedDescription)"
            }
        }
    }

    private func decide(_ revision: SpecRevision, _ decision: SpecDecision) {
        guard let api = store.api else { return }
        deciding = true
        Task {
            defer { deciding = false }
            do {
                try await api.decideSpec(
                    projectID: projectID, slug: slug, revisionID: revision.id,
                    decision: decision, note: trimmedNote
                )
                close()
            } catch {
                self.error = "Decision failed: \(error.localizedDescription)"
            }
        }
    }
}
