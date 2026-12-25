import SwiftUI
import Translation

@available(macOS 26, *)
struct DraftTranslation: View {
    let state: AppState
    let text: String
    let hint: String
    @Environment(\.dismiss) private var dismiss
    @State private var languages: [Locale.Language] = []
    @State private var source: Locale.Language?
    @State private var target: Locale.Language?
    @State private var result = ""
    @State private var message = "Checking languages…"
    @State private var busy = false

    nonisolated private static func supportedLanguages() async -> [Locale.Language] {
        await LanguageAvailability().supportedLanguages
    }

    private func name(_ language: Locale.Language) -> String {
        Locale.current.localizedString(forIdentifier: language.minimalIdentifier) ?? language.minimalIdentifier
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
                    Text(text).foregroundStyle(.secondary)
                    if !result.isEmpty {
                        Divider()
                        Text(result).font(.title3)
                    }
                }.textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
            }.frame(height: 190)
            Text(message).font(.callout).foregroundStyle(.secondary)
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
                        state.commitReviewText(result, copyOnly: false)
                    }
                }
            }
        }
        .padding(24).frame(width: 540)
        .task {
            languages = await Self.supportedLanguages().sorted { name($0) < name($1) }
            source = languages.first { $0.languageCode?.identifier == hint }
            message = languages.isEmpty ? "No translation languages available on this Mac." : "Choose two languages downloaded on this Mac."
        }
        .task(id: busy) {
            guard busy, let source, let target else { return }
            defer { busy = false }
            let status = await LanguageAvailability().status(from: source, to: target)
            guard !Task.isCancelled else { return }
            guard status == .installed else {
                message = status == .supported
                    ? "Download both languages in System Settings → General → Language & Region → Translation Languages."
                    : "This Mac cannot translate this pair. Try an English draft first."
                return
            }
            do {
                let session = TranslationSession(installedSource: source, target: target)
                let response = try await session.translate(text)
                guard !Task.isCancelled else { return }
                result = response.targetText.trimmingCharacters(in: .whitespacesAndNewlines)
                message = result.isEmpty ? "No translation returned. Try another pair." : "Check the translation before inserting."
            } catch {
                message = "Translation failed. Check the downloaded languages and try again."
            }
        }
    }

    private func picker(_ label: String, selection: Binding<Locale.Language?>) -> some View {
        Picker(label, selection: selection) {
            Text("Choose…").tag(Locale.Language?.none)
            ForEach(languages, id: \.self) { language in
                Text(name(language)).tag(Optional(language))
            }
        }.onChange(of: selection.wrappedValue) { _, _ in
            result = ""
            message = "Choose two languages downloaded on this Mac."
        }
    }
}
