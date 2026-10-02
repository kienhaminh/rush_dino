import RushDinoCore
import SwiftUI

/// A Project's Specs, with revisions awaiting the operator's decision first.
@MainActor
struct ProjectSpecsSection: View {
    @Bindable var store: AppStore
    let projectID: String
    var limit: Int? = nil
    var onShowAll: (() -> Void)? = nil

    @State private var error: String?
    @State private var reviewing: SpecSummary?

    private var specs: [SpecSummary] {
        store.projectSpecs[projectID] ?? []
    }

    private var ordered: [SpecSummary] {
        specs.sorted { (rank($0), $0.slug) < (rank($1), $1.slug) }
    }

    private var visibleSpecs: [SpecSummary] {
        guard let limit else { return ordered }
        return Array(ordered.prefix(limit))
    }

    private func rank(_ spec: SpecSummary) -> Int {
        spec.awaitsApproval ? 0 : spec.retired ? 2 : 1
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                SectionTitle(text: "Specs", count: specs.isEmpty ? nil : specs.count)
                Spacer()
                if let onShowAll, visibleSpecs.count < specs.count {
                    Button("View all", action: onShowAll)
                        .buttonStyle(.ghost)
                        .controlSize(.small)
                }
                Button("Generate Specs", action: generate)
                    .controlSize(.small)
                    .disabled(project == nil || store.projectCommandPending)
                    .hoverHint("Ask Main to have the PM draft Specs from this Project's folders and Library")
            }
            if let error {
                Text(error)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
            }
            if specs.isEmpty {
                Text("No Specs yet. The PM drafts one when a request changes a feature or area, or generates them on request.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.textMuted)
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(visibleSpecs.enumerated()), id: \.element.id) { index, spec in
                        if index > 0 { Rectangle().fill(Theme.border).frame(height: 1) }
                        SpecRow(spec: spec) { reviewing = spec }
                    }
                }
                .card(fill: Theme.surface)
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

    private var project: ProjectSummary? {
        store.projects.first { $0.id == projectID }
    }

    private func generate() {
        guard let project else { return }
        Task {
            await store.askMainAboutProject(
                project,
                prompt: "Generate Specs with the spec-bootstrap skill."
            )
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
    let open: () -> Void

    var body: some View {
        Button(action: open) {
            HStack(spacing: 10) {
                AppIcon(.doc, size: Theme.secondary)
                    .foregroundStyle(Theme.textMuted)
                Text(spec.title)
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .foregroundStyle(Theme.text)
                    .lineLimit(1)
                Text(spec.slug)
                    .font(.system(size: Theme.micro, design: .monospaced))
                    .foregroundStyle(Theme.textMuted)
                Spacer(minLength: 8)
                if spec.drift > 0 {
                    StatusBadge(text: "Drift ×\(spec.drift)", tone: .danger)
                        .hoverHint("Runs failed this Spec's criteria without a new revision")
                }
                if spec.retired {
                    StatusBadge(text: "Retired", tone: .neutral)
                        .hoverHint("No longer pinned or bindable; reinstate it from the Spec")
                } else if spec.awaitsApproval {
                    StatusBadge(text: "Awaiting approval", tone: .attention)
                } else if spec.openState == "draft" {
                    StatusBadge(text: "Draft", tone: .neutral)
                }
                if let current = spec.current {
                    Text("r\(current)")
                        .font(.system(size: Theme.micro, design: .monospaced))
                        .foregroundStyle(Theme.textMuted)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 9)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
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
                    AppIcon(.x, size: 12)
                }
                .buttonStyle(.icon)
                .accessibilityLabel("Close")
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
                    .textFieldStyle(.well)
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
