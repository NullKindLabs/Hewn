import SwiftUI
import Translation

/// Translates a Review draft between any two languages on this Mac: with Afterquill's translation
/// model when it is installed, otherwise with Apple Translation on macOS 26 and later.
struct DraftTranslation: View {
    let state: AppState
    /// Fixed when the sheet opens. A rewrite finishing behind the sheet must not change the draft
    /// next to a translation of the old one.
    @State private var text: String
    let hint: String
    private let usesLocalModel: Bool
    @Environment(\.dismiss) private var dismiss
    /// Language identifiers. Empty until loaded, or when neither engine is available.
    @State private var languages: [String] = []
    @State private var source: String?
    @State private var target: String?
    @State private var result = ""
    @State private var message = "Checking languages…"
    @State private var busy = false

    init(state: AppState, text: String, hint: String) {
        self.state = state
        _text = State(initialValue: text)
        self.hint = hint
        usesLocalModel = state.hasTranslationModel
    }

    @available(macOS 26, *)
    nonisolated private static func appleLanguages() async -> [String] {
        await LanguageAvailability().supportedLanguages.map(\.minimalIdentifier)
    }

    private func name(_ id: String) -> String {
        SpokenLanguage(rawValue: id)?.displayName ?? Locale.current.localizedString(forIdentifier: id) ?? id
    }

    private var ready: String {
        usesLocalModel ? "Runs on this Mac with the local translation model." : "Choose two languages downloaded on this Mac."
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Translate draft").font(.title2.bold())
            HStack {
                picker("From", selection: $source)
                picker("To", selection: $target)
            }.disabled(busy)
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    Text(text).quietInk()
                    if !result.isEmpty {
                        Divider()
                        Text(result).font(.title3)
                    }
                }.textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
            }.frame(height: 190)
            Text(message).font(.callout).quietInk().fixedSize(horizontal: false, vertical: true)
            HStack {
                Button("Close") { dismiss() }.keyboardShortcut(.cancelAction)
                Spacer()
                if result.isEmpty {
                    Button(busy ? "Translating…" : "Translate") { busy = true }
                        .disabled(busy || source == nil || target == nil || source == target)
                        .keyboardShortcut(.defaultAction)
                } else {
                    Button("Copy") { state.copyReviewText(result) }
                    Button("Insert") {
                        dismiss()
                        state.commitReviewText(result)
                    }
                }
            }
        }
        .padding(24).frame(width: 540)
        .task { await loadLanguages() }
        .task(id: busy) {
            guard busy, let source, let target else { return }
            defer { busy = false }
            await translate(from: source, to: target)
        }
        .onDisappear { if busy && usesLocalModel { state.cancelDraftTranslation() } }
    }

    private func loadLanguages() async {
        if usesLocalModel {
            languages = SpokenLanguage.allCases.filter { $0 != .auto }.map(\.rawValue)
        } else if #available(macOS 26, *) {
            languages = await Self.appleLanguages()
        }
        languages.sort { name($0) < name($1) }
        source = languages.first { $0 == hint } ?? languages.first { $0.hasPrefix("\(hint)-") }
        if source != nil && source != "en" { target = languages.first { $0 == "en" } }
        if languages.isEmpty {
            message = "To translate drafts, download the local translation model in Settings → Local models."
        } else if !usesLocalModel, source == nil, let spoken = SpokenLanguage(rawValue: hint), spoken != .auto {
            message = "Apple Translation does not support \(spoken.displayName). Download the local translation model in Settings → Local models to use it here."
        } else {
            message = ready
        }
    }

    private func translate(from source: String, to target: String) async {
        do {
            let translated: String
            if usesLocalModel, let from = SpokenLanguage(rawValue: source), let to = SpokenLanguage(rawValue: target) {
                message = "Translating on this Mac. A long draft can take a minute."
                translated = try await state.translateDraft(text, source: from, target: to)
            } else if #available(macOS 26, *) {
                let from = Locale.Language(identifier: source), to = Locale.Language(identifier: target)
                let status = await LanguageAvailability().status(from: from, to: to)
                guard !Task.isCancelled else { return }
                guard status == .installed else {
                    message = status == .supported
                        ? "Download both languages in System Settings → General → Language & Region → Translation Languages."
                        : "This Mac cannot translate this pair. Try an English draft first."
                    return
                }
                translated = try await TranslationSession(installedSource: from, target: to).translate(text).targetText
            } else {
                return
            }
            guard !Task.isCancelled else { return }
            result = translated.trimmingCharacters(in: .whitespacesAndNewlines)
            message = result.isEmpty ? "No translation returned. Try another pair." : "Check the translation before inserting."
        } catch {
            guard !Task.isCancelled else { return }
            message = usesLocalModel
                ? "Translation failed: \(error.localizedDescription)."
                : "Translation failed. Check the downloaded languages and try again."
        }
    }

    private func picker(_ label: String, selection: Binding<String?>) -> some View {
        Picker(label, selection: selection) {
            Text("Choose…").tag(String?.none)
            ForEach(languages, id: \.self) { language in
                Text(name(language)).tag(Optional(language))
            }
        }.onChange(of: selection.wrappedValue) { _ in
            guard !languages.isEmpty else { return }
            result = ""
            message = ready
        }
    }
}
