import RushDinoCore
import SwiftUI

/// A Project's Specs, with revisions awaiting the operator's decision first.
@MainActor
struct ProjectSpecsSection: View {
    @Bindable var store: AppStore
    let projectID: String

    @State private var specs: [SpecSummary] = []
    @State private var error: String?
    @State private var reviewing: SpecSummary?

    private var ordered: [SpecSummary] {
        specs.sorted { ($0.awaitsApproval ? 0 : 1, $0.slug) < ($1.awaitsApproval ? 0 : 1, $1.slug) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Eyebrow(text: specs.isEmpty ? "Specs" : "Specs · \(specs.count)")
                Spacer()
                Button("Generate Specs", action: generate)
                    .controlSize(.small)
                    .disabled(project == nil)
                    .hoverHint("Ask the PM to draft Specs from this Project's folders and Library")
            }
            if let error {
                Text(error)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.brick)
            }
            if specs.isEmpty {
                Text("No Specs yet. The PM drafts one when a request changes a feature or area, or generates them on request.")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.ash)
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(ordered.enumerated()), id: \.element.id) { index, spec in
                        if index > 0 { Rectangle().fill(Theme.ridge).frame(height: 1) }
                        SpecRow(spec: spec) { reviewing = spec }
                    }
                }
                .card(fill: Theme.panel)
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
            await store.askInProjectChat(
                project,
                prompt: "Generate Specs for this Project with the spec-bootstrap skill."
            )
        }
    }

    private func load() async {
        guard let api = store.api else { return }
        do {
            specs = try await api.getSpecs(projectID: projectID)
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
                Image(systemName: "doc.text")
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.moss)
                Text(spec.title)
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .foregroundStyle(Theme.bone)
                    .lineLimit(1)
                Text(spec.slug)
                    .font(.system(size: Theme.micro, design: .monospaced))
                    .foregroundStyle(Theme.ash)
                Spacer(minLength: 8)
                if spec.drift > 0 {
                    badge("Drift ×\(spec.drift)", tint: Theme.brick)
                        .hoverHint("Runs failed this Spec's criteria without a new revision")
                }
                if spec.awaitsApproval {
                    badge("Awaiting approval", tint: Theme.amber)
                } else if spec.openState == "draft" {
                    badge("Draft", tint: Theme.ash)
                }
                if let current = spec.current {
                    Text("r\(current)")
                        .font(.system(size: Theme.micro, design: .monospaced))
                        .foregroundStyle(Theme.ash)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 9)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func badge(_ text: String, tint: Color) -> some View {
        Text(text)
            .font(.system(size: Theme.micro, weight: .semibold))
            .foregroundStyle(tint)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .overlay(RoundedRectangle(cornerRadius: 4).strokeBorder(tint.opacity(0.5)))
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

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text(detail?.title ?? slug)
                    .font(.system(size: 16, weight: .semibold))
                Spacer()
                Button(action: close) {
                    Image(systemName: "xmark")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(Theme.ash)
                }
                .buttonStyle(.plain)
                .hoverHint("Close")
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 16)

            Rectangle().fill(Theme.ridge).frame(height: 1)

            if let error {
                Text(error)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.brick)
                    .padding(.horizontal, 20)
                    .padding(.top, 12)
            }

            if let detail {
                content(detail)
            } else {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .frame(width: 720, height: 620)
        .background(Theme.ink)
        .task { await load() }
    }

    @ViewBuilder
    private func content(_ detail: SpecDetail) -> some View {
        let shown = detail.submitted ?? detail.approved ?? detail.revisions.first
        VStack(alignment: .leading, spacing: 12) {
            if !detail.drift.isEmpty {
                Text("Spec drift: " + detail.drift.map { "\($0.criterion) ×\($0.occurrences)" }.joined(separator: ", "))
                    .font(.system(size: Theme.secondary, weight: .medium))
                    .foregroundStyle(Theme.brick)
            }
            if let shown {
                Meta(text: caption(shown, detail: detail))
                if let previous = shown.note, shown.state != "approved" {
                    Text("Last note: \(previous)")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.amber)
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
                .card(fill: Theme.panel)
            }
            if let submitted = detail.submitted {
                TextField("Note (required to request changes or reject)", text: $note, axis: .vertical)
                    .textFieldStyle(.roundedBorder)
                    .lineLimit(2...4)
                HStack {
                    Button("Reject", role: .destructive) { decide(submitted, .reject) }
                        .disabled(deciding || trimmedNote.isEmpty)
                    Spacer()
                    Button("Request Changes") { decide(submitted, .requestChanges) }
                        .disabled(deciding || trimmedNote.isEmpty)
                    Button("Approve") { decide(submitted, .approve) }
                        .buttonStyle(.borderedProminent)
                        .tint(Theme.moss)
                        .disabled(deciding)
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
        case .same: (" ", Theme.bone)
        case .added: ("+", Theme.moss)
        case .removed: ("−", Theme.brick)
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
