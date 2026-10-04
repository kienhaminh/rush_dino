import RushDinoCore
import SwiftUI

extension InputRequestSpec {
    /// The one choice field of a request that asks a plain question; nil for forms.
    var choiceField: InputFieldSpec? {
        guard fields.count == 1, let field = fields.first,
              field.type == .select || field.type == .multiselect,
              field.options.count >= 2, !field.secret else { return nil }
        return field
    }
}

/// Everything the agent is waiting on, drawn in the transcript where the answer is expected.
struct PendingRequests: View {
    @Bindable var store: AppStore

    var body: some View {
        ForEach(store.commandApprovals) { approval in
            CommandApprovalCard(approval: approval, source: store.decisionSource(approval.conversationId)) { approved in
                store.decide(approval, approved: approved)
            }
            .requestWidth()
        }
        ForEach(store.decisionApprovals) { approval in
            ApprovalCard(
                tool: approval.tool, arguments: approval.arguments,
                source: store.decisionSource(approval.conversationId)
            ) { approved in
                store.decide(approval, approved: approved)
            }
            .requestWidth()
        }
        ForEach(store.decisionInputRequests) { request in
            Group {
                if let field = request.spec.choiceField {
                    QuestionCard(request: request, field: field) { values, answer in
                        store.resolveInputRequest(request, values: values, answer: answer)
                    }
                } else {
                    InputRequestCard(request: request) { values in
                        store.resolveInputRequest(request, values: values)
                    }
                }
            }
            .requestWidth()
        }
    }
}

private extension View {
    func requestWidth() -> some View {
        frame(maxWidth: 520, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// A question the operator already answered or skipped, collapsed to one line.
struct AnsweredQuestionLine: View {
    let question: AnsweredQuestion

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "checkmark")
                .font(.system(size: 10, weight: .bold))
                .foregroundStyle(Tone.success.mark)
            Text(summary)
                .font(.system(size: 12.5))
                .foregroundStyle(Theme.textMuted)
                .lineLimit(2)
        }
        .padding(.leading, 4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    private var summary: AttributedString {
        var line = AttributedString(question.skipped ? "You skipped " : "You answered ")
        var title = AttributedString("“\(question.title)”")
        title.foregroundColor = Theme.textSubtle
        line += title
        if let answer = question.answer {
            line += AttributedString(" with ")
            var bold = AttributedString(answer)
            bold.font = .system(size: 12.5, weight: .semibold)
            bold.foregroundColor = Theme.text
            line += bold
        }
        return line
    }
}

/// The agent's question with its options: pick one (or several), or write your own, then submit or skip.
/// Submits values to `POST /api/input-requests/:id` through `resolve`; `nil` values skip the question.
struct QuestionCard: View {
    let request: InputRequest
    let field: InputFieldSpec
    let resolve: ([String: JSONValue]?, String?) -> Void

    @State private var picked: Set<String> = []
    @State private var otherOn = false
    @State private var other = ""
    @FocusState private var otherFocused: Bool

    private var multi: Bool { field.type == .multiselect }
    private var trimmedOther: String { other.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var canSubmit: Bool { (!picked.isEmpty || otherOn) && (!otherOn || !trimmedOther.isEmpty) }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 5) {
                Image(systemName: "bubble.left")
                    .font(.system(size: 10))
                    .foregroundStyle(Theme.attentionFill)
                Text("Needs you")
                    .font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(Theme.attention)
            }
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(Theme.attentionSurface, in: Capsule())
            Text(request.spec.title)
                .font(.system(size: 14, weight: .semibold))
                .fixedSize(horizontal: false, vertical: true)
                .padding(.top, 10)
            if let description = request.spec.description {
                Text(description)
                    .font(.system(size: 12.5))
                    .foregroundStyle(Theme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 2)
            }
            VStack(spacing: 6) {
                ForEach(field.options, id: \.value) { option in
                    optionRow(selected: picked.contains(option.value), label: option.label) { toggle(option.value) }
                }
                otherRow
            }
            .padding(.top, 10)
            .accessibilityElement(children: .contain)
            .accessibilityLabel(request.spec.title)
            DecisionActions {
                Button(request.spec.cancelLabel ?? "Skip") { resolve(nil, nil) }
                    .buttonStyle(.ghost)
                Button(request.spec.submitLabel ?? "Submit", action: submit)
                    .buttonStyle(.primary)
                    .disabled(!canSubmit)
            }
        }
        .padding(.top, 14)
        .padding(.horizontal, 15)
        .padding(.bottom, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.surface, in: bubbleShape(tail: .leading))
        .overlay(bubbleShape(tail: .leading).strokeBorder(Theme.border))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Question from \(Mascot.name)")
    }

    private func optionRow(selected: Bool, label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 10) {
                indicator(selected)
                Text(label)
                    .font(.system(size: 13.5, weight: .medium))
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 9)
            .modifier(OptionSurface(selected: selected))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private var otherRow: some View {
        HStack(alignment: .top, spacing: 10) {
            indicator(otherOn)
            TextField("Other…", text: $other)
                .textFieldStyle(.plain)
                .font(.system(size: 13.5))
                .focused($otherFocused)
                .onChange(of: other) { _, text in
                    if !text.isEmpty && !otherOn { chooseOther() }
                }
                .accessibilityLabel("Other")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .modifier(OptionSurface(selected: otherOn))
        .contentShape(Rectangle())
        .onTapGesture {
            if otherOn && multi { otherOn = false } else { chooseOther() }
            otherFocused = otherOn
        }
        .accessibilityAddTraits(otherOn ? .isSelected : [])
    }

    private func indicator(_ on: Bool) -> some View {
        ZStack {
            RoundedRectangle(cornerRadius: multi ? 4 : 8)
                .fill(on ? Theme.accent : .clear)
            RoundedRectangle(cornerRadius: multi ? 4 : 8)
                .strokeBorder(on ? .clear : Theme.icon, lineWidth: 1.5)
            if on {
                if multi {
                    Image(systemName: "checkmark").font(.system(size: 9, weight: .heavy)).foregroundStyle(Theme.onAccent)
                } else {
                    Circle().fill(Theme.onAccent).frame(width: 6, height: 6)
                }
            }
        }
        .frame(width: 16, height: 16)
        .padding(.top, 2)
    }

    private func toggle(_ value: String) {
        if multi {
            if picked.contains(value) { picked.remove(value) } else { picked.insert(value) }
        } else {
            picked = [value]
            otherOn = false
            otherFocused = false
        }
    }

    private func chooseOther() {
        otherOn = true
        if !multi { picked = [] }
    }

    private func submit() {
        let answer = Self.answer(for: field, picked: picked, other: otherOn ? trimmedOther : nil)
        resolve([field.name: answer.value], answer.summary)
    }

    /// The value the server receives and the one-line summary the transcript keeps; `other` is the
    /// typed answer when "Other…" is chosen.
    static func answer(for field: InputFieldSpec, picked: Set<String>, other: String?) -> (value: JSONValue, summary: String) {
        let chosen = field.options.filter { picked.contains($0.value) }
        let extra = other.map { [$0] } ?? []
        let value: JSONValue = field.type == .multiselect
            ? .array((chosen.map(\.value) + extra).map(JSONValue.string))
            : .string(other ?? chosen.first?.value ?? "")
        return (value, (chosen.map(\.label) + extra).joined(separator: ", "))
    }
}

private struct OptionSurface: ViewModifier {
    let selected: Bool

    func body(content: Content) -> some View {
        content
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(selected ? Theme.accentSurface : Theme.fill, in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(selected ? Theme.accent : .clear))
    }
}
