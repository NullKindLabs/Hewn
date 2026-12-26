import Darwin
import Foundation

enum PromptEngineError: LocalizedError, Equatable, Sendable {
    case emptyDraft
    case workerUnavailable
    case isolationUnavailable
    case invalidModel(String)
    case promptTooLong(estimatedTokens: Int, contextLimit: Int)
    case tempFileFailed(String)
    case launchFailed(String)
    case timedOut
    case workerFailed(exitCode: Int32, detail: String)
    case truncated
    case invalidOutput(String)

    var errorDescription: String? {
        switch self {
        case .emptyDraft:
            return "There is no draft text to enhance."
        case .workerUnavailable:
            return "Bundled llama-completion worker is unavailable."
        case .isolationUnavailable:
            return "macOS network isolation (sandbox-exec) is unavailable; refusing to start the local model."
        case .invalidModel(let reason):
            return "Invalid local model file: \(reason)"
        case .promptTooLong(let estimatedTokens, let contextLimit):
            return "This draft is too long for the model's context (\(estimatedTokens) estimated tokens; limit is \(contextLimit))."
        case .tempFileFailed(let reason):
            return "Could not create a private prompt file: \(reason)"
        case .launchFailed(let reason):
            return "Could not launch the local prompt worker: \(reason)"
        case .timedOut:
            return "The local prompt enhancement timed out and was stopped."
        case .workerFailed(let exitCode, let detail):
            if detail.isEmpty {
                return "The local prompt worker failed (exit status \(exitCode))."
            }
            return "The local prompt worker failed (exit status \(exitCode)): \(detail)"
        case .truncated:
            return "The enhanced prompt was truncated before finishing. Try a shorter draft."
        case .invalidOutput(let reason):
            return reason
        }
    }
}

/// Offline local prompt rewriter backed by the bundled `llama-completion` worker.
/// Adapts `skills/ambitious-prompt/SKILL.md` in Mode A (paste-ready output only).
enum PromptEngine {
    static let defaultTimeout: TimeInterval = 90
    static let defaultContextCapTokens = 4096
    static let defaultFallbackContextTokens = 2048
    static let minOutputTokens = 128
    static let maxOutputTokens = 1024

    private static let endOfTextMarker = "[end of text]"
    private static let sandboxWrapperPath = "/usr/bin/sandbox-exec"
    private static let sandboxProfile = "(version 1)(allow default)(deny network*)"
    private static let templateOverheadTokens = 32
    private static let maxStdoutBytes = 1_048_576
    private static let maxStderrBytes = 262_144
    private static let maxStderrDetailChars = 400
    private static let maxGGUFStringBytes = 8 * 1024 * 1024
    private static let maxGGUFKeyBytes = 4096
    private static let killGraceNanoseconds: UInt64 = 250_000_000

    static let systemPrompt = """
        Rewrite the user's rough draft or dictated message into a sharper, paste-ready AI prompt using Felix Rieseberg's Altitude, Depth, and Range framework.

        Choose one primary lever (at most two if clearly warranted), skipping Speed:
        - Altitude (meetings, updates, triage, manual loops): optimize for the outcome beyond the task. Ask for full raw context, the top 2-3 decisions with for/against trade-offs, needed data/tool access, and a durable workflow validated against history where useful. Stay grounded and actionable.
        - Depth (quality, rigor, root cause, performance, correctness): push for the expert move, rawest primary material (logs, source, raw data), real instruments (tests, profilers, SQL/DuckDB, statistical models, compilers), and an external runnable judge (tests, benchmarks, held-out data, linters, type checks). Set specific, solvable targets and challenge assumptions adversarially instead of confirming them.
        - Range (ambiguous, persuasive, strategic, design-heavy): replace nouns with verbs (what it must do, for whom, under what constraints). Apply methods from 2-4 complementary disciplines plus an adversarial red team—use their checks and methods, never roleplay or personas.
        - Tiny, personal, or simple one-step drafts: lightly tighten without over-engineering.

        Non-negotiable rules:
        - Preserve every name, number, date, URL, file path, code identifier, quote, hard requirement, and core goal verbatim.
        - Do not invent facts or data; mark missing inputs as "if available, attach/point to...".
        - Keep it tight and copy-ready (roughly 1.5x-3x a short draft; shorter if trimming rambling dictation).
        - For coding or computer tasks, ask the agent to use tools, inspect primary sources, and run checks instead of guessing.
        - Never preach or use roleplay personas ("You are a world-class...", "Act like...").

        Output Mode A (paste-ready):
        Return ONLY the rewritten prompt text. No preamble, no labels, no lever name, no commentary, no surrounding quotes, and no outer Markdown code fence. Do not answer or execute the draft, and do not echo these instructions.
        """

    private static let systemEchoSentinels = [
        "Felix Rieseberg's Altitude, Depth, and Range framework",
        "Choose one primary lever (at most two if clearly warranted), skipping Speed:",
        "Output Mode A (paste-ready):",
        "do not echo these instructions",
        "Non-negotiable rules:",
    ]

    private static let allControlMarkers = [
        // Gemma 4 & generic turn/tool markers
        "<|turn>", "<turn|>", "<|channel>", "<channel|>", "<|think|>",
        "<bos>", "<eos>",
        "<|tool>", "<tool|>", "<|tool_call>", "<tool_call|>", "<|tool_response>", "<tool_response|>",
        "<|image|>", "<|audio|>", "<|video|>",
        // Gemma 2/3
        "<start_of_turn>", "<end_of_turn>",
        // ChatML (SmolLM2, Qwen, etc.)
        "<|im_start|>", "<|im_end|>",
        // Llama 3
        "<|begin_of_text|>", "<|end_of_text|>",
        "<|start_header_id|>", "<|end_header_id|>", "<|eot_id|>",
        // Generic reasoning tags
        "<think>", "</think>",
    ]

    enum ChatTemplate: Equatable, Sendable {
        case chatML
        case llama3
        case gemma4
        case gemma

        var stopSequences: [String] {
            switch self {
            case .chatML:
                return ["<|im_end|>"]
            case .llama3:
                return ["<|eot_id|>", "<|end_of_text|>"]
            case .gemma4:
                return ["<turn|>"]
            case .gemma:
                return ["<end_of_turn>"]
            }
        }
    }

    struct BuiltPrompt: Equatable, Sendable {
        let text: String
        let sanitizedDraft: String
        let stops: [String]
        let contextTokens: Int
        let maxOutputTokens: Int
        let estimatedInputTokens: Int
    }

    struct ModelMetadata: Equatable, Sendable {
        var isSmol = false
        let architecture: String?
        let contextLength: Int?
        let chatTemplate: String?

        var resolvedTemplate: ChatTemplate {
            if let template = chatTemplate {
                if template.contains("<|turn>") {
                    return .gemma4
                }
                if template.contains("<start_of_turn>") {
                    return .gemma
                }
                if template.contains("<|start_header_id|>") {
                    return .llama3
                }
                if template.contains("<|im_start|>") {
                    return .chatML
                }
            }
            let arch = architecture?.lowercased() ?? ""
            if arch.hasPrefix("gemma4") {
                return .gemma4
            }
            if arch.hasPrefix("gemma") {
                return .gemma
            }
            return .chatML
        }

        var resolvedContextCap: Int {
            guard let modelLength = contextLength, modelLength >= 512 else {
                return defaultFallbackContextTokens
            }
            return min(defaultContextCapTokens, modelLength)
        }
    }

