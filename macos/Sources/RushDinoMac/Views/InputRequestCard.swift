import RushDinoCore
import SwiftUI

/// Structured input request, a form the agent asks the user to fill in.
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
                ForEach(visibleFields.filter { $0.section == nil }) { field in
                    fieldView(field)
                }
                ForEach(request.spec.sections) { section in
                    let fields = visibleFields.filter { $0.section == section.id }
                    if !fields.isEmpty {
                        Text(section.title).font(.system(size: 13, weight: .semibold))
                        if let description = section.description { Meta(text: description) }
                        ForEach(fields) { field in fieldView(field) }
                    }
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
            if field.type != .boolean && field.type != .checkbox {
                Text(field.label + (field.required ? " *" : ""))
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(Theme.textMuted)
            }
            switch field.type {
            case .text, .number, .date:
                TextField(field.placeholder ?? (field.type == .date ? "YYYY-MM-DD" : ""), text: textBinding(field.name))
            case .textarea:
                TextField(field.placeholder ?? "", text: textBinding(field.name), axis: .vertical)
                    .lineLimit(3...8)
            case .select, .radio:
                MenuPicker(field.label, selection: textBinding(field.name), options: [""] + field.options.map(\.value)) { value in
                    value.isEmpty ? "Choose…" : field.options.first { $0.value == value }?.label ?? value
                }
                .fixedSize()
            case .multiselect:
                ForEach(field.options, id: \.value) { option in
                    Toggle(option.label, isOn: choiceBinding(field.name, option.value))
                        .toggleStyle(.tickBox)
                }
            case .boolean, .checkbox:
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
            case (.boolean, .bool(let value)?), (.checkbox, .bool(let value)?): flags[field.name] = value
            case (.multiselect, .array(let values)?):
                choices[field.name] = Set(values.compactMap(\.stringValue))
            case (_, .string(let value)?): text[field.name] = value
            case (_, .number(let value)?): text[field.name] = value.formatted()
            default: break
            }
        }
    }

    private var isComplete: Bool {
        guard request.spec.version == 1 else { return false }
        return visibleFields.allSatisfy { field in
            let value = rawValues[field.name]
            if field.required && (value == nil || (field.type == .checkbox && value == .bool(false)) || value == .array([])) { return false }
            guard let value else { return true }
            switch field.type {
            case .number:
                guard let number = value.doubleValue, number.isFinite, number.rounded() == number else { return false }
                return (field.min.map { number >= Double($0) } ?? true) && (field.max.map { number <= Double($0) } ?? true)
            case .date:
                guard let text = value.stringValue else { return false }
                let formatter = DateFormatter()
                formatter.locale = Locale(identifier: "en_US_POSIX")
                formatter.timeZone = TimeZone(secondsFromGMT: 0)
                formatter.dateFormat = "yyyy-MM-dd"
                formatter.isLenient = false
                guard let date = formatter.date(from: text) else { return false }
                return formatter.string(from: date) == text
            case .text, .textarea:
                let length = value.stringValue?.count ?? 0
                return (field.minLength.map { length >= $0 } ?? true) && (field.maxLength.map { length <= $0 } ?? true)
            default: return true
            }
        }
    }

    private var visibleFields: [InputFieldSpec] {
        var active: [String: JSONValue] = [:]
        var fields: [InputFieldSpec] = []
        for field in request.spec.fields {
            if let condition = field.visibleWhen, active[condition.field] != condition.equals { continue }
            fields.append(field)
            if let value = rawValues[field.name] { active[field.name] = value }
        }
        return fields
    }

    private var values: [String: JSONValue] {
        let names = Set(visibleFields.map(\.name))
        return rawValues.filter { names.contains($0.key) }
    }

    private var rawValues: [String: JSONValue] {
        var values: [String: JSONValue] = [:]
        for field in request.spec.fields {
            switch field.type {
            case .boolean, .checkbox:
                values[field.name] = .bool(flags[field.name] ?? false)
            case .multiselect:
                values[field.name] = .array((choices[field.name] ?? []).sorted().map(JSONValue.string))
            case .number:
                if let input = text[field.name], !input.isEmpty {
                    values[field.name] = Double(input).map(JSONValue.number) ?? .string(input)
                }
            default:
                if let value = text[field.name], !value.isEmpty { values[field.name] = .string(value) }
            }
        }
        return values
    }
}
