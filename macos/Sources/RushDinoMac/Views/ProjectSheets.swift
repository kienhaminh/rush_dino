import AppKit
import RushDinoCore
import SwiftUI

/// Sheet to create a new project.
struct NewProjectSheet: View {
    @Bindable var store: AppStore
    @Binding var isPresented: Bool

    @State private var name = ""
    @State private var description = ""
    @State private var path = ""
    @State private var isCreating = false
    @State private var errorMessage: String?

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("New Project")
                    .font(.system(size: Theme.headline, weight: .semibold))
                Spacer()
                Button {
                    isPresented = false
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 12, weight: .semibold))
                }
                .buttonStyle(.icon)
                .controlSize(.mini)
                .hoverHint("Close")
                .accessibilityLabel("Close project sheet")
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 16)

            Rectangle().fill(Theme.border).frame(height: 1)

            if let errorMessage {
                Text(errorMessage)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
                    .padding(.horizontal, 24)
                    .padding(.top, 12)
            }

            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Project name *")
                            .font(.system(size: Theme.secondary, weight: .medium))
                            .foregroundStyle(Theme.textMuted)
                        TextField("e.g. RushDino Mobile, Data Pipeline", text: $name)
                            .accessibilityLabel("Project name, required")
                            .textFieldStyle(.field)
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        Text("Description")
                            .font(.system(size: Theme.secondary, weight: .medium))
                            .foregroundStyle(Theme.textMuted)
                        TextField("Brief summary of what this project is for", text: $description)
                            .accessibilityLabel("Description")
                            .textFieldStyle(.field)
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        Text("Workspace directory (optional)")
                            .font(.system(size: Theme.secondary, weight: .medium))
                            .foregroundStyle(Theme.textMuted)
                        HStack(spacing: 8) {
                            TextField("/path/to/project/folder", text: $path)
                                .accessibilityLabel("Workspace directory")
                                .textFieldStyle(.field)
                            Button("Browse…") {
                                chooseDirectory()
                            }
                        }
                    }
                }
                .padding(24)
            }
            .frame(maxHeight: .infinity)

            Rectangle().fill(Theme.border).frame(height: 1)

            HStack {
                Button("Cancel") {
                    isPresented = false
                }
                .keyboardShortcut(.cancelAction)

                Spacer()

                Button {
                    Task {
                        await create()
                    }
                } label: {
                    if isCreating {
                        ProgressView().controlSize(.small)
                    } else {
                        Text("Create Project")
                    }
                }
                .buttonStyle(.primary)
                .keyboardShortcut(.defaultAction)
                .disabled(name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || isCreating)
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 16)
        }
        .frame(width: 480, height: 380)
        .background(Theme.surface)
    }

    private func chooseDirectory() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.canCreateDirectories = true
        panel.prompt = "Select Workspace"
        if panel.runModal() == .OK, let url = panel.url {
            path = url.path
        }
    }

    private func create() async {
        let trimmedName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedName.isEmpty else { return }
        isCreating = true
        errorMessage = nil

        let trimmedDesc = description.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedPath = path.trimmingCharacters(in: .whitespacesAndNewlines)

        let result = await store.createProject(
            name: trimmedName,
            description: trimmedDesc.isEmpty ? nil : trimmedDesc,
            path: trimmedPath.isEmpty ? nil : trimmedPath
        )

        isCreating = false
        if result != nil {
            isPresented = false
        } else {
            errorMessage = store.projectError ?? "Failed to create project"
        }
    }
}

/// Sheet to edit project settings or delete project.
struct EditProjectSheet: View {
    @Bindable var store: AppStore
    let project: ProjectSummary
    @Binding var isPresented: Bool

    @State private var name: String
    @State private var description: String
    @State private var path: String
    @State private var isSaving = false
    @State private var isDeleting = false
    @State private var confirmingDelete = false
    @State private var errorMessage: String?