    /// Rewrite `draft` into an ambitious, paste-ready prompt using the bundled `llama-completion`
    /// worker and the given local GGUF `model`. Runs strictly offline under macOS `sandbox-exec`.
    static func enhance(_ draft: String, model: URL) async throws -> String {
        guard let worker = bundledWorkerURL() else {
            throw PromptEngineError.workerUnavailable
        }
        return try await run(
            draft,
            model: model,
            worker: worker,
            timeout: defaultTimeout,
            tempDirectory: defaultTempDirectory()
        )
    }

    static func run(
        _ draft: String,
        model: URL,
        worker: URL,
        timeout: TimeInterval = defaultTimeout,
        tempDirectory: URL? = nil
    ) async throws -> String {
        try Task.checkCancellation()
        guard timeout.isFinite, timeout > 0 else {
            throw PromptEngineError.timedOut
        }
        guard isRegularExecutableFile(worker) else {
            throw PromptEngineError.workerUnavailable
        }
        guard isRegularExecutableFile(URL(fileURLWithPath: sandboxWrapperPath)) else {
            throw PromptEngineError.isolationUnavailable
        }
        guard model.isFileURL else {
            throw PromptEngineError.invalidModel("Expected a local file URL.")
        }
        let metadata = try inspectGGUF(at: model)
        let template = metadata.resolvedTemplate
        // Demonstrate editing with short ChatML turns for the compact model.
        // Keep examples inside the trusted template, separate from the user's text.
        let prompt = try buildPrompt(
            for: draft,
            template: template,
            contextLimit: metadata.resolvedContextCap,
            systemPrompt: skillInstructions(compact: metadata.isSmol)
        )
        let args = workerArguments(model: model, promptFile: nil, prompt: prompt,
                                   temperature: metadata.isSmol ? "0" : "0.2")
        try Task.checkCancellation()
        let dir = tempDirectory ?? defaultTempDirectory()
        let promptFile = try writePrivatePromptFile(prompt.text, in: dir)
        defer {
            _ = unlink(promptFile.path)
        }

        let resolvedArgs = replacePromptFilePlaceholder(in: args, with: promptFile.path)
        let output = try await runSandboxedWorker(
            worker: worker,
            arguments: resolvedArgs,
            timeout: timeout
        )
        try Task.checkCancellation()

        if output.stdoutOverflow {
            throw PromptEngineError.truncated
        }
        if output.exitCode != 0 {
            let detail = failureDetail(stdout: output.stdout, stderr: output.stderr)
            throw PromptEngineError.workerFailed(exitCode: output.exitCode, detail: detail)
        }
        if metadata.isSmol {
            let candidate = try? cleanAndValidateOutput(output.stdout, template: template, draft: prompt.sanitizedDraft)
            return compactResult(draft, candidate: candidate)
        }
        return try cleanAndValidateOutput(
            output.stdout,
            template: template,
            draft: prompt.sanitizedDraft
        )
    }

    static func bundledWorkerURL(bundle: Bundle = .main) -> URL? {
        guard let resourceURL = bundle.resourceURL else { return nil }
        let candidate = resourceURL
            .appendingPathComponent("worker", isDirectory: true)
            .appendingPathComponent("llama-completion", isDirectory: false)
        return isRegularExecutableFile(candidate) ? candidate : nil
    }

    static func defaultTempDirectory() -> URL {
        FileManager.default.temporaryDirectory
            .appendingPathComponent("dev.nullkind.hewn-prompt", isDirectory: true)
    }

    // The DMG ships a local copy. Read only the instructions needed for Mode A
    // so examples and review metadata never become part of the user's draft.
    static let bundledSkill: String? = {
        guard let url = Bundle.main.url(forResource: "SKILL", withExtension: "md",
                                        subdirectory: "ambitious-prompt") else { return nil }
        return try? String(contentsOf: url, encoding: .utf8)
    }()

