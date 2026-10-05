import Foundation

/// Parses the server's RFC 3339 timestamps and formats dates for display.
public enum ServerDate {
    public enum Fraction: Sendable {
        /// Accepts timestamps with or without fractional seconds and keeps them.
        case optional
        /// Drops any fractional seconds before parsing, so the date is whole seconds.
        case dropped
        /// Accepts only timestamps without fractional seconds.
        case rejected
    }

    private static let whole = ISO8601DateFormatter()
    private static let fractional: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter
    }()

    public static func parse(_ text: String?, fraction: Fraction = .optional) -> Date? {
        guard let text else { return nil }
        switch fraction {
        case .optional:
            return fractional.date(from: text) ?? whole.date(from: text)
        case .dropped:
            return whole.date(from: text.replacingOccurrences(of: #"\.\d+"#, with: "", options: .regularExpression))
        case .rejected:
            return whole.date(from: text)
        }
    }

    /// RFC 3339 in UTC with whole seconds.
    public static func string(from date: Date) -> String {
        whole.string(from: date)
    }

    /// "2026-09-28" in UTC.
    public static func utcDay(_ date: Date) -> String {
        date.formatted(.iso8601.year().month().day().dateSeparator(.dash))
    }

    /// A fixed-format parser for local-time bucket keys such as "yyyy-MM-dd".
    public static func localParser(_ format: String) -> DateFormatter {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = .current
        formatter.dateFormat = format
        return formatter
    }

    public static func time(_ date: Date) -> String {
        date.formatted(date: .omitted, time: .shortened)
    }

    public static func dayMonth(_ date: Date) -> String {
        date.formatted(.dateTime.day().month(.abbreviated))
    }

    public static func dayMonthYear(_ date: Date) -> String {
        date.formatted(.dateTime.day().month(.abbreviated).year())
    }

    public static func dateTime(_ date: Date) -> String {
        date.formatted(date: .abbreviated, time: .shortened)
    }
}
