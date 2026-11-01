import RushDinoCore
import SwiftUI

struct WorkflowTemplatesSheet: View {
    @Bindable var store: AppStore
    let workflow: WorkflowDetail
    @Environment(\.dismiss) private var dismiss
    @State private var templates: [WorkflowTemplateSummary] = []
    @State private var selectedTemplateID: String?
    @State private var template: WorkflowTemplateDetail?
    @State private var templateName: String
    @State private var runInput = "{}"
    @State private var loading = false
    @State private var commandPending = false
    @State private var error: String?
    @State private var inputError: String?

    init(store: AppStore, workflow: WorkflowDetail) {
        self.store = store
        self.workflow = workflow
        _templateName = State(initialValue: workflow.objective)
    }

    private var projectID: String? { workflow.projectId }
    private var selectedSummary: WorkflowTemplateSummary? {
        templates.first { $0.templateId == selectedTemplateID }
    }
    private var canSave: Bool {
        workflow.graph.schemaVersion == 3
            && workflow.graph.inputSchema?.objectValue != nil
            && !templateName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Workflow templates").font(.system(size: Theme.title, weight: .semibold))
                    Meta(text: "Save or run a reusable graph for this Project")
                }
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.cancelAction)
            }
            .padding(20)

            if let error {
                ErrorBanner(message: error) { self.error = nil }
                    .padding(.horizontal, 20)
                    .padding(.bottom, 10)
            }

            HStack(spacing: 0) {
                templateList
                    .frame(width: 255)
                    .padding(.leading, 20)
                    .padding(.trailing, 14)
                Rectangle().fill(Theme.border).frame(width: 1)
                templateDetail
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .padding(.horizontal, 20)
            }

            Divider()
            saveFooter
        }
        .background(Theme.canvas)
        .task { await loadTemplates() }
        .task(id: selectedTemplateID) {
            guard let summary = selectedSummary else {
                template = nil
                return
            }
            await loadTemplate(summary)
        }
        .frame(minWidth: 760, minHeight: 540)
    }

    private var templateList: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Saved templates").font(.system(size: 12.5, weight: .semibold))
                Spacer()
                Button {
                    Task { await loadTemplates() }
                } label: {
                    Image(systemName: "arrow.clockwise")
                }
                .buttonStyle(.icon)
                .accessibilityLabel("Refresh templates")
                .disabled(loading || commandPending)
            }
            if loading && templates.isEmpty {
                DinoLoader(label: "Loading templates…")
            } else if templates.isEmpty {
                Text("No templates saved for this Project.")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
                    .padding(.vertical, 12)
            } else {
                ScrollView {
                    VStack(spacing: 3) {
                        ForEach(templates) { item in
                            Button {
                                selectedTemplateID = item.templateId
                            } label: {
                                VStack(alignment: .leading, spacing: 4) {
                                    Text(item.name)
                                        .font(.system(size: 12.5, weight: .medium))
                                        .foregroundStyle(Theme.text)
                                        .lineLimit(2)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                    Text("Version \(item.version) · \(Stamp.relative(item.updatedAt ?? item.createdAt))")
                                        .font(.system(size: 10.5))
                                        .foregroundStyle(Theme.textSubtle)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }
                                .padding(.horizontal, 10)
                                .padding(.vertical, 8)
                                .background(
                                    selectedTemplateID == item.templateId ? Theme.selection : .clear,
                                    in: RoundedRectangle(cornerRadius: 8)
                                )
                                .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                .scrollIndicators(.never)
            }
        }
        .padding(.vertical, 14)
    }

    @ViewBuilder private var templateDetail: some View {
        if let template {
            VStack(alignment: .leading, spacing: 12) {
                HStack(alignment: .firstTextBaseline) {
                    Text(template.name).font(.system(size: 15, weight: .semibold))
                    Spacer()
                    Meta(text: "Version \(template.version)")
                }
                Text("Provide the graph input that matches this template’s schema.")
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.textSubtle)
                TextEditor(text: $runInput)
                    .font(.system(size: 11.5, design: .monospaced))
                    .scrollContentBackground(.hidden)
                    .padding(8)
                    .background(Theme.fill, in: RoundedRectangle(cornerRadius: 8))
                    .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.border) }
                    .frame(minHeight: 170, maxHeight: .infinity)
                    .onChange(of: runInput) { _, _ in inputError = nil }
                DisclosureGroup("Input JSON Schema") {
                    Text(template.inputSchema.pretty)
                        .font(.system(size: 10.5, design: .monospaced))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(8)
                        .background(Theme.fill, in: RoundedRectangle(cornerRadius: 8))
                }
                if let inputError {
                    Label(inputError, systemImage: "exclamationmark.triangle")
                        .font(.system(size: 11.5))
                        .foregroundStyle(Theme.danger)
                }
                HStack {
                    Spacer()
                    Button {
                        Task { await runTemplate(template) }
                    } label: {
                        if commandPending { ProgressView().controlSize(.small) }
                        else { Label("Run template", systemImage: "play.fill") }
                    }
                    .buttonStyle(.primary)
                    .disabled(commandPending)
                }
            }
            .padding(.vertical, 16)
        } else if loading {
            DinoLoader(label: "Loading template…")
        } else {
            ContentUnavailableView("Choose a template", systemImage: "arrow.triangle.branch", description: Text("Select a saved template to inspect its input schema and run it."))
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private var saveFooter: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                TextField("Template name", text: $templateName)
                    .textFieldStyle(.roundedBorder)
                    .frame(width: 280)
                if !canSave {
                    Text("Saving requires a v3 graph with an object input schema.")
                        .font(.system(size: 10.5))
                        .foregroundStyle(Theme.textSubtle)
                }
            }
            Spacer()
            Button {
                Task { await saveTemplate() }
            } label: {
                if commandPending { ProgressView().controlSize(.small) }
                else { Label("Save current graph", systemImage: "square.and.arrow.down") }
            }
            .buttonStyle(.primary)
            .disabled(!canSave || commandPending)
        }
        .padding(16)
    }

    private func loadTemplates() async {
        guard let api = store.api, let projectID else { return }
        loading = true
        do {
            let response = try await api.getWorkflowTemplates(projectID: projectID)
            templates = response.items
            if let selectedTemplateID, !templates.contains(where: { $0.templateId == selectedTemplateID }) {
                self.selectedTemplateID = nil
                template = nil
            }
            if self.selectedTemplateID == nil { self.selectedTemplateID = templates.first?.templateId }
            error = nil
        } catch {
            self.error = "Templates could not be loaded. Refresh and try again."
        }
        loading = false
    }

    private func loadTemplate(_ summary: WorkflowTemplateSummary) async {
        guard let api = store.api, let projectID else { return }
        loading = true
        defer { loading = false }
        do {
            let response = try await api.sendWorkflowTemplateCommand(
                projectID: projectID,
                action: "template_get",
                arguments: [
                    "templateId": .string(summary.templateId),
                    "version": .number(Double(summary.version)),
                ]
            )
            let detail = try Self.decode(response, as: WorkflowTemplateDetail.self)
            guard selectedTemplateID == summary.templateId else { return }
            template = detail
            runInput = detail.graph.input.pretty
            error = nil
        } catch {
            guard selectedTemplateID == summary.templateId else { return }
            template = nil
            self.error = "This template could not be loaded. Refresh the list and try again."
        }
    }

    private func saveTemplate() async {
        guard let api = store.api, let projectID,
              let inputSchema = workflow.graph.inputSchema,
              let graph = Self.jsonValue(workflow.graph) else { return }
        commandPending = true
        defer { commandPending = false }
        do {
            _ = try await api.sendWorkflowTemplateCommand(
                projectID: projectID,
                action: "template_save",
                arguments: [
                    "name": .string(templateName.trimmingCharacters(in: .whitespacesAndNewlines)),
                    "expectedVersion": .number(0),
                    "graph": graph,
                    "inputSchema": inputSchema,
                ]
            )
            error = nil
            await loadTemplates()
        } catch let apiError as APIError where apiError.statusCode == 409 {
            error = "A template with this name already exists or changed. Choose another name or refresh the list."
        } catch {
            self.error = "The graph could not be saved as a template. Check its graph input schema and retry."
        }
    }

    private func runTemplate(_ template: WorkflowTemplateDetail) async {
        guard let api = store.api, let projectID else { return }
        let input: JSONValue
        do {
            input = try JSONDecoder().decode(JSONValue.self, from: Data(runInput.utf8))
        } catch {
            inputError = "Enter valid JSON before running this template."
            return
        }
        commandPending = true
        defer { commandPending = false }
        do {
            let response = try await api.sendWorkflowTemplateCommand(
                projectID: projectID,
                action: "template_run",
                arguments: [
                    "templateId": .string(template.templateId),
                    "version": .number(Double(template.version)),
                    "input": input,
                ]
            )
            guard let workflowID = response["workflowId"]?.stringValue else {
                throw APIError(message: "The server did not return a workflow ID.")
            }
            await store.loadWorkflows()
            store.openWorkflow(workflowID)
            dismiss()
        } catch {
            self.error = "The template run could not start. Check the input against the schema and retry."
        }
    }

    private static func jsonValue<T: Encodable>(_ value: T) -> JSONValue? {
        guard let data = try? JSONEncoder().encode(value) else { return nil }
        return try? JSONDecoder().decode(JSONValue.self, from: data)
    }

    private static func decode<T: Decodable>(_ value: JSONValue, as type: T.Type) throws -> T {
        let data = try JSONEncoder().encode(value)
        return try JSONDecoder().decode(type, from: data)
    }
}
