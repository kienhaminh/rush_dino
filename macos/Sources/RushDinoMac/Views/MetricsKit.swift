import Charts
import SwiftUI

/// A row of equal-width columns separated by `spacing`; each child fills its column.
struct Columns<Content: View>: View {
    var spacing: CGFloat = 36
    var alignment: VerticalAlignment = .top
    @ViewBuilder let content: Content

    var body: some View {
        HStack(alignment: alignment, spacing: spacing) {
            Group(subviews: content) { items in
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    item.frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
    }
}

/// A line chart of a value over time with no axes, stretched to its column.
struct Sparkline: View {
    let values: [Double]
    let color: Color

    var body: some View {
        GeometryReader { geometry in
            let high = values.max() ?? 0
            let low = values.min() ?? 0
            let span = high - low
            Path { path in
                for (index, value) in values.enumerated() {
                    let x = values.count > 1 ? geometry.size.width * CGFloat(index) / CGFloat(values.count - 1) : 0
                    let y = geometry.size.height - 3 - CGFloat(span > 0 ? (value - low) / span : 0) * (geometry.size.height - 8)
                    if index == 0 { path.move(to: CGPoint(x: x, y: y)) } else { path.addLine(to: CGPoint(x: x, y: y)) }
                }
            }
            .stroke(color, style: StrokeStyle(lineWidth: 1.5, lineJoin: .round))
        }
        .frame(height: 26)
        .accessibilityHidden(true)
    }
}

/// A headline figure: label, large value, mono caption and an optional sparkline.
struct HeadlineStat: View {
    let label: String
    let value: String
    var caption: String?
    var spark: [Double]?
    var sparkColor: Color = Theme.Series.indigo

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(label)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(Theme.textSubtle)
            Text(value)
                .font(.system(size: 28, weight: .semibold))
                .tracking(-0.7)
                .monospacedDigit()
                .lineLimit(1)
                .minimumScaleFactor(0.6)
                .padding(.top, 4)
                .padding(.bottom, 2)
            Text(caption ?? " ")
                .font(.system(size: 11.5, design: .monospaced))
                .foregroundStyle(Theme.textSubtle)
                .lineLimit(1)
                .help(caption ?? "")
            if let spark, spark.count > 1 {
                Sparkline(values: spark, color: sparkColor).padding(.top, 8)
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }
}

/// A secondary figure on the row under the headlines: label, value and a small unit or note.
struct MinorStat: View {
    let label: String
    let value: String
    var note: String?
    var tone: Tone?
    var dot: Color?
    /// The note sits on its own line under the value.
    var stacked = false

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(label).font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
            HStack(alignment: .firstTextBaseline, spacing: 4) {
                if let dot { Circle().fill(dot).frame(width: 7, height: 7).alignmentGuide(.firstTextBaseline) { $0[.bottom] - 1 }.padding(.trailing, 3) }
                Text(value)
                    .font(.system(size: 16, weight: .semibold))
                    .monospacedDigit()
                    .lineLimit(1)
                    .fixedSize()
                    .foregroundStyle(tone?.text ?? Theme.text)
                if let note, !stacked {
                    Text(note).font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle).lineLimit(1)
                }
            }
            if let note, stacked {
                Text(note).font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle).lineLimit(1).padding(.leading, dot == nil ? 0 : 14)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// Heading above a chart or a list of rows: a semibold title, an optional muted caption.
struct SectionHeading: View {
    let title: String
    var caption: String?
    var topPadding: CGFloat = 0

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(title).font(.system(size: Theme.secondary, weight: .semibold))
            if let caption {
                Text(caption).font(.system(size: 11.5)).foregroundStyle(Theme.textSubtle)
            }
        }
        .padding(.top, topPadding)
        .padding(.bottom, 6)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }
}

/// Label on the left, value on the right, in a list of rows.
struct LabelValueRow: View {
    let label: String
    let value: String
    var tone: Tone?
    var swatch: Color?

