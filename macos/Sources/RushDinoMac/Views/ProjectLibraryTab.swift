import RushDinoCore
import SwiftUI

/// Library tab: the Project's Specs and uploaded documents, searchable.
@MainActor
struct ProjectLibraryTab: View {
    @Bindable var store: AppStore
    let project: ProjectSummary

    @State private var filter: LibraryFilter = .all
    @State private var query = ""
    @State private var isSubmitting = false

    private var specs: [SpecSummary] { store.projectSpecs[project.id] ?? [] }
    private var awaiting: Int { specs.filter(\.awaitsApproval).count }
    private var isGenerating: Bool { isSubmitting || store.isGeneratingSpecs(for: project) }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                SegmentedControl(
                    label: "Filter",
                    selection: $filter,
                    options: LibraryFilter.allCases,
                    title: { $0 == .review && awaiting > 0 ? "\($0.rawValue) \(awaiting)" : $0.rawValue }
                )
                .controlSize(.small)
                .fixedSize()
                Spacer(minLength: 8)
                SearchPill(prompt: "Search the Library", text: $query)
            }
            .padding(.horizontal, 24)
            .padding(.top, 14)
            ScrollView {
                VStack(alignment: .leading, spacing: 28) {
                    if filter != .uploads {
                        VStack(alignment: .leading, spacing: 6) {
                            PageSectionHeader("Specs", count: specs.isEmpty ? nil : specs.count) {
                                if isGenerating {
                                    Button {
                                        store.showingBackgroundWork = true
                                    } label: {
                                        HStack(spacing: 6) {
                                            ProgressView().controlSize(.mini)
                                            Text("Generating…")
                                                .font(.system(size: Theme.secondary))
                                                .foregroundStyle(Theme.textMuted)
                                        }
                                        .padding(.horizontal, 8)
                                        .frame(height: 22)
                                        .background(Theme.surface, in: RoundedRectangle(cornerRadius: Theme.Radius.sm))
                                        .overlay(RoundedRectangle(cornerRadius: Theme.Radius.sm).stroke(Theme.border))
                                    }
                                    .buttonStyle(.plain)
                                    .hoverHint("Main and the team are drafting Specs… Click to view background work")
                                } else {
                                    Button("Generate Specs", action: generate)
                                        .controlSize(.small)
                                        .disabled(store.projectCommandPending)
                                        .hoverHint("Have Main select a teammate to draft Specs from this Project’s folders and Library")
                                }
                            }
                            ProjectSpecsList(
                                store: store, projectID: project.id,
                                query: query, onlyAwaiting: filter == .review
                            )
                        }
                    }
                    if filter == .all || filter == .uploads {
                        ProjectUploadsSection(store: store, projectID: project.id, query: query)
                    }
                }
                .padding(.horizontal, 24)
                .padding(.top, 8)
                .padding(.bottom, 24)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private func generate() {
        isSubmitting = true
        Task {
            await store.startProjectAction(
                project,
                prompt: "Generate Specs with the spec-bootstrap skill.",
                title: "Generate Specs · \(project.name)"
            )
            isSubmitting = false
        }
    }
}

private enum LibraryFilter: String, CaseIterable {
    case all = "All"
    case specs = "Specs"
    case review = "Needs review"
    case uploads = "Uploads"
}