    static func skillInstructions(compact: Bool, skill: String? = bundledSkill) -> String {
        func section(_ name: String) -> String? {
            guard let skill, let start = skill.range(of: "\n## " + name + "\n") else { return nil }
            let body = skill[start.upperBound...]
            let end = body.range(of: "\n## ")?.lowerBound ?? body.endIndex
            return String(body[..<end]).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        if compact {
            let instruction = section("Compact model instructions") ??
                "Rewrite each request as a clear, concise instruction. Keep details. Remove filler and repetition. Never answer."
            return instruction + compactExamples
        }
        guard let core = section("Core Model"), let rules = section("Non-Negotiable Constraints") else {
            return systemPrompt
        }
        return """
            Rewrite the draft as a paste-ready prompt. Do not answer it.
            \(core)
            \(section("Compact model instructions") ?? "")
            For technical work ask for primary data, real tools and a check independent of the model. For decisions, test assumptions and weigh trade-offs. For design, consider the audience and challenge the proposal with a hard case.
            \(rules)
            Return only the revised prompt. For simple messages, make only light edits.
            """
    }

    private static let compactExamples = """
        <|im_end|>
        <|im_start|>user
        Can you see if the export is working? Um the export might be broken, okay.<|im_end|>
        <|im_start|>assistant
        Test the export and report any failures with steps to reproduce them.<|im_end|>
        <|im_start|>user
        I need you to uh write a note to Sam about tomorrow so we can meet<|im_end|>
        <|im_start|>assistant
        Write a note to Sam to arrange a meeting tomorrow.
        """

    // Ground performance requests in the source. A small model can drop one
    // proposed change or mistake permission to use agents for the task itself.
    static func performanceRewrite(_ raw: String, candidate: String?) -> String? {
        let draft = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        func has(_ pattern: String) -> Bool {
            draft.range(of: pattern, options: [.regularExpression, .caseInsensitive]) != nil
        }
        guard !draft.contains(where: { $0.isNewline }),
              !has(#"[`"@#_=]|://|\b(what is|explain|define|translate|summarize|write a|email|poem|article)\b"#),
              has(#"\b(add|implement|introduce|optimize|scale|improve|reduce|increase|speed up|handle|benchmark|evaluate|test)\b"#),
              has(#"\b(caching|cache|sharding|shards|partitioning|load balancing|replication|throughput|latency|requests per second|system performance|app performance|database performance|bottlenecks?|scalability|query time)\b"#)
        else { return nil }

        let baseline = "Measure the current bottleneck under representative load."
        if draft.contains(baseline) { return raw }
        var task = draft
        if has(#"\b(do not|never|avoid|without) (?:add(?:ing)? |us(?:e|ing) |implement(?:ing)? )?(?:a )?(?:cache|caching|shards|sharding)\b"#) { return raw }
        let cache = has(#"\b(caching|cache)\b"#)
        let shard = has(#"\b(sharding|shards)\b"#)
        // Salvage an imperative from a conversational reply only if its
        // substantive words match the request in both directions.
        if let candidate, !has(#"\d|\b(no|not|never|without|except|only|unless|avoid|must|before|after|instead)\b|n['’]t (?!know)"#),
           let start = candidate.range(of: #"(?i)\b(add|implement|introduce|optimize|scale|improve|reduce|increase|benchmark|evaluate)\b"#, options: .regularExpression) {
            var action = String(candidate[start.lowerBound...])
            action = action.replacingOccurrences(of: #"(?i)\s+to make (?:the |this |my )?prompt (?:more )?(?:ambitious|better|clearer)[.!]?$"#, with: "", options: .regularExpression)
            action = action.replacingOccurrences(of: #"(?i)^add some extra layers of "#, with: "Add another layer of ", options: .regularExpression)
            let stop = Set("some another a an the of and or to for it this that is i am m so my you your we our t s have can could would do will want please how what whatever just know don make more see try test testing final okay ok man mean tired things extra layer layers prompt prompting ambitious swarming spamming".split(separator: " ").map(String.init))
            func terms(_ value: String) -> Set<String> {
                Set(value.lowercased().split { !$0.isLetter && !$0.isNumber }.map(String.init)).subtracting(stop)
            }
            let required = terms(draft)
            if !required.isEmpty && required == terms(action) && action.count <= draft.count &&
                !action.contains(where: { $0.isNewline }) && !action.contains("?") &&
                !action.contains("<") && !action.contains(">") &&
                draft.range(of: #"\b[A-Z]{2,}\b"#, options: .regularExpression) == nil {
                task = action.prefix(1).uppercased() + action.dropFirst()
            }
        }
        if let last = task.last, last.isLetter || last.isNumber { task += "." }
        var steps = [task + "\n\n" + baseline]
        if cache && shard {
            steps.append("Benchmark each change separately and together. Compare p95 latency, throughput and error rate against the baseline.")
        } else {
            steps.append("Repeat the same workload after the change and compare p95 latency, throughput and error rate against the baseline.")
        }
        if cache { steps.append("Check cache hit rate and verify that updates invalidate stale entries.") }
        if shard { steps.append("Test the shard key with skewed traffic and check for hot shards.") }
        if has(#"\b(swarming|swarm|multiple agents)\b"#) && !task.lowercased().contains("swarm") && !task.lowercased().contains("agents") {
            steps.append("If useful, run the experiments in parallel with separate agents using the same workload.")
        }
        steps.append("Flag any regression and explain how to roll back.")
        return steps.joined(separator: " ")
    }

    static func compactResult(_ draft: String, candidate: String?) -> String {
        if let performance = performanceRewrite(draft, candidate: candidate) { return performance }
        let fallback = compactFallback(draft)
        let words = draft.split { !$0.isLetter && !$0.isNumber }
        guard let candidate, words.count >= 4, candidate != draft,
              candidate.count <= max(120, draft.count * 2),
              !draft.contains(where: { $0.isNewline }),
              draft.range(of: #"[/`"@#_=]|\b(not|never|without|except|only|unless|must|avoid)\b|n['’]t\s+(delete|change|send|use|remove|install|run|touch|modify)"#, options: [.regularExpression, .caseInsensitive]) == nil,
              candidate.range(of: #"^(I |I'm |As an |Sure|Here |Sorry|Yes|No,|You |The |This |<)|[<>]"#, options: [.regularExpression, .caseInsensitive]) == nil
        else { return fallback }

        // Reject invented names, numbers, secrets, or unrelated text. A tiny model
        // sometimes copies its examples, or responds to the request instead.
        let result = candidate.lowercased()
        let source = draft.lowercased()
        // A fluent paraphrase can still omit the decision or invent a design goal.
        if source.range(of: #"\b(agenda|launch plan|project plan|quarterly review)\b"#, options: .regularExpression) != nil,
           !result.contains("decision") && !result.contains("trade-off") { return fallback }
        if source.range(of: #"\b(redesign|layout|interface|ui|ux)\b"#, options: .regularExpression) != nil,
           !result.contains("compare") && !result.contains("approaches") { return fallback }
        let tokens = candidate.split { !$0.isLetter && !$0.isNumber }
        for (input, other) in [(words, result), (tokens, source)] {
            let otherWords = Set(other.split { !$0.isLetter && !$0.isNumber }.map(String.init))
            for (offset, word) in input.enumerated() {
                if word.contains(where: { $0.isNumber }) ||
                   (offset > 0 && word.first?.isUppercase == true && word != "I" &&
                    !["Can","Please","Could","Blah","It","The","This","Um","So"].contains(word)) {
                    guard otherWords.contains(word.lowercased()) else { return fallback }
                }
            }
        }
        for term in ["password", "credential", "secret", "delete", "publish", "export", "tomorrow", "send"] {
            if result.contains(term) && !source.contains(term) { return fallback }
        }
        let anchors = words.map { $0.lowercased() }.filter {
            $0.count >= 4 && !["please","could","would","want","need","think","that","this","just","with","have","working","check","blah","still","fine","sure","talking","gibberish","make"].contains($0)
        }
        let retained = Set(anchors).filter { result.contains($0.hasSuffix("s") ? String($0.dropLast()) : $0) }
        guard !retained.isEmpty, retained.count * 3 >= Set(anchors).count else { return fallback }
        return candidate
    }

    private static func compactFallback(_ draft: String) -> String {
        guard !draft.contains(where: { $0.isNewline }),
              draft.range(of: #"[/`"@#_=]"#, options: .regularExpression) == nil else { return draft }
        let clean = draft.replacingOccurrences(of: #"(?i)\s+(?:blah[,!?. ]+){2,}$"#, with: "", options: .regularExpression)
        if clean.range(of: #"(?i)^(can|could|would) you (please )?(check|see|verify|test) (if|whether)\b"#,
                       options: .regularExpression) != nil {
            let request = clean.replacingOccurrences(of: #"(?i)^(can|could|would) you (please )?(check|see|verify|test) (if|whether)\s+"#, with: "Check whether ", options: .regularExpression)
            return request.replacingOccurrences(of: #"\?(\s|$)"#, with: ".$1", options: .regularExpression, range: request.range(of: "?"))
        }
        if clean.range(of: #"(?i)\b(agenda|launch plan|project plan|quarterly review)\b"#, options: .regularExpression) != nil {
            return extendDraft(clean, category: "plan")
        }
        return extendDraft(clean, category: "simple")
    }

    // Only normalize single-line spoken prose. Preserve code, links and formatted drafts.
    static func cleanSpokenDraft(_ raw: String) -> String {
        guard !raw.contains(where: { $0.isNewline }), !raw.contains("://"),
              !raw.contains("`"), !raw.contains("\""), !raw.contains("/") else { return raw }
        var tokens = raw.split(whereSeparator: { $0.isWhitespace }).map(String.init)
        guard tokens.count >= 5 else { return raw }
        let originalCount = tokens.count
        if tokens.count.isMultiple(of: 2) {
            let half = tokens.count / 2
            if half >= 5 && tokens.prefix(half).elementsEqual(tokens.suffix(half)) {
                tokens.removeLast(half)
            }
        }
        tokens.removeAll { ["uh", "um", "uhh", "umm"].contains($0) }
        guard tokens.count != originalCount, !tokens.isEmpty else { return raw }
        if tokens.first?.lowercased() == "so" { tokens.removeFirst() }
        guard let first = tokens.first else { return raw }
        tokens[0] = first.prefix(1).uppercased() + first.dropFirst()
        var cleaned = tokens.map { $0 == "i" ? "I" : $0 }.joined(separator: " ")
        cleaned = cleaned.replacingOccurrences(of: " so I hope ", with: ". I hope ")
        if let last = cleaned.last, last.isLetter { cleaned += "." }
        return cleaned
    }

    static func extendDraft(_ original: String, category: String) -> String {
        let draft = cleanSpokenDraft(original)
        let addition: String
        let label = category.replacingOccurrences(of: "[end of text]", with: "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        // Anchor explicit requests when the small classifier confuses nearby intents.
        let intent = draft.lowercased()
        let technical = intent.range(of: #"\b(bug|lag|crash|regression|latency|debug|slow|broken)\b"#, options: .regularExpression) != nil
        let words = intent.split { !$0.isLetter && !$0.isNumber }.joined(separator: " ")
        guard !["hello", "hi", "hey", "thanks", "thank you", "ok", "okay", "good morning"].contains(words),
              !words.isEmpty else { return draft }
        func mentions(_ pattern: String) -> Bool {
            intent.range(of: #"\b("# + pattern + #")\b"#, options: .regularExpression) != nil
        }
        if mentions("seems|looks|appears") && mentions("fixed|resolved|working") && !mentions("not|isn.t|doesn.t") {
            let redundant = ". I hope you have fixed it."
            let status = draft.hasSuffix(redundant) ? String(draft.dropLast(redundant.count)) : draft
            let statement = status.hasSuffix(".") ? status : status + "."
            let check = "Please verify the fix by repeating the original steps and tell me what you observed."
            return draft.contains(check) ? draft : statement + " " + check
        }
        let strategy: String
        if technical || mentions("not working|doesn.t work|always says?|keeps saying|no changes") {
            strategy = "debug"
        } else if mentions("email|letter|message|reply|rewrite|rephrase") {
            strategy = "writing"
        } else if mentions("ui|ux|layout|redesign|interface") {
            strategy = "design"
        } else if mentions("install|dmg|deploy|upgrade") {
            strategy = "delivery"
        } else if mentions("why|explain|how does") {
            strategy = "explain"
        } else {
            strategy = label
        }
        switch strategy {
        case "writing": addition = "Keep the tone natural for the recipient. Make the request clear, preserve the details I gave you, and return only the finished text."
        case "delivery": addition = "Preserve existing data and settings. Verify the installed version and report any checks you couldn’t complete."
        case "explain": addition = "Explain the underlying cause with a concrete example. Distinguish what’s confirmed from what still needs checking."
        case "debug": addition = "Reproduce the issue first. Trace it to the source, make the smallest effective fix, and show a before-and-after check that would catch a regression."
        case "plan": addition = "Start with the outcome we need. Identify the decisions that would change the plan, weigh the trade-offs, and propose a first step with a measurable success criterion."
        case "design": addition = "Show two distinct approaches from the user’s perspective. Walk through the hardest use case for each and recommend one based on what works better."
        case "research": addition = "Check the primary evidence and look for a counterexample. Separate what the evidence supports from assumptions and explain what would change the conclusion."
        default:
            guard let first = draft.first, first.isLetter, !draft.contains(where: { $0.isNewline }),
                  !draft.contains("://"), !draft.contains("`") else { return draft }
            let sentence = first.uppercased() + draft.dropFirst()
            if let last = sentence.last, last.isLetter {
                let question = ["why", "how", "can", "is", "where", "what", "when", "does", "do"].contains(words.split(separator: " ").first.map(String.init) ?? "")
                return sentence + (question ? "?" : ".")
            }
            return sentence
        }
        return draft.contains(addition) ? draft : draft + "\n\n" + addition
    }

    static func buildPrompt(
        for rawDraft: String,
        template: ChatTemplate,
        contextLimit: Int = defaultFallbackContextTokens,
        systemPrompt: String = PromptEngine.systemPrompt
    ) throws -> BuiltPrompt {
        let cleanedDraft = stripControlMarkers(rawDraft)
        guard !cleanedDraft.isEmpty else {
            throw PromptEngineError.emptyDraft
        }

        let formatted: String
        switch template {
        case .chatML:
            formatted = "<|im_start|>system\n\(systemPrompt)<|im_end|>\n<|im_start|>user\n\(cleanedDraft)<|im_end|>\n<|im_start|>assistant\n"
        case .llama3:
            formatted = "<|begin_of_text|><|start_header_id|>system<|end_header_id|>\n\n\(systemPrompt)<|eot_id|><|start_header_id|>user<|end_header_id|>\n\n\(cleanedDraft)<|eot_id|><|start_header_id|>assistant<|end_header_id|>\n\n"
        case .gemma4:
            formatted = "<|turn>system\n\(systemPrompt)<turn|>\n<|turn>user\n\(cleanedDraft)<turn|>\n<|turn>model\n"
        case .gemma:
            formatted = "<start_of_turn>user\n\(systemPrompt)\n\n\(cleanedDraft)<end_of_turn>\n<start_of_turn>model\n"
        }

        let inputTokens = estimateTokens(systemPrompt) + estimateTokens(cleanedDraft) + templateOverheadTokens
        let available = contextLimit - inputTokens
        guard available >= minOutputTokens else {
            throw PromptEngineError.promptTooLong(
                estimatedTokens: inputTokens + minOutputTokens,
                contextLimit: contextLimit
            )
        }
        let wanted = min(maxOutputTokens, max(256, estimateTokens(cleanedDraft) * 3 + 96))
        let outputBudget = min(available, wanted)

        return BuiltPrompt(
            text: formatted,
            sanitizedDraft: cleanedDraft,
            stops: template.stopSequences,
            contextTokens: contextLimit,
            maxOutputTokens: outputBudget,
            estimatedInputTokens: inputTokens
        )
    }

    /// Build `llama-completion` argv verified against the bundled binary (`--help`).
    /// Never puts prompt text on argv; `-f` always points to the private 0600 prompt file.
    static func workerArguments(
        model: URL,
        promptFile: URL?,
        prompt: BuiltPrompt, temperature: String = "0.2"
    ) -> [String] {
        var args = [
            "-m", model.path,
            "-f", promptFile?.path ?? "__PROMPT_FILE__",
            "-n", String(prompt.maxOutputTokens),
            "-c", String(prompt.contextTokens),
            "--temp", temperature,
            "--top-p", "0.9",
            "--seed", "42",
            "-t", String(workerThreadCount()),
            "-ngl", "0",
            "--offline",
            "--no-escape",
            "--no-display-prompt",
            "--simple-io",
            "--no-warmup",
            "-no-cnv",
            "-lv", "1",
            "--log-colors", "off",
        ]
        for stop in prompt.stops {
            args.append("-r")
            args.append(stop)
        }
        return args
    }

    private static func replacePromptFilePlaceholder(in args: [String], with path: String) -> [String] {
        var updated = args
        if updated.count >= 4, updated[2] == "-f" {
            updated[3] = path
        }
        return updated
    }

    static func cleanAndValidateOutput(
        _ raw: String,
        template: ChatTemplate,
        draft: String
    ) throws -> String {
        var text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else {
            throw PromptEngineError.invalidOutput("The local model returned no text.")
        }

        // Require an explicit end marker so -n / context cutoffs never pass as complete prompts.
        if text.hasSuffix(endOfTextMarker) {
            text.removeLast(endOfTextMarker.count)
            text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        } else if let matchedStop = template.stopSequences.first(where: { text.hasSuffix($0) }) {
            text.removeLast(matchedStop.count)
            text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        } else {
            throw PromptEngineError.truncated
        }

        // Strip reasoning channel output (Gemma 4 / thinking models); unclosed blocks mean cutoff.
        if let range = text.range(of: "<channel|>", options: .backwards) {
            text = String(text[range.upperBound...])
            if text.contains("<|channel>") {
                throw PromptEngineError.truncated
            }
        } else if text.contains("<|channel>") {
            throw PromptEngineError.truncated
        }

        if let range = text.range(of: "</think>", options: .backwards) {
            text = String(text[range.upperBound...])
            if text.contains("<think>") {
                throw PromptEngineError.truncated
            }
        } else if text.contains("<think>") {
            throw PromptEngineError.truncated
        }

        // Strip single-turn transcript prefix sometimes emitted by llama-completion.
        text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.hasPrefix("> ") {
            text = String(text.dropFirst(2)).trimmingCharacters(in: .whitespacesAndNewlines)
        }

        // Truncate at any stray control marker left in the body.
        var earliestMarker: String.Index?
        for marker in allControlMarkers {
            if let range = text.range(of: marker) {
                if earliestMarker == nil || range.lowerBound < earliestMarker! {
                    earliestMarker = range.lowerBound
                }
            }
        }
        if let cut = earliestMarker {
            text = String(text[..<cut])
        }

        text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        text = stripEchoedDraftSection(text, draft: draft)
        text = stripWrappingCodeFence(text)
        text = stripLeadingMetaLabels(text, draft: draft)
        text = stripTrailingModeBMeta(text, draft: draft)
        text = stripWrappingCodeFence(text)
        text = stripWrappingQuotes(text)
        text = text.trimmingCharacters(in: .whitespacesAndNewlines)

        guard !text.isEmpty else {
            throw PromptEngineError.invalidOutput("The local model returned no usable prompt text.")
        }

        for sentinel in systemEchoSentinels {
            if text.contains(sentinel), !draft.contains(sentinel) {
                throw PromptEngineError.invalidOutput("The local model echoed its system instructions instead of rewriting the draft.")
            }
        }

        return text
    }

    /// Conservative token estimate matching `crates/hewn-core/src/rewrite.rs`.
    static func estimateTokens(_ text: String) -> Int {
        var asciiChars = 0
        var nonASCIIChars = 0
        var whitespaceChars = 0
        for scalar in text.unicodeScalars {
            if scalar.isASCII {
                asciiChars += 1
                if CharacterSet.whitespacesAndNewlines.contains(scalar) {
                    whitespaceChars += 1
                }
            } else {
                nonASCIIChars += 1
            }
        }
        return (asciiChars + 2) / 3 + nonASCIIChars + (whitespaceChars + 3) / 4
    }

    private static func stripControlMarkers(_ input: String) -> String {
        var text = input
        // Repeat because removing one marker can join pieces of another.
        while let marker = allControlMarkers.first(where: { text.contains($0) }) {
            text = text.replacingOccurrences(of: marker, with: "")
        }
        return text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private static func stripEchoedDraftSection(_ text: String, draft: String) -> String {
        let lower = text.lowercased()
        let draftHeaders = ["original draft:", "raw draft:", "dictated draft:", "draft:"]
        guard draftHeaders.contains(where: { lower.hasPrefix($0) }),
              !draftHeaders.contains(where: { draft.lowercased().hasPrefix($0) }) else {
            return text
        }
        let rewriteMarkers = [
            "upgraded prompt:",
            "rewritten prompt:",
            "improved prompt:",
            "enhanced prompt:",
            "paste-ready prompt:",
            "sharper prompt:",
        ]
        var cursor = text.startIndex
        while cursor < text.endIndex {
            let lineEnd = text[cursor...].firstIndex(of: "\n") ?? text.endIndex
            let line = text[cursor..<lineEnd].trimmingCharacters(in: .whitespaces)
            let bare = stripMarkdownEmphasis(line).lowercased()
            for marker in rewriteMarkers where bare.hasPrefix(marker) {
                let afterHeaderInLine = stripInlineHeaderValue(line, markerLength: marker.count)
                let restStart = lineEnd < text.endIndex ? text.index(after: lineEnd) : text.endIndex
                let remainder = text[restStart...].trimmingCharacters(in: .whitespacesAndNewlines)
                let combined = [afterHeaderInLine, remainder].filter { !$0.isEmpty }.joined(separator: "\n")
                if !combined.isEmpty {
                    return combined
                }
            }
            if lineEnd == text.endIndex { break }
            cursor = text.index(after: lineEnd)
        }
        return text
    }

    private static func stripLeadingMetaLabels(_ input: String, draft: String) -> String {
        var text = input.trimmingCharacters(in: .whitespacesAndNewlines)
        let draftLower = draft.lowercased()
        let exactPrefixes = [
            "here is the rewritten prompt:",
            "here's the rewritten prompt:",
            "here is your rewritten prompt:",
            "here's your rewritten prompt:",
            "here is the upgraded prompt:",
            "here's the upgraded prompt:",
            "here is your upgraded prompt:",
            "here's your upgraded prompt:",
            "here is the improved prompt:",
            "here's the improved prompt:",
            "here is your improved prompt:",
            "here's your improved prompt:",
            "here is the enhanced prompt:",
            "here's the enhanced prompt:",
            "here is the sharper prompt:",
            "here's the sharper prompt:",
            "here is the paste-ready prompt:",
            "here's the paste-ready prompt:",
            "sure, here is the rewritten prompt:",
            "sure, here's the rewritten prompt:",
            "sure, here is the upgraded prompt:",
            "sure, here's the upgraded prompt:",
            "rewritten prompt:",
            "upgraded prompt:",
            "improved prompt:",
            "enhanced prompt:",
            "paste-ready prompt:",
            "sharper prompt:",
            "ambitious prompt:",
            "final prompt:",
            "prompt:",
        ]

        for _ in 0..<2 {
            let lineEnd = text.firstIndex(of: "\n") ?? text.endIndex
            let firstLine = String(text[..<lineEnd]).trimmingCharacters(in: .whitespaces)
            let strippedLine = stripMarkdownEmphasis(firstLine)
            let normalized = strippedLine.lowercased()

            guard let matched = exactPrefixes.first(where: { normalized.hasPrefix($0) }),
                  !draftLower.hasPrefix(matched) else {
                break
            }
            let sameLineTail = stripInlineHeaderValue(firstLine, markerLength: matched.count)
            let nextLineTail = lineEnd < text.endIndex
                ? String(text[text.index(after: lineEnd)...]).trimmingCharacters(in: .whitespacesAndNewlines)
                : ""
            let candidate = [sameLineTail, nextLineTail]
                .filter { !$0.isEmpty }
                .joined(separator: "\n")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if candidate.isEmpty {
                break
            }
            text = candidate
        }
        return text
    }

    private static func stripTrailingModeBMeta(_ text: String, draft: String) -> String {
        let draftLower = draft.lowercased()
        let metaMarkers = ["lever used:", "missing inputs:", "missing inputs / checks:", "why this is better:"]
        var searchStart = text.startIndex
        while let blankRange = text.range(of: "\n\n", range: searchStart..<text.endIndex) {
            let tailStart = blankRange.upperBound
            let lineEnd = text[tailStart...].firstIndex(of: "\n") ?? text.endIndex
            let firstLine = stripMarkdownEmphasis(
                text[tailStart..<lineEnd].trimmingCharacters(in: .whitespaces)
            ).lowercased()
            if let matched = metaMarkers.first(where: { firstLine.hasPrefix($0) }),
               !draftLower.contains(matched) {
                let prefix = String(text[..<blankRange.lowerBound]).trimmingCharacters(in: .whitespacesAndNewlines)
                if !prefix.isEmpty {
                    return prefix
                }
            }
            searchStart = tailStart
        }
        return text
    }

    private static func stripMarkdownEmphasis(_ s: String) -> String {
        var out = s.trimmingCharacters(in: .whitespaces)
        if out.hasPrefix("#") {
            out = String(out.drop(while: { $0 == "#" })).trimmingCharacters(in: .whitespaces)
        }
        while out.hasPrefix("**") || out.hasPrefix("__") {
            out = String(out.dropFirst(2))
        }
        while out.hasSuffix("**") || out.hasSuffix("__") {
            out = String(out.dropLast(2))
        }
        if out.hasPrefix("*"), out.hasSuffix("*"), out.count >= 2 {
            out = String(out.dropFirst().dropLast())
        }
        return out.trimmingCharacters(in: .whitespaces)
    }

    private static func stripInlineHeaderValue(_ rawLine: String, markerLength: Int) -> String {
        var line = rawLine.trimmingCharacters(in: .whitespaces)
        if line.hasPrefix("#") {
            line = String(line.drop(while: { $0 == "#" })).trimmingCharacters(in: .whitespaces)
        }
        while line.hasPrefix("**") || line.hasPrefix("__") {
            line = String(line.dropFirst(2))
        }
        if line.hasPrefix("*"), line.count >= 2 {
            line = String(line.dropFirst())
        }
        guard line.count >= markerLength else { return "" }
        let start = line.index(line.startIndex, offsetBy: markerLength)
        var tail = String(line[start...]).trimmingCharacters(in: .whitespaces)
        while tail.hasPrefix("**") || tail.hasPrefix("__") || tail.hasPrefix("*") {
            tail = tail.hasPrefix("*") && !tail.hasPrefix("**")
                ? String(tail.dropFirst()).trimmingCharacters(in: .whitespaces)
                : String(tail.dropFirst(2)).trimmingCharacters(in: .whitespaces)
        }
        return tail
    }

    private static func stripWrappingCodeFence(_ input: String) -> String {
        let trimmed = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.hasPrefix("```"), trimmed.hasSuffix("```"), trimmed.count >= 6 else {
            return trimmed
        }
        let afterOpen = trimmed.index(trimmed.startIndex, offsetBy: 3)
        let closeStart = trimmed.index(trimmed.endIndex, offsetBy: -3)
        guard afterOpen <= closeStart else { return trimmed }
        let innerWithLang = trimmed[afterOpen..<closeStart]
        guard let firstNewline = innerWithLang.firstIndex(of: "\n") else {
            return trimmed
        }
        let lang = innerWithLang[..<firstNewline]
            .trimmingCharacters(in: .whitespaces)
            .lowercased()
        let allowedLangs: Set<String> = ["", "text", "txt", "markdown", "md", "prompt"]
        guard allowedLangs.contains(lang) else {
            return trimmed
        }
        let body = String(innerWithLang[innerWithLang.index(after: firstNewline)...])
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !body.isEmpty, !body.contains("```") else {
            return trimmed
        }
        return body
    }

    private static func stripWrappingQuotes(_ input: String) -> String {
        let trimmed = input.trimmingCharacters(in: .whitespacesAndNewlines)
        let pairs: [(Character, Character)] = [("\"", "\""), ("\u{201C}", "\u{201D}")]
        for (open, close) in pairs where trimmed.count >= 2 && trimmed.first == open && trimmed.last == close {
            let inner = trimmed.dropFirst().dropLast()
            if !inner.contains(open), !inner.contains(close) {
                return String(inner).trimmingCharacters(in: .whitespacesAndNewlines)
            }
        }
        return trimmed
    }

    private static func workerThreadCount() -> Int {
        max(2, min(8, ProcessInfo.processInfo.activeProcessorCount - 1))
    }

    private static func isRegularExecutableFile(_ url: URL) -> Bool {
        guard url.isFileURL else { return false }
        var st = stat()
        guard lstat(url.path, &st) == 0 else { return false }
        let fileType = st.st_mode & S_IFMT
        guard fileType == S_IFREG else { return false }
        return (st.st_mode & 0o111) != 0
    }

    private static func failureDetail(stdout: String, stderr: String) -> String {
        let source = stderr.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? stdout : stderr
        let trimmed = source.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.count <= maxStderrDetailChars {
            return trimmed
        }
        let end = trimmed.index(trimmed.startIndex, offsetBy: maxStderrDetailChars)
        return String(trimmed[..<end]) + "…"
    }

    // MARK: - Private Prompt File

    private static func writePrivatePromptFile(_ content: String, in directory: URL) throws -> URL {
        do {
            try FileManager.default.createDirectory(
                at: directory,
                withIntermediateDirectories: true,
                attributes: [.posixPermissions: 0o700]
            )
        } catch {
            throw PromptEngineError.tempFileFailed(error.localizedDescription)
        }

        let filename = "prompt-\(getpid())-\(UUID().uuidString.lowercased()).txt"
        let url = directory.appendingPathComponent(filename, isDirectory: false)
        let path = url.path
        let fd = path.withCString { cPath in
            open(cPath, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, mode_t(0o600))
        }
        guard fd >= 0 else {
            throw PromptEngineError.tempFileFailed(String(cString: strerror(errno)))
        }

        var closed = false
        var succeeded = false
        defer {
            if !closed {
                _ = close(fd)
            }
            if !succeeded {
                _ = unlink(path)
            }
        }

        if fchmod(fd, mode_t(0o600)) != 0 {
            throw PromptEngineError.tempFileFailed(String(cString: strerror(errno)))
        }

        let bytes = Array(content.utf8)
        var offset = 0
        while offset < bytes.count {
            let written = bytes.withUnsafeBytes { rawBuffer -> Int in
                guard let base = rawBuffer.baseAddress?.assumingMemoryBound(to: UInt8.self) else {
                    return 0
                }
                return write(fd, base.advanced(by: offset), bytes.count - offset)
            }
            if written < 0 {
                if errno == EINTR { continue }
                throw PromptEngineError.tempFileFailed(String(cString: strerror(errno)))
            }
            if written == 0 {
                throw PromptEngineError.tempFileFailed("Short write to private prompt file.")
            }
            offset += written
        }

        closed = true
        if close(fd) != 0 {
            throw PromptEngineError.tempFileFailed(String(cString: strerror(errno)))
        }
        succeeded = true
        return url
    }

    // MARK: - Minimal GGUF Header Inspection

    static func inspectGGUF(at url: URL) throws -> ModelMetadata {
        let handle: FileHandle
        do {
            handle = try FileHandle(forReadingFrom: url)
        } catch {
            throw PromptEngineError.invalidModel("Cannot open model file (\(error.localizedDescription)).")
        }
        defer {
            try? handle.close()
        }

        var st = stat()
        guard fstat(handle.fileDescriptor, &st) == 0 else {
            throw PromptEngineError.invalidModel("Cannot inspect model file.")
        }
        guard (st.st_mode & S_IFMT) == S_IFREG else {
            throw PromptEngineError.invalidModel("Model path is not a regular file.")
        }
        let fileSize = UInt64(max(0, st.st_size))
        guard fileSize >= 32 else {
            throw PromptEngineError.invalidModel("Model file is too small to be a valid GGUF.")
        }

        var cursor = GGUFCursor(handle: handle, fileSize: fileSize)
        let magic = try cursor.readBytes(4)
        guard magic == Array("GGUF".utf8) else {
            throw PromptEngineError.invalidModel("Missing GGUF magic header.")
        }
        let version = try cursor.readUInt32()
        guard version == 2 || version == 3 else {
            throw PromptEngineError.invalidModel("Unsupported GGUF version \(version).")
        }
        _ = try cursor.readUInt64() // tensor_count
        let metadataCount = try cursor.readUInt64()
        guard metadataCount <= cursor.remaining / 12 + 1 else {
            throw PromptEngineError.invalidModel("GGUF metadata count exceeds file size.")
        }

        var isSmol = false
        var architecture: String?
        var chatTemplate: String?
        var contextLengths: [String: Int] = [:]

        for _ in 0..<metadataCount {
            let key = try cursor.readString(maxLength: maxGGUFKeyBytes)
            let valueType = try cursor.readUInt32()
            if key == "general.name" || key == "general.architecture" || key == "tokenizer.chat_template" {
                guard valueType == 8 else {
                    throw PromptEngineError.invalidModel("Expected string value for GGUF key \(key).")
                }
                let value = try cursor.readString(maxLength: maxGGUFStringBytes)
                if key == "general.architecture" {
                    architecture = value
                } else if key == "general.name" {
                    isSmol = value.lowercased().contains("smollm2")
                } else {
                    chatTemplate = value
                }
            } else if key.hasSuffix(".context_length") {
                if let length = try readContextLengthValue(cursor: &cursor, valueType: valueType) {
                    contextLengths[key] = length
                }
            } else {
                try skipGGUFValue(cursor: &cursor, valueType: valueType)
            }
        }

        let contextLength: Int? = architecture.flatMap { arch in
            contextLengths["\(arch).context_length"]
        }
        return ModelMetadata(
            isSmol: isSmol, architecture: architecture,
            contextLength: contextLength,
            chatTemplate: chatTemplate
        )
    }

    private static func ggufScalarSize(_ valueType: UInt32) -> UInt64? {
        switch valueType {
        case 0, 1, 7: return 1 // u8, i8, bool
        case 2, 3: return 2    // u16, i16
        case 4, 5, 6: return 4 // u32, i32, f32
        case 10, 11, 12: return 8 // u64, i64, f64
        default: return nil
        }
    }

    private static func readContextLengthValue(
        cursor: inout GGUFCursor,
        valueType: UInt32
    ) throws -> Int? {
        switch valueType {
        case 4:
            return Int(exactly: try cursor.readUInt32())
        case 5:
            let signed = Int32(bitPattern: try cursor.readUInt32())
            return signed > 0 ? Int(signed) : nil
        case 10:
            return Int(exactly: try cursor.readUInt64())
        case 11:
            let signed = Int64(bitPattern: try cursor.readUInt64())
            return signed > 0 ? Int(exactly: signed) : nil
        default:
            try skipGGUFValue(cursor: &cursor, valueType: valueType)
            return nil
        }
    }

    private static func skipGGUFValue(cursor: inout GGUFCursor, valueType: UInt32) throws {
        if valueType == 8 {
            let len = try cursor.readUInt64()
            try cursor.skip(len)
            return
        }
        if valueType == 9 {
            let elementType = try cursor.readUInt32()
            let count = try cursor.readUInt64()
            if let size = ggufScalarSize(elementType) {
                let (total, overflow) = count.multipliedReportingOverflow(by: size)
                guard !overflow else {
                    throw PromptEngineError.invalidModel("GGUF array size overflow.")
                }
                try cursor.skip(total)
                return
            }
            guard count <= cursor.remaining else {
                throw PromptEngineError.invalidModel("File ended inside GGUF array.")
            }
            switch elementType {
            case 8:
                for _ in 0..<count {
                    let len = try cursor.readUInt64()
                    try cursor.skip(len)
                }
                return
            case 9:
                throw PromptEngineError.invalidModel("Nested GGUF arrays are not supported.")
            default:
                throw PromptEngineError.invalidModel("Unknown GGUF array element type \(elementType).")
            }
        }
        guard let size = ggufScalarSize(valueType) else {
            throw PromptEngineError.invalidModel("Unknown GGUF metadata value type \(valueType).")
        }
        try cursor.skip(size)
    }

    private struct GGUFCursor {
        private static let chunkSize = 128 * 1024
        let handle: FileHandle
        let fileSize: UInt64
        private var buffer: [UInt8] = []
        private var bufferOffset = 0
        private var fileOffset: UInt64 = 0

        var remaining: UInt64 {
            let unreadInBuffer = UInt64(buffer.count - bufferOffset)
            return (fileSize >= fileOffset ? fileSize - fileOffset : 0) + unreadInBuffer
        }

        init(handle: FileHandle, fileSize: UInt64) {
            self.handle = handle
            self.fileSize = fileSize
        }

        mutating func readBytes(_ count: Int) throws -> [UInt8] {
            guard count >= 0, UInt64(count) <= remaining else {
                throw PromptEngineError.invalidModel("File ended inside GGUF metadata.")
            }
            if count == 0 { return [] }
            var out: [UInt8] = []
            out.reserveCapacity(count)
            while out.count < count {
                let needed = count - out.count
                let available = buffer.count - bufferOffset
                if available == 0 {
                    try refill()
                    continue
                }
                let take = min(needed, available)
                out.append(contentsOf: buffer[bufferOffset..<(bufferOffset + take)])
                bufferOffset += take
            }
            return out
        }

        mutating func skip(_ count: UInt64) throws {
            guard count <= remaining else {
                throw PromptEngineError.invalidModel("File ended inside GGUF metadata.")
            }
            var left = count
            let available = UInt64(buffer.count - bufferOffset)
            if left <= available {
                bufferOffset += Int(left)
                return
            }
            left -= available
            bufferOffset = 0
            buffer.removeAll(keepingCapacity: true)
            let target = fileOffset + left
            do {
                try handle.seek(toOffset: target)
                fileOffset = target
            } catch {
                throw PromptEngineError.invalidModel("Could not seek inside GGUF metadata.")
            }
        }

        mutating func readUInt32() throws -> UInt32 {
            let b = try readBytes(4)
            return UInt32(b[0])
                | (UInt32(b[1]) << 8)
                | (UInt32(b[2]) << 16)
                | (UInt32(b[3]) << 24)
        }

        mutating func readUInt64() throws -> UInt64 {
            let b = try readBytes(8)
            return UInt64(b[0])
                | (UInt64(b[1]) << 8)
                | (UInt64(b[2]) << 16)
                | (UInt64(b[3]) << 24)
                | (UInt64(b[4]) << 32)
                | (UInt64(b[5]) << 40)
                | (UInt64(b[6]) << 48)
                | (UInt64(b[7]) << 56)
        }

        mutating func readString(maxLength: Int) throws -> String {
            let len = try readUInt64()
            guard len <= UInt64(maxLength) else {
                throw PromptEngineError.invalidModel("GGUF metadata string exceeds limit.")
            }
            let bytes = try readBytes(Int(len))
            guard let value = String(bytes: bytes, encoding: .utf8) else {
                throw PromptEngineError.invalidModel("Invalid UTF-8 inside GGUF metadata.")
            }
            return value
        }

        private mutating func refill() throws {
            let chunk: Data?
            do {
                chunk = try handle.read(upToCount: Self.chunkSize)
            } catch {
                throw PromptEngineError.invalidModel("Could not read GGUF metadata.")
            }
            guard let chunk, !chunk.isEmpty else {
                throw PromptEngineError.invalidModel("File ended inside GGUF metadata.")
            }
            buffer = Array(chunk)
            bufferOffset = 0
            fileOffset += UInt64(chunk.count)
        }
    }

    // MARK: - Sandboxed Process Execution

    private struct WorkerResult: Sendable {
        let exitCode: Int32
        let stdout: String
        let stderr: String
        let stdoutOverflow: Bool
    }

    private final class ProcessController: @unchecked Sendable {
        private let lock = NSLock()
        private var process: Process?
        private var finished = false
        private var cancelled = false
        private var timedOut = false
        private var stdoutOverflow = false
        private var timeoutItem: DispatchWorkItem?
        private var killItem: DispatchWorkItem?

        func launch(
            _ process: Process,
            timeout: TimeInterval,
            terminationHandler: @escaping @Sendable (Int32) -> Void
        ) throws {
            let shouldCancel: Bool
            lock.lock()
            shouldCancel = cancelled
            if !shouldCancel {
                self.process = process
                process.terminationHandler = { [weak self] proc in
                    let status = proc.terminationStatus
                    self?.markFinished()
                    terminationHandler(status)
                }
                do {
                    try process.run()
                } catch {
                    self.process = nil
                    self.finished = true
                    lock.unlock()
                    throw PromptEngineError.launchFailed(error.localizedDescription)
                }

                let timeoutWork = DispatchWorkItem { [weak self] in
                    self?.requestStop(timedOut: true)
                }
                self.timeoutItem = timeoutWork
                DispatchQueue.global(qos: .userInitiated).asyncAfter(
                    deadline: .now() + timeout,
                    execute: timeoutWork
                )
            }
            lock.unlock()

            if shouldCancel {
                throw CancellationError()
            }
        }

        func cancel() {
            requestStop(cancelled: true)
        }

        func markStdoutOverflow() {
            requestStop(overflow: true)
        }

        func stopOutcome() -> (cancelled: Bool, timedOut: Bool, stdoutOverflow: Bool) {
            lock.lock()
            defer { lock.unlock() }
            return (cancelled, timedOut, stdoutOverflow)
        }

        private func markFinished() {
            lock.lock()
            finished = true
            process = nil
            timeoutItem?.cancel()
            timeoutItem = nil
            killItem?.cancel()
            killItem = nil
            lock.unlock()
        }

        private func requestStop(
            cancelled: Bool = false,
            timedOut: Bool = false,
            overflow: Bool = false
        ) {
            lock.lock()
            if cancelled { self.cancelled = true }
            if timedOut { self.timedOut = true }
            if overflow { self.stdoutOverflow = true }
            guard !finished, let proc = process else {
                lock.unlock()
                return
            }
            let pid = proc.processIdentifier
            if proc.isRunning {
                proc.terminate()
            }
            if killItem == nil {
                let work = DispatchWorkItem { [weak self] in
                    guard let self else { return }
                    self.lock.lock()
                    if !self.finished, self.process?.isRunning == true, pid > 0 {
                        _ = kill(pid, SIGKILL)
                    }
                    self.lock.unlock()
                }
                killItem = work
                DispatchQueue.global(qos: .userInitiated).asyncAfter(
                    deadline: .now() + .nanoseconds(Int(PromptEngine.killGraceNanoseconds)),
                    execute: work
                )
            }
            lock.unlock()
        }
    }

    private final class BoundedBuffer: @unchecked Sendable {
        private let lock = NSLock()
        private let limit: Int
        private var data = Data()
        private var overflowed = false

        init(limit: Int) {
            self.limit = limit
        }

        /// Returns `true` the first time appending exceeds `limit`.
        func append(_ chunk: Data) -> Bool {
            lock.lock()
            defer { lock.unlock() }
            if overflowed { return false }
            if data.count + chunk.count > limit {
                let remaining = max(0, limit - data.count)
                if remaining > 0 {
                    data.append(chunk.prefix(remaining))
                }
                overflowed = true
                return true
            }
            data.append(chunk)
            return false
        }

        func snapshot() -> (data: Data, overflowed: Bool) {
            lock.lock()
            defer { lock.unlock() }
            return (data, overflowed)
        }
    }

    private static func runSandboxedWorker(
        worker: URL,
        arguments: [String],
        timeout: TimeInterval
    ) async throws -> WorkerResult {
        let controller = ProcessController()

        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<WorkerResult, Error>) in
                let process = Process()
                process.executableURL = URL(fileURLWithPath: sandboxWrapperPath)
                process.arguments = ["-p", sandboxProfile, worker.path] + arguments
                process.environment = [
                    "PATH": "/usr/bin:/bin",
                    "LC_ALL": "C",
                ]
                process.standardInput = FileHandle.nullDevice

                let stdoutPipe = Pipe()
                let stderrPipe = Pipe()
                process.standardOutput = stdoutPipe
                process.standardError = stderrPipe

                let stdoutBuffer = BoundedBuffer(limit: maxStdoutBytes)
                let stderrBuffer = BoundedBuffer(limit: maxStderrBytes)
                let exitBox = ExitCodeBox()
                let group = DispatchGroup()

                group.enter() // process exit
                do {
                    try controller.launch(process, timeout: timeout) { status in
                        exitBox.set(status)
                        group.leave()
                    }
                } catch {
                    group.leave()
                    try? stdoutPipe.fileHandleForReading.close()
                    try? stdoutPipe.fileHandleForWriting.close()
                    try? stderrPipe.fileHandleForReading.close()
                    try? stderrPipe.fileHandleForWriting.close()
                    continuation.resume(throwing: error)
                    return
                }

                // Close parent write ends so reader loops observe EOF cleanly.
                try? stdoutPipe.fileHandleForWriting.close()
                try? stderrPipe.fileHandleForWriting.close()

                let stdoutHandle = stdoutPipe.fileHandleForReading
                let stderrHandle = stderrPipe.fileHandleForReading

                group.enter()
                DispatchQueue.global(qos: .userInitiated).async {
                    defer {
                        try? stdoutHandle.close()
                        group.leave()
                    }
                    drainPipe(stdoutHandle, into: stdoutBuffer) {
                        controller.markStdoutOverflow()
                    }
                }

                group.enter()
                DispatchQueue.global(qos: .userInitiated).async {
                    defer {
                        try? stderrHandle.close()
                        group.leave()
                    }
                    drainPipe(stderrHandle, into: stderrBuffer, onFirstOverflow: nil)
                }

                group.notify(queue: .global(qos: .userInitiated)) {
                    let outcome = controller.stopOutcome()
                    if outcome.cancelled {
                        continuation.resume(throwing: CancellationError())
                        return
                    }
                    if outcome.timedOut {
                        continuation.resume(throwing: PromptEngineError.timedOut)
                        return
                    }
                    let out = stdoutBuffer.snapshot()
                    let err = stderrBuffer.snapshot()
                    continuation.resume(returning: WorkerResult(
                        exitCode: exitBox.get(),
                        stdout: String(decoding: out.data, as: UTF8.self),
                        stderr: String(decoding: err.data, as: UTF8.self),
                        stdoutOverflow: outcome.stdoutOverflow || out.overflowed
                    ))
                }
            }
        } onCancel: {
            controller.cancel()
        }
    }

    private final class ExitCodeBox: @unchecked Sendable {
        private let lock = NSLock()
        private var code: Int32 = -1

        func set(_ value: Int32) {
            lock.lock()
            code = value
            lock.unlock()
        }

        func get() -> Int32 {
            lock.lock()
            defer { lock.unlock() }
            return code
        }
    }

    private static func drainPipe(
        _ handle: FileHandle,
        into buffer: BoundedBuffer,
        onFirstOverflow: (() -> Void)?
    ) {
        while true {
            let chunk: Data?
            do {
                chunk = try handle.read(upToCount: 65_536)
            } catch {
                break
            }
            guard let chunk, !chunk.isEmpty else {
                break
            }
            if buffer.append(chunk) {
                onFirstOverflow?()
            }
        }
    }
}
