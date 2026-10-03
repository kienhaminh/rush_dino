import RushDinoCore
import SwiftUI

enum ProjectTab: String, CaseIterable, Identifiable {
    case overview = "Overview"
    case plans = "Plans"
    case library = "Library"
    case activity = "Activity"

    var id: String { rawValue }
}

/// Text tabs with the active one on a `selection` tint.
struct ProjectTabBar: View {
    @Binding var selection: ProjectTab
    var counts: [ProjectTab: Int] = [:]

    var body: some View {
        HStack(spacing: 2) {
            ForEach(ProjectTab.allCases) { tab in
                TabButton(title: tab.rawValue, count: counts[tab], selected: tab == selection) { selection = tab }
            }
        }
    }
}

private struct TabButton: View {
    let title: String
    let count: Int?
    let selected: Bool
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                Text(title)
                if let count, count > 0 {
                    Text("\(count)").foregroundStyle(Theme.textSubtle).fontWeight(.regular)
                }
            }
            .font(.system(size: 12.5, weight: .medium))
            .foregroundStyle(selected || hovering ? Theme.text : Theme.textSubtle)
            .padding(.horizontal, 10)
            .frame(height: 28)
            .background(selected ? Theme.selection : .clear, in: RoundedRectangle(cornerRadius: 7))
            .contentShape(RoundedRectangle(cornerRadius: 7))
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

/// Section heading: a title, a muted count and trailing controls.
struct PageSectionHeader<Trailing: View>: View {
    let title: String
    var count: Int?
    var note: String?
    @ViewBuilder var trailing: Trailing

    var body: some View {
        HStack(spacing: 8) {
            Text(title).font(.system(size: Theme.secondary, weight: .semibold))
            if let count {
                Text("\(count)").font(.system(size: Theme.secondary)).foregroundStyle(Theme.textSubtle)
            }
            if let note {
                Text(note).font(.system(size: Theme.secondary)).foregroundStyle(Theme.textSubtle)
            }
            Spacer(minLength: 8)
            trailing
        }
        .frame(minHeight: 24)
        .accessibilityAddTraits(.isHeader)
    }
}

extension PageSectionHeader where Trailing == EmptyView {
    init(_ title: String, count: Int? = nil, note: String? = nil) {
        self.init(title: title, count: count, note: note) { EmptyView() }
    }
}

extension PageSectionHeader {
    init(_ title: String, count: Int? = nil, note: String? = nil, @ViewBuilder trailing: () -> Trailing) {
        self.init(title: title, count: count, note: note, trailing: trailing)
    }
}

/// A list row that tints under the pointer and runs into its neighbours' padding.
struct HoverRow<Content: View>: View {
    var action: (() -> Void)?
    @ViewBuilder var content: Content
    @State private var hovering = false

    var body: some View {
        let row = content
            .padding(.horizontal, 8)
            .padding(.vertical, 10)
            .background(hovering && action != nil ? Theme.hover : .clear, in: RoundedRectangle(cornerRadius: 10))
            .contentShape(RoundedRectangle(cornerRadius: 10))
            .padding(.horizontal, -8)
            .onHover { hovering = $0 }
        if let action {
            Button(action: action) { row }.buttonStyle(.plain)
        } else {
            row
        }
    }
}

/// Borderless tinted label, e.g. "Awaiting approval" or "Drift ×1".
struct TagLabel: View {
    let text: String
    var tone: Tone = .neutral

    var body: some View {
        Text(text)
            .font(.system(size: 11.5, weight: .semibold))
            .foregroundStyle(tone.text)
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(tone == .danger ? Theme.danger.opacity(0.12) : tone.surface, in: Capsule())
    }
}

/// Small grey chip, e.g. the Spec a plan follows.
struct ChipLabel: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 11))
            .foregroundStyle(Theme.textMuted)
            .padding(.horizontal, 6)
            .frame(height: 18)
            .background(Theme.fill, in: RoundedRectangle(cornerRadius: 5))
    }
}

/// Search field on a `fill` face, as in the page filter bars.
struct SearchPill: View {
    let prompt: String
    @Binding var text: String

    var body: some View {
        HStack(spacing: 7) {
            Image(systemName: "magnifyingglass").font(.system(size: 11)).foregroundStyle(Theme.textSubtle)
            TextField(prompt, text: $text)
                .textFieldStyle(.plain)
                .font(.system(size: 12.5))
        }
        .padding(.horizontal, 10)
        .frame(width: 200, height: 28)
        .background(Theme.fill, in: RoundedRectangle(cornerRadius: 7))
        .accessibilityLabel(prompt)
    }
}

/// Centred empty state: icon, title and one explanatory line.
struct EmptyNote: View {
    let symbol: String
    let title: String
    let message: String

    var body: some View {
        VStack(spacing: 8) {
            Image(systemName: symbol)
                .font(.system(size: 24, weight: .light))
                .foregroundStyle(Theme.textSubtle)
            Text(title).font(.system(size: 14, weight: .semibold))
            Text(message)
                .font(.system(size: Theme.secondary))
                .foregroundStyle(Theme.textMuted)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 380)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 56)
    }
}

/// Thin proportional track on a `selection` bar.
struct UsageTrack: View {
    let fraction: Double
    var tone: Color = Theme.textMuted