    var body: some View {
        HStack(spacing: 10) {
            if let swatch { RoundedRectangle(cornerRadius: 2).fill(swatch).frame(width: 8, height: 8) }
            Text(label).lineLimit(1)
            Spacer(minLength: 8)
            Text(value)
                .fontWeight(.medium)
                .monospacedDigit()
                .foregroundStyle(tone?.text ?? Theme.text)
        }
        .font(.system(size: Theme.secondary))
        .foregroundStyle(Theme.textMuted)
        .frame(minHeight: 27)
        .accessibilityElement(children: .combine)
    }
}

/// A small muted line under a row ("2 calls · 12K tokens").
struct RowNote: View {
    let text: String
    var tone: Tone?

    var body: some View {
        Text(text)
            .font(.system(size: 12))
            .lineSpacing(1)
            .foregroundStyle(tone?.text ?? Theme.textSubtle)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.top, -2)
            .padding(.bottom, 8)
    }
}

/// Colour key for a chart, on one line.
struct ChartLegend: View {
    let items: [(String, Color)]

    var body: some View {
        HStack(spacing: 14) {
            ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                HStack(spacing: 6) {
                    RoundedRectangle(cornerRadius: 2).fill(item.1).frame(width: 8, height: 8)
                    Text(item.0)
                }
            }
        }
        .font(.system(size: 11.5))
        .foregroundStyle(Theme.textSubtle)
        .padding(.bottom, 6)
        .accessibilityHidden(true)
    }
}

enum ChartScale {
    /// The smallest "round" number (a step times a power of ten) that is at least `value`.
    static func nice(_ value: Double, steps: [Double] = [1, 2, 4, 5, 10]) -> Double {
        guard value > 0 else { return 1 }
        let magnitude = pow(10, floor(log10(value)))
        return steps.map { $0 * magnitude }.first { $0 >= value } ?? 10 * magnitude
    }
}

extension View {
    /// Dashed horizontal grid with the value labels at the trailing edge, and a quiet time axis.
    /// The value axis runs from 0 to `yMax` with a line at the middle.
    func quietChartAxes(
        yMax: Double, timeFormat: Date.FormatStyle? = nil,
        valueFormat: @escaping (Double) -> String = { $0.formatted() }
    ) -> some View {
        self
            .chartYScale(domain: 0...yMax)
            .chartYAxis {
                AxisMarks(position: .trailing, values: [0, yMax / 2, yMax]) { value in
                    AxisGridLine(stroke: StrokeStyle(lineWidth: 1, dash: [2, 4])).foregroundStyle(Theme.border)
                    AxisValueLabel {
                        if let number = value.as(Double.self) {
                            Text(valueFormat(number)).font(.system(size: 10.5)).foregroundStyle(Theme.textSubtle)
                        }
                    }
                }
            }
            .chartXAxis {
                AxisMarks(values: .automatic(desiredCount: 7)) { value in
                    AxisValueLabel {
                        if let date = value.as(Date.self), let timeFormat {
                            Text(date, format: timeFormat).font(.system(size: 10.5)).foregroundStyle(Theme.textSubtle)
                        }
                    }
                }
            }
            .chartLegend(.hidden)
    }
}

/// Top-aligned columns whose widths follow `weights`.
struct WeightedColumns: Layout {
    let weights: [CGFloat]
    var spacing: CGFloat = 28

    private func widths(_ total: CGFloat, _ count: Int) -> [CGFloat] {
        let used = Array(weights.prefix(count))
        let share = max(total - spacing * CGFloat(max(count - 1, 0)), 0) / max(used.reduce(0, +), 1)
        return used.map { $0 * share }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let total = proposal.width ?? 600
        let columns = widths(total, subviews.count)
        let height = zip(subviews, columns).map { $0.sizeThatFits(ProposedViewSize(width: $1, height: nil)).height }.max() ?? 0
        return CGSize(width: total, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX
        for (subview, width) in zip(subviews, widths(bounds.width, subviews.count)) {
            subview.place(at: CGPoint(x: x, y: bounds.minY), anchor: .topLeading, proposal: ProposedViewSize(width: width, height: nil))
            x += width + spacing
        }
    }
}
