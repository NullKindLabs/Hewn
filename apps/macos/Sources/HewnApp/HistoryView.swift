import SwiftUI

/// Dedicated local Dictation History destination. Operates only on the existing opt-in local
/// store: transcript text and source app name, never audio. New opt-ins keep seven days by
/// default; legacy opted-in users keep existing entries until they choose otherwise.
struct HistoryView: View {
    @ObservedObject var state: AppState
    @State private var searchText = ""
    @State private var expandedIds: Set<String> = []
    @State private var showClearConfirmation = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                header
                if !state.appSettings.saveHistory {
                    historyOffState
                } else if state.history.isEmpty {
                    emptyState
                } else {
                    searchBar
                    let groups = groupedEntries
                    if groups.isEmpty {
                        noMatchesState
                    } else {
                        ForEach(groups) { group in
                            daySection(group)
                        }
                    }
                    clearAllRow
                }
            }
            .frame(maxWidth: 820, alignment: .leading)
            .padding(.horizontal, 28)
            .padding(.vertical, 24)
        }
        .alert("Clear all dictation history?", isPresented: $showClearConfirmation) {
            Button("Clear All", role: .destructive) {
                expandedIds.removeAll()
                state.clearHistory()
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("This permanently deletes every saved transcript on this Mac. It cannot be undone.")
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("History")
                .font(.system(size: 28, weight: .semibold))
                .tracking(-0.5)
            Text("Completed dictations kept locally on this Mac. Transcript text and source app only — audio is never saved.")
                .font(.system(size: 13.5))
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 8) {
                StatusBadge(
                    text: state.appSettings.saveHistory
                        ? (state.appSettings.effectiveHistoryRetention == .sevenDays ? "Kept 7 days" : "Kept until deleted")
                        : "History off",
                    tone: state.appSettings.saveHistory ? .accent : .neutral
                )
                if state.appSettings.saveHistory {
                    Text("\(state.history.count) saved")
                        .font(.system(size: 11.5))
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.top, 2)
        }
    }

    private var historyOffState: some View {
        GlassCard(cornerRadius: 14) {
            VStack(alignment: .leading, spacing: 12) {
                Label("Dictation history is off", systemImage: "clock.arrow.circlepath")
                    .font(.system(size: 14, weight: .semibold))
                Text("Turn it on to keep a searchable local record of completed dictations. New opt-ins keep history for seven days by default; you can choose Keep all, delete individual entries, or clear everything.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                Text("Only transcript text and the source app name are stored. Audio is never saved, cancelled sessions are never stored, and nothing is written before you opt in.")
                    .font(.system(size: 12))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                HStack(spacing: 10) {
                    HewnPrimaryButton("Turn on 7-day history") {
                        state.setSaveHistory(true)
                    }
                    Button("Open Privacy settings") {
                        state.settingsTab = .privacy
                        state.destination = .settings
                    }
                    .controlSize(.small)
                }
            }
        }
    }

    private var emptyState: some View {
        GlassCard(cornerRadius: 14) {
            VStack(alignment: .leading, spacing: 10) {
                Label("No saved dictations yet", systemImage: "text.quote")
                    .font(.system(size: 14, weight: .semibold))
                Text("Completed dictations appear here automatically — including hands-free recordings, clipboard fallbacks and approved Review inserts. Cancelled sessions are never saved.")
                    .font(.system(size: 12.5))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                HewnPrimaryButton("Go to Dictation") {
                    state.destination = .dictation
                }
                .controlSize(.small)
            }
        }
    }

    private var searchBar: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass")
                .foregroundStyle(.secondary)
            TextField("Search transcripts or source apps", text: $searchText)
                .textFieldStyle(.roundedBorder)
                .accessibilityLabel("Search history transcripts or source apps")
            if !searchText.isEmpty {
                Button("Clear") { searchText = "" }
                    .controlSize(.small)
            }
        }
    }

    private var noMatchesState: some View {
        GlassCard(cornerRadius: 14) {
            HStack(spacing: 12) {
                Image(systemName: "magnifyingglass")
                    .foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 2) {
                    Text("No matching dictations")
                        .font(.system(size: 13.5, weight: .semibold))
                    Text("Nothing in the saved transcripts or source app names matches “\(searchText)”.")
                        .font(.system(size: 12))
                        .foregroundStyle(.secondary)
                }
                Spacer()
                Button("Clear search") { searchText = "" }
                    .controlSize(.small)
            }
        }
    }

    private var groupedEntries: [HistoryDayGroup] {
        HistoryQuery.groupedByDay(HistoryQuery.filter(state.history, search: searchText))
    }

    private func daySection(_ group: HistoryDayGroup) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(HistoryQuery.dayTitle(group.day))
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(.secondary)
                .textCase(.uppercase)
                .tracking(0.6)
            GlassCard(cornerRadius: 14) {
                VStack(spacing: 0) {
                    ForEach(group.entries) { entry in
                        historyRow(entry)
                        if entry.id != group.entries.last?.id {
                            Divider().opacity(0.30)
                        }
                    }
                }
            }
        }
    }

    private func historyRow(_ entry: HistoryEntry) -> some View {
        let expanded = expandedIds.contains(entry.id)
        let appLabel: String = {
            if let app = entry.appName?.trimmingCharacters(in: .whitespacesAndNewlines), !app.isEmpty {
                return app
            }
            return "Unknown source"
        }()
        let timestamp = Date(timeIntervalSince1970: TimeInterval(entry.createdAtUnix))
            .formatted(date: .omitted, time: .shortened)
        let limit: Int? = expanded ? nil : 2

        return VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .top, spacing: 10) {
                VStack(alignment: .leading, spacing: 5) {
                    Text(entry.text)
                        .font(.system(size: 13.5))
                        .lineLimit(limit)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                    HStack(spacing: 6) {
                        Text(appLabel)
                        Text("·")
                        Text(timestamp)
                    }
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
                }
                Spacer(minLength: 8)
                HStack(spacing: 6) {
                    Button(expanded ? "Collapse" : "Read") {
                        if expanded {
                            expandedIds.remove(entry.id)
                        } else {
                            expandedIds.insert(entry.id)
                        }
                    }
                    .controlSize(.small)
                    .accessibilityLabel(Text(expanded ? "Collapse transcript" : "Read full transcript"))
                    Button("Copy") {
                        state.copyTextExplicit(entry.text)
                    }
                    .controlSize(.small)
                    .accessibilityLabel(Text("Copy transcript from \(appLabel)"))
                    Button(role: .destructive) {
                        expandedIds.remove(entry.id)
                        state.deleteHistoryEntry(entry.id)
                    } label: {
                        Image(systemName: "trash")
                    }
                    .controlSize(.small)
                    .help("Delete this saved transcript")
                    .accessibilityLabel(Text("Delete transcript from \(appLabel)"))
                }
            }
        }
        .padding(.vertical, 9)
    }

    private var clearAllRow: some View {
        HStack(spacing: 10) {
            Text(state.appSettings.effectiveHistoryRetention == .sevenDays
                 ? "Saved transcripts are deleted automatically after seven days."
                 : "Saved transcripts stay until you delete them or turn history off.")
                .font(.system(size: 11.5))
                .foregroundStyle(.secondary)
            Spacer()
            Button(role: .destructive) {
                showClearConfirmation = true
            } label: {
                Text("Clear all history…")
            }
            .controlSize(.small)
        }
    }
}