    var body: some View {
        GeometryReader { geometry in
            ZStack(alignment: .leading) {
                Capsule().fill(Theme.selection)
                Capsule().fill(tone).frame(width: geometry.size.width * min(max(fraction, 0), 1))
            }
        }
        .frame(height: 4)
        .accessibilityElement()
        .accessibilityValue(Text(min(max(fraction, 0), 1), format: .percent.precision(.fractionLength(0))))
    }
}

/// Status of a plan or run as a mark; `running` spins.
struct StateMark: View {
    enum Kind { case running, waiting, completed, failed, draft }

    let kind: Kind

    var body: some View {
        switch kind {
        case .running:
            ProgressView().controlSize(.mini).frame(width: 16, height: 16)
        case .waiting:
            Image(systemName: "exclamationmark.circle").foregroundStyle(Theme.attentionFill).frame(width: 16, height: 16)
        case .completed:
            Image(systemName: "checkmark.circle").foregroundStyle(Tone.success.mark).frame(width: 16, height: 16)
        case .failed:
            Image(systemName: "xmark.circle").foregroundStyle(Theme.danger).frame(width: 16, height: 16)
        case .draft:
            Image(systemName: "circle").foregroundStyle(Theme.textSubtle).frame(width: 16, height: 16)
        }
    }
}

/// Small coloured dot beside a status label.
struct StateDot: View {
    let kind: StateMark.Kind

    var body: some View {
        switch kind {
        case .draft: Circle().strokeBorder(Theme.textSubtle, lineWidth: 1.25).frame(width: 6, height: 6)
        default: Circle().fill(color).frame(width: 6, height: 6)
        }
    }

    private var color: Color {
        switch kind {
        case .running: Theme.accent
        case .waiting: Theme.attentionFill
        case .completed: Tone.success.mark
        case .failed: Theme.danger
        case .draft: Theme.textSubtle
        }
    }
}

enum ProjectState {
    static func kind(plan state: String) -> StateMark.Kind {
        switch state.lowercased() {
        case "executing", "running", "pending", "sending": .running
        case "waiting_for_input", "awaiting_approval", "awaiting_input": .waiting
        case "completed", "succeeded", "verified", "done": .completed
        case "failed", "cancelled", "blocked", "aborted": .failed
        default: .draft
        }
    }

    static func kind(run state: String) -> StateMark.Kind {
        switch state.lowercased() {
        case "queued", "running": .running
        case "awaiting_input", "awaiting_approval", "blocked": .waiting
        case "completed": .completed
        case "failed", "aborted", "cancelled": .failed
        default: .draft
        }
    }

    static func label(_ state: String) -> String {
        let text = state.replacingOccurrences(of: "_", with: " ")
        return text.prefix(1).uppercased() + text.dropFirst()
    }
}

enum PlanBucket: CaseIterable {
    case running, draft, completed, failed

    init?(state: String) {
        switch ProjectState.kind(plan: state) {
        case .running, .waiting: self = .running
        case .completed: self = .completed
        case .failed: self = .failed
        case .draft:
            switch state.lowercased() {
            case "draft", "queued": self = .draft
            default: return nil
            }
        }
    }

    var title: String {
        switch self {
        case .running: "Running"
        case .draft: "Draft"
        case .completed: "Completed"
        case .failed: "Failed"
        }
    }
}

enum Stamp {
    private static let parser: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime]
        return formatter
    }()
    private static let fractional: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter
    }()

    static func date(_ iso: String?) -> Date? {
        guard let iso else { return nil }
        return parser.date(from: iso) ?? fractional.date(from: iso)
    }

    /// "12 min ago", "3 h ago", "Yesterday", then "30 Sep".
    static func relative(_ iso: String?, now: Date = Date()) -> String {
        guard let date = date(iso) else { return "" }
        let seconds = now.timeIntervalSince(date)
        if seconds < 60 { return "just now" }
        if seconds < 3600 { return "\(Int(seconds / 60)) min ago" }
        let calendar = Calendar.current
        if calendar.isDate(date, inSameDayAs: now) { return "\(Int(seconds / 3600)) h ago" }
        if calendar.isDateInYesterday(date) { return "Yesterday" }
        return date.formatted(.dateTime.day().month(.abbreviated))
    }

    /// Group heading of a run: "Today", "Yesterday", then "29 Sep".
    static func day(_ iso: String?, now: Date = Date()) -> String {
        guard let date = date(iso) else { return "Earlier" }
        let calendar = Calendar.current
        if calendar.isDate(date, inSameDayAs: now) { return "Today" }
        if calendar.isDateInYesterday(date) { return "Yesterday" }
        return date.formatted(.dateTime.day().month(.abbreviated))
    }

    static func clock(_ iso: String?) -> String {
        date(iso).map { $0.formatted(date: .omitted, time: .shortened) } ?? ""
    }

    /// "12.8 s", "12 min", "2m 36s" between two timestamps; "—" while open.
    static func duration(from start: String?, to end: String?) -> String {
        guard let a = date(start), let b = date(end) else { return "—" }
        let seconds = max(b.timeIntervalSince(a), 0)
        if seconds < 10 { return String(format: "%.1f s", seconds) }
        if seconds < 60 { return "\(Int(seconds)) s" }
        if seconds < 600 { return "\(Int(seconds) / 60)m \(Int(seconds) % 60)s" }
        return "\(Int(seconds) / 60) min"
    }
}
