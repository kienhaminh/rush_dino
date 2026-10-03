import RushDinoCore
import SwiftUI

/// Structured input request: the quiet sibling of the approval gate.
/// Submits values to `POST /api/input-requests/:id`.
struct InputRequestCard: View {
    let request: InputRequest
    /// `nil` cancels the request.
    let resolve: ([String: JSONValue]?) -> Void

    @State private var text: [String: String] = [:]
    @State private var flags: [String: Bool] = [:]
    @State private var choices: [String: Set<String>] = [:]

    var body: some View {
        DecisionCard(symbol: "bubble.left", title: "Input requested") {
            Text(request.spec.title)
                .font(.system(size: 13.5, weight: .semibold))
                .padding(.top, 10)
                .padding(.bottom, 2)
            if let description = request.spec.description {
                Text(description)
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            VStack(alignment: .leading, spacing: 12) {
                ForEach(request.spec.fields) { field in
                    fieldView(field)
                }
            }
            .padding(.top, 12)
            DecisionActions {
                Button(request.spec.cancelLabel ?? "Skip") { resolve(nil) }
                    .buttonStyle(.ghost)
                Button(request.spec.submitLabel ?? "Submit") { resolve(values) }
                    .buttonStyle(.primary)
                    .disabled(!isComplete)
            }
        }
        .onAppear(perform: seedDefaults)
    }

    @ViewBuilder private func fieldView(_ field: InputFieldSpec) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            if field.type != .boolean {
                Text(field.label + (field.required ? " *" : ""))
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(Theme.textMuted)
            }
            switch field.type {
            case .text, .number:
                if field.secret {
                    SecureField(field.placeholder ?? "", text: textBinding(field.name))
                } else {
                    TextField(field.placeholder ?? "", text: textBinding(field.name))
                }
            case .textarea:
                TextField(field.placeholder ?? "", text: textBinding(field.name), axis: .vertical)
                    .lineLimit(3...8)
            case .select:
                MenuPicker(field.label, selection: textBinding(field.name), options: [""] + field.options.map(\.value)) { value in
                    value.isEmpty ? "Choose…" : field.options.first { $0.value == value }?.label ?? value
                }
                .fixedSize()
            case .multiselect:
                ForEach(field.options, id: \.value) { option in
                    Toggle(option.label, isOn: choiceBinding(field.name, option.value))
                        .toggleStyle(.tickBox)
                }
            case .boolean:
                Toggle(field.label, isOn: Binding(
                    get: { flags[field.name] ?? false },
                    set: { flags[field.name] = $0 }
                ))
            }
            if let description = field.description {
                Meta(text: description)
            }
        }
        .textFieldStyle(.field)
    }

    private func textBinding(_ name: String) -> Binding<String> {
        Binding(get: { text[name] ?? "" }, set: { text[name] = $0 })
    }

    private func choiceBinding(_ name: String, _ value: String) -> Binding<Bool> {
        Binding(
            get: { choices[name]?.contains(value) ?? false },
            set: { on in
                var set = choices[name] ?? []
                if on { set.insert(value) } else { set.remove(value) }
                choices[name] = set
            }
        )
    }

    private func seedDefaults() {
        for field in request.spec.fields {
            switch (field.type, field.defaultValue) {
            case (.boolean, .bool(let value)?): flags[field.name] = value
            case (.multiselect, .array(let values)?):
                choices[field.name] = Set(values.compactMap(\.stringValue))
            case (_, .string(let value)?): text[field.name] = value
            case (_, .number(let value)?): text[field.name] = value.formatted()
            default: break
            }
        }
    }

    private var isComplete: Bool {
        request.spec.fields.allSatisfy { field in
            guard field.required else { return true }
            switch field.type {
            case .boolean: return true
            case .multiselect: return !(choices[field.name]?.isEmpty ?? true)
            case .number: return Double(text[field.name] ?? "") != nil
            default: return !(text[field.name] ?? "").trimmingCharacters(in: .whitespaces).isEmpty
            }
        }
    }

    private var values: [String: JSONValue] {
        var values: [String: JSONValue] = [:]
        for field in request.spec.fields {
            switch field.type {
            case .boolean:
                values[field.name] = .bool(flags[field.name] ?? false)
            case .multiselect:
                values[field.name] = .array((choices[field.name] ?? []).sorted().map(JSONValue.string))
            case .number:
                if let number = Double(text[field.name] ?? "") { values[field.name] = .number(number) }
            default:
                if let value = text[field.name], !value.isEmpty { values[field.name] = .string(value) }
            }
        }
        return values
    }
}