    init(store: AppStore, project: ProjectSummary, isPresented: Binding<Bool>) {
        self.store = store
        self.project = project
        self._isPresented = isPresented
        self._name = State(initialValue: project.name)
        self._description = State(initialValue: project.description)
        self._path = State(initialValue: project.path)
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Project Settings")
                    .font(.system(size: Theme.headline, weight: .semibold))
                Spacer()
                Button {
                    isPresented = false
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 12, weight: .semibold))
                }
                .buttonStyle(.icon)
                .controlSize(.mini)
                .hoverHint("Close")
                .accessibilityLabel("Close project sheet")
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 16)

            Rectangle().fill(Theme.border).frame(height: 1)

            if let errorMessage {
                Text(errorMessage)
                    .font(.system(size: Theme.secondary))
                    .foregroundStyle(Theme.danger)
                    .padding(.horizontal, 24)
                    .padding(.top, 12)
            }

            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("Project name *")
                            .font(.system(size: Theme.secondary, weight: .medium))
                            .foregroundStyle(Theme.textMuted)
                        TextField("Project Name", text: $name)
                            .accessibilityLabel("Project name, required")
                            .textFieldStyle(.field)
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        Text("Description")
                            .font(.system(size: Theme.secondary, weight: .medium))
                            .foregroundStyle(Theme.textMuted)
                        TextField("Description", text: $description)
                            .accessibilityLabel("Description")
                            .textFieldStyle(.field)
                    }

                    VStack(alignment: .leading, spacing: 6) {
                        Text("Workspace directory")
                            .font(.system(size: Theme.secondary, weight: .medium))
                            .foregroundStyle(Theme.textMuted)
                        HStack(spacing: 8) {
                            TextField("/path/to/project/folder", text: $path)
                                .accessibilityLabel("Workspace directory")
                                .textFieldStyle(.field)
                            Button("Browse…") {
                                chooseDirectory()
                            }
                        }
                    }

                    Divider().padding(.vertical, 4)

                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Delete Project")
                                .font(.system(size: Theme.secondary, weight: .semibold))
                                .foregroundStyle(Theme.danger)
                            Text("Removes project and workflow links. Workflows themselves are preserved.")
                                .font(.system(size: Theme.micro))
                                .foregroundStyle(Theme.textMuted)
                        }
                        Spacer()
                        Button("Delete…", role: .destructive) {
                            confirmingDelete = true
                        }
                    }
                }
                .padding(24)
            }
            .frame(maxHeight: .infinity)

            Rectangle().fill(Theme.border).frame(height: 1)

            HStack {
                Button("Cancel") {
                    isPresented = false
                }
                .keyboardShortcut(.cancelAction)

                Spacer()

                Button {
                    Task {
                        await save()
                    }
                } label: {
                    if isSaving {
                        ProgressView().controlSize(.small)
                    } else {
                        Text("Save Changes")
                    }
                }
                .buttonStyle(.primary)
                .keyboardShortcut(.defaultAction)
                .disabled(name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || isSaving)
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 16)
        }
        .frame(width: 500, height: 440)
        .background(Theme.surface)
        .confirmationDialog(
            "Delete \(project.name)?",
            isPresented: $confirmingDelete,
            titleVisibility: .visible
        ) {
            Button("Delete Project", role: .destructive) {
                Task {
                    await delete()
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("This removes the project workspace and workflow associations. Workflows will not be deleted.")
        }
    }

    private func chooseDirectory() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.canCreateDirectories = true
        panel.prompt = "Select Workspace"
        if panel.runModal() == .OK, let url = panel.url {
            path = url.path
        }
    }

    private func save() async {
        let trimmedName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedName.isEmpty else { return }
        isSaving = true
        errorMessage = nil

        let trimmedDesc = description.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedPath = path.trimmingCharacters(in: .whitespacesAndNewlines)

        let ok = await store.updateProject(
            id: project.id,
            name: trimmedName,
            description: trimmedDesc,
            path: trimmedPath
        )

        isSaving = false
        if ok {
            isPresented = false
        } else {
            errorMessage = store.projectError ?? "Failed to save changes"
        }
    }

    private func delete() async {
        isDeleting = true
        let ok = await store.deleteProject(project.id)
        isDeleting = false
        if ok {
            isPresented = false
        } else {
            errorMessage = store.projectError ?? "Failed to delete project"
        }
    }
}

