import SwiftUI

struct ReviewView: View {
    @ObservedObject var state: AppState
    @State private var translating = false
    @State private var selectedTab: Tab = .rendered

    enum Tab: String, CaseIterable, Identifiable {
        case original, rendered, rewrite
        var id: String { rawValue }
        var title: String { rawValue.capitalized }
    }

    var body: some View {
        guard let session = state.activeSession else {
            return AnyView(
                VStack(spacing: 12) {
                    Image(systemName: "doc.text.magnifyingglass")
                        .font(.system(size: 32))
                        .quietInk()
                    Text("No dictation to review")
                        .font(.system(size: 16, weight: .semibold))
                    Text("Dictate with ⌥ Option or run an offline sample from Dictation.")
                        .quietInk()
                    Button("Go to Dictation") { state.destination = .dictation }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            )
        }

        let hiBinding = Binding<ScriptPreference>(
            get: { session.preferences.hiScript },
            set: { state.reRenderSessionScripts(hi: $0, kn: session.preferences.knScript) }
        )

        return AnyView(
            VStack(spacing: 0) {
                // Header
                HStack(spacing: 14) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Review")
                            .font(.system(size: 22, weight: .semibold))
                        Text(session.sourceAppName ?? "Local session")
                            .font(.system(size: 12))
                            .quietInk()
                    }

                    Spacer()

                    Picker("View", selection: $selectedTab) {
                        ForEach(Tab.allCases) { tab in
                            Text(tab.title).tag(tab)
                        }
                    }
                    .labelsHidden()
                    .pickerStyle(.segmented)
                    .frame(width: 260)
                }
                .padding(.horizontal, 28)
                .padding(.vertical, 16)

                Divider().opacity(0.45)

                ScrollView {
                    VStack(alignment: .leading, spacing: 18) {
                        // Session script switches (never mutate global prefs). A translated
                        // session has one English stream and no source transcript to re-render.
                        if scriptSwitchEligible(for: session) {
                            GlassCard {
                                HStack(spacing: 24) {
                                    Picker("Hindi", selection: hiBinding) {
                                        Text("Devanagari").tag(ScriptPreference.native)
                                        Text("Hinglish").tag(ScriptPreference.romanized)
                                    }
                                    .frame(width: 210)

                                    Spacer()
                                    Text("Applies to this session only")
                                        .font(.system(size: 11.5))
                                        .quietInk()
                                }
                            }
                        }

                        // Warnings from renderer
                        if let warnings = session.renderResult?.warnings, !warnings.isEmpty {
                            GlassCard {
                                VStack(alignment: .leading, spacing: 6) {
                                    ForEach(warnings.indices, id: \.self) { i in
                                        HStack(spacing: 8) {
                                            StatusBadge(text: "Note", tone: .warn)
                                            Text(warnings[i].message)
                                                .font(.system(size: 12.5))
                                        }
                                    }
                                }
                            }
                        }

                        // Reading column
                        GlassCard {
                            VStack(alignment: .leading, spacing: 14) {
                                switch selectedTab {
                                case .original:
                                    Text("ORIGINAL TRANSCRIPT")
                                        .font(.system(size: 11, weight: .bold))
                                        .tracking(1)
                                        .quietInk()
                                    Text(session.rawTranscript)
                                        .font(.system(size: 16))
                                        .textSelection(.enabled)
                                        .fixedSize(horizontal: false, vertical: true)

                                case .rendered:
                                    Text(sessionIsEnglishTranslation(session) ? "ENGLISH TRANSLATION" : "RENDERED DRAFT")
                                        .font(.system(size: 11, weight: .bold))
                                        .tracking(1)
                                        .quietInk()
                                    let rendered = session.renderResult?.renderedText ?? session.rawTranscript
                                    Text(rendered)
                                        .font(.system(size: 16))
                                        .textSelection(.enabled)
                                        .fixedSize(horizontal: false, vertical: true)
                                    // The English must be checked against what was said.
                                    if sessionIsEnglishTranslation(session), session.rawTranscript != rendered {
                                        Divider().opacity(0.4)
                                        Text("WHAT YOU SAID")
                                            .font(.system(size: 11, weight: .bold))
                                            .tracking(1)
                                            .quietInk()
                                        Text(session.rawTranscript)
                                            .font(.system(size: 15))
                                            .quietInk()
                                            .textSelection(.enabled)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }

                                case .rewrite:
                                    rewriteSection(session)
                                }
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                    .frame(maxWidth: 780, alignment: .leading)
                    .padding(.horizontal, 28)
                    .padding(.vertical, 22)
                }

                Divider().opacity(0.45)

                // Stable action row
                HStack(spacing: 12) {
                    let activeText = state.assembledSessionText(useRewrite: selectedTab == .rewrite && session.rewriteReview != nil)
                    Button("Cancel") {
                        state.destination = .dictation
                    }
                    .keyboardShortcut(.cancelAction)

                    Spacer()

                    Button("Translate draft…") { translating = true }
                        .disabled(activeText.isEmpty)
                        .sheet(isPresented: $translating) {
                            DraftTranslation(state: state, text: activeText,
                                hint: sessionIsEnglishTranslation(session) ? "en" :
                                    (session.detectedLanguage ?? session.preferences.spokenLanguage.rawValue))
                                .id(session.id)
                        }
                    Button("Copy") {
                        state.copyReviewText(activeText)
                    }
                    .disabled(!state.canCommitReview(activeText))

                    HewnPrimaryButton("Insert", shortcut: KeyboardShortcut(.return, modifiers: .command)) {
                        state.commitReviewText(activeText)
                    }
                    .disabled(!state.canCommitReview(activeText))
                }
                .padding(.horizontal, 28)
                .padding(.vertical, 14)
            }
            .onChange(of: session.id) { _ in translating = false }
        )
    }

    @ViewBuilder
    private func rewriteSection(_ session: ActiveSession) -> some View {
        if session.rewriteRunning {
            HStack(spacing: 10) {
                ProgressView().controlSize(.small)
                Text("Running local rewrite model…")
                    .quietInk()
            }
        } else if let review = session.rewriteReview {
            Text("LOCAL REWRITE DIFF")
                .font(.system(size: 11, weight: .bold))
                .tracking(1)
                .quietInk()

            Text(state.assembledSessionText(useRewrite: true))
                .font(.system(size: 16))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)

            if !review.hunks.isEmpty {
                Divider().opacity(0.4)
                ForEach(review.hunks) { hunk in
                    let accepted = session.acceptedHunkIds.contains(hunk.id)
                    HStack(alignment: .top, spacing: 10) {
                        Toggle(isOn: Binding(
                            get: { accepted },
                            set: { on in
                                if on {
                                    state.activeSession?.acceptedHunkIds.insert(hunk.id)
                                } else {
                                    state.activeSession?.acceptedHunkIds.remove(hunk.id)
                                }
                            }
                        )) {
                            EmptyView()
                        }
                        .toggleStyle(.checkbox)

                        VStack(alignment: .leading, spacing: 3) {
                            HStack(spacing: 8) {
                                if !hunk.original.isEmpty {
                                    Text(hunk.original)
                                        .strikethrough()
                                        .foregroundStyle(Color(red: 0.96, green: 0.50, blue: 0.58))
                                }
                                if !hunk.proposed.isEmpty {
                                    Text(hunk.proposed)
                                        .foregroundStyle(Color(red: 0.36, green: 0.84, blue: 0.64))
                                }
                                if hunk.sensitive == true {
                                    StatusBadge(text: "Sensitive change", tone: .warn)
                                }
                            }
                            .font(.system(size: 13))
                        }
                    }
                }
            }
        } else {
            VStack(alignment: .leading, spacing: 10) {
                if let err = session.rewriteError {
                    Text(err).font(.system(size: 12.5)).foregroundStyle(Color(red: 0.96, green: 0.46, blue: 0.56))
                }
                if state.rewriteModelInstalled != nil && state.workerStatus.llamaAvailable {
                    Text("Generate an optional polished draft on this Mac. Rewrites always require explicit approval before insertion.")
                        .font(.system(size: 13))
                        .quietInk()
                    HewnPrimaryButton("Run local rewrite") {
                        state.requestRewriteForSession()
                    }
                } else {
                    Text("Optional rewrite model not installed.")
                        .font(.system(size: 13, weight: .semibold))
                    Text("Install the optional local rewrite model in Local models, or use dictation only.")
                        .font(.system(size: 12.5))
                        .quietInk()
                    HStack {
                        Button("Download local model") {
                            state.settingsTab = .models
                            state.destination = .settings
                        }
                        Button("Use dictation only") {
                            selectedTab = .rendered
                        }
                    }
                }
            }
        }
    }
}
