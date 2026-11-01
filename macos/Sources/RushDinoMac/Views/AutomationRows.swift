import RushDinoCore
import SwiftUI

struct AutomationRow: View {
    let job: CronJob
    let runs: [CronRun]
    let selected: Bool
    let gate: AutomationGate
    let resuming: Bool
    let select: () -> Void
    let resume: () -> Void
    @State private var hovering = false

    private var running: Bool { job.enabled && runs.first?.outcome == .running }

    var body: some View {
        HStack(spacing: 12) {
            Button(action: select) {
                HStack(spacing: 12) {
                    statusMark.frame(width: 12)
                    VStack(alignment: .leading, spacing: 2) {
                        HStack(spacing: 8) {
                            Text(job.name)
                                .font(.system(size: 13.5, weight: .medium))
                                .foregroundStyle(Theme.text)
                                .lineLimit(1)
                            if let pause = AutomationPause(job) { PausePill(pause: pause) }
                        }
                        Text([job.scheduleSentence, job.timezone].compactMap { $0 }.joined(separator: " · "))
                            .font(.system(size: 12))
                            .foregroundStyle(Theme.textSubtle)
                            .lineLimit(1)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    VStack(alignment: .trailing, spacing: 7) {
                        nextRun
                        RunDots(runs: runs)
                    }
                    .frame(width: 88, alignment: .trailing)
                }
                .multilineTextAlignment(.leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(selected ? .isSelected : [])
            Group {
                if !job.enabled {
                    Button("Resume", action: resume)
                        .buttonStyle(AutomationButtonStyle(kind: job.health.autoPaused ? .tint : .soft))
                        .fixedSize()
                        .disabled(resuming)
                }
            }
            .frame(width: 76, alignment: .trailing)
        }
        .padding(10)
        .frame(minHeight: 60)
        .background(selected ? Theme.selection : hovering ? Theme.hover : .clear, in: RoundedRectangle(cornerRadius: 10))
        .padding(.horizontal, -10)
        .onHover { hovering = $0 }
    }

    @ViewBuilder private var statusMark: some View {
        if running {
            Circle().fill(Theme.accent).frame(width: 7, height: 7)
        } else if let pause = AutomationPause(job) {
            switch pause.tone {
            case .danger: Circle().fill(Theme.danger).frame(width: 7, height: 7)
            case .attention: Circle().fill(Theme.attentionFill).frame(width: 7, height: 7)
            default: Circle().strokeBorder(Theme.textSubtle, lineWidth: 1.25).frame(width: 7, height: 7)
            }
        } else {
            Circle().fill(Tone.success.mark).frame(width: 7, height: 7)
        }
    }

    @ViewBuilder private var nextRun: some View {
        if running {
            Text("Running").font(.system(size: 12.5)).foregroundStyle(Theme.accentText)
        } else if !job.enabled {
            Text("Not scheduled").font(.system(size: 12)).foregroundStyle(Theme.textSubtle)
        } else if gate != .open {
            Text("Won’t fire").font(.system(size: 12.5)).foregroundStyle(Theme.attention)
        } else {
            Text(AutomationDates.relative(job.nextRunAt) ?? "—").font(.system(size: 12.5)).foregroundStyle(Theme.textMuted)
        }
    }
}

struct PausePill: View {
    let pause: AutomationPause

    var body: some View {
        Text(pause.label)
            .font(.system(size: 11, weight: .medium))
            .foregroundStyle(pause.tone == .neutral ? Theme.textMuted : pause.tone.text)
            .padding(.horizontal, 7)
            .frame(height: 19)
            .background(
                pause.tone == .danger ? Theme.danger.opacity(0.12) : pause.tone == .attention ? Theme.attentionSurface : Theme.fill,
                in: Capsule()
            )
            .fixedSize()
    }
}

/// The outcome of the last seven runs, oldest first.
private struct RunDots: View {
    let runs: [CronRun]

    var body: some View {
        HStack(spacing: 4) {
            ForEach(Array(runs.prefix(7).reversed())) { run in
                Circle().fill(color(run.outcome)).frame(width: 6, height: 6)
            }
        }
        .accessibilityLabel("Outcome of the last \(min(runs.count, 7)) runs")
    }

    private func color(_ outcome: CronRun.Outcome) -> Color {
        switch outcome {
        case .ok: Tone.success.mark
        case .failed: Theme.danger
        case .blocked: Theme.attentionFill
        case .running: Theme.accent
        }
    }
}

/// Soft (`fill`) or tint (`selection`, bolder) button used on automations.
struct AutomationButtonStyle: ButtonStyle {
    enum Kind { case soft, tint }

    let kind: Kind

    func makeBody(configuration: Configuration) -> some View {
        AutomationButton(configuration: configuration, kind: kind)
    }
}

private struct AutomationButton: View {
    let configuration: ButtonStyleConfiguration
    let kind: AutomationButtonStyle.Kind
    @Environment(\.isEnabled) private var isEnabled
    @State private var hovering = false

    var body: some View {
        configuration.label
            .labelStyle(CompactLabelStyle())
            .font(.system(size: 12.5, weight: kind == .tint ? .semibold : .medium))
            .foregroundStyle(Theme.text)
            .padding(.horizontal, 11)
            .frame(height: 28)
            .background(
                (kind == .tint ? Theme.selection : Theme.fill).opacity(configuration.isPressed ? 0.7 : hovering ? 0.85 : 1),
                in: RoundedRectangle(cornerRadius: 7)
            )
            .opacity(isEnabled ? 1 : 0.45)
            .contentShape(RoundedRectangle(cornerRadius: 7))
            .onHover { hovering = $0 }
    }
}

private struct CompactLabelStyle: LabelStyle {
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 6) {
            configuration.icon.font(.system(size: 11)).foregroundStyle(Theme.icon)
            configuration.title
        }
    }
}