/// Sheet to link existing workflows into this project.
struct LinkWorkflowSheet: View {
    @Bindable var store: AppStore
    let projectID: String
    @Binding var isPresented: Bool

    @State private var query = ""
    @State private var linkingWorkflowID: String?

    private var availableWorkflows: [WorkflowSummary] {
        let linkedIDs = Set(store.projectWorkflows.map(\.workflowId))
        let candidates = store.workflows.filter { !linkedIDs.contains($0.workflowId) }
        guard !query.trimmingCharacters(in: .whitespaces).isEmpty else {
            return candidates
        }
        let lower = query.lowercased()
        return candidates.filter {
            $0.objective.lowercased().contains(lower) || $0.workflowId.lowercased().contains(lower)
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Link Existing Workflows")
                    .font(.system(size: 16, weight: .semibold))
                Spacer()
                Button {
                    isPresented = false
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 12, weight: .semibold))
                }
                .buttonStyle(.icon)
                .controlSize(.mini)
                .hoverHint("Close")
                .accessibilityLabel("Close workflow sheet")
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 16)

            Rectangle().fill(Theme.border).frame(height: 1)

            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass")
                    .foregroundStyle(Theme.textMuted)
                TextField("Search workflows…", text: $query)
                    .textFieldStyle(.plain)
                if !query.isEmpty {
                    Button { query = "" } label: {
                        Image(systemName: "xmark.circle.fill")
                    }
                    .buttonStyle(.icon)
                    .controlSize(.mini)
                    .hoverHint("Clear")
                    .accessibilityLabel("Clear workflow search")
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .background(Theme.sunken, in: RoundedRectangle(cornerRadius: Theme.Radius.md))
            .padding(.horizontal, 20)
            .padding(.top, 14)
            .padding(.bottom, 8)

            if availableWorkflows.isEmpty {
                VStack(spacing: 8) {
                    Image(systemName: "arrow.triangle.branch")
                        .font(.system(size: 24))
                        .foregroundStyle(Theme.textMuted)
                    Text("No workflows available to link")
                        .font(.system(size: Theme.secondary))
                        .foregroundStyle(Theme.textMuted)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVStack(spacing: 8) {
                        ForEach(availableWorkflows) { workflow in
                            HStack(spacing: 12) {
                                VStack(alignment: .leading, spacing: 4) {
                                    Text(workflow.objective)
                                        .font(.system(size: Theme.secondary, weight: .medium))
                                        .lineLimit(2)
                                    HStack(spacing: 6) {
                                        WorkflowStatus(state: workflow.state)
                                        if let createdAt = workflow.createdAt {
                                            Text(createdAt.prefix(10))
                                                .font(.system(size: Theme.micro))
                                                .foregroundStyle(Theme.textMuted)
                                        }
                                    }
                                }
                                Spacer()
                                Button {
                                    Task {
                                        linkingWorkflowID = workflow.workflowId
                                        _ = await store.linkWorkflowToProject(
                                            projectID: projectID,
                                            workflowID: workflow.workflowId
                                        )
                                        linkingWorkflowID = nil
                                    }
                                } label: {
                                    if linkingWorkflowID == workflow.workflowId {
                                        ProgressView().controlSize(.small)
                                    } else {
                                        Text("Link")
                                    }
                                }
                                .disabled(linkingWorkflowID != nil)
                            }
                            .padding(.horizontal, 14)
                            .padding(.vertical, 10)
                            .card(fill: Theme.sunken)
                        }
                    }
                    .padding(20)
                }
            }

            Rectangle().fill(Theme.border).frame(height: 1)

            HStack {
                Spacer()
                Button("Done") {
                    isPresented = false
                }
                .buttonStyle(.primary)
                .keyboardShortcut(.defaultAction)
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 12)
        }
        .frame(width: 520, height: 480)
        .background(Theme.surface)
        .task {
            await store.loadWorkflows()
        }
    }
}
