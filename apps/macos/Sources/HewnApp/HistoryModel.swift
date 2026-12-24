import Foundation

struct HistoryDayGroup: Equatable, Identifiable {
    let day: Date
    let entries: [HistoryEntry]

    var id: Date { day }
}

/// Accepts revisioned history snapshots in order. A slower background append snapshot that
/// arrives after a newer clear/delete/retention snapshot is ignored rather than reviving old UI.
struct HistoryRevisionGate: Equatable, Sendable {
    private(set) var lastApplied: UInt64 = 0

    mutating func accept(revision: UInt64) -> Bool {
        guard revision >= lastApplied else { return false }
        lastApplied = revision
        return true
    }

    mutating func reset() {
        lastApplied = 0
    }
}

/// Pure search and date-grouping helpers for the dedicated History destination.
enum HistoryQuery {
    static func filter(_ entries: [HistoryEntry], search: String) -> [HistoryEntry] {
        let query = search.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !query.isEmpty else { return entries }
        return entries.filter { entry in
            let transcript = entry.text.lowercased()
            let source = (entry.appName ?? "").lowercased()
            return transcript.contains(query) || source.contains(query)
        }
    }

    /// Newest first, grouped by local calendar day; entries within a day are newest first.
    static func groupedByDay(
        _ entries: [HistoryEntry],
        calendar: Calendar = .current
    ) -> [HistoryDayGroup] {
        let sorted = entries.sorted { lhs, rhs in
            if lhs.createdAtUnix != rhs.createdAtUnix { return lhs.createdAtUnix > rhs.createdAtUnix }
            return lhs.id > rhs.id
        }
        var order: [Date] = []
        var buckets: [Date: [HistoryEntry]] = [:]
        for entry in sorted {
            let day = calendar.startOfDay(for: Date(timeIntervalSince1970: TimeInterval(entry.createdAtUnix)))
            if buckets[day] == nil {
                order.append(day)
            }
            buckets[day, default: []].append(entry)
        }
        return order.map { HistoryDayGroup(day: $0, entries: buckets[$0] ?? []) }
    }

    static func dayTitle(_ day: Date, calendar: Calendar = .current, now: Date = Date()) -> String {
        if calendar.isDate(day, inSameDayAs: now) { return "Today" }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now),
           calendar.isDate(day, inSameDayAs: yesterday) {
            return "Yesterday"
        }
        return day.formatted(date: .long, time: .omitted)
    }
}
