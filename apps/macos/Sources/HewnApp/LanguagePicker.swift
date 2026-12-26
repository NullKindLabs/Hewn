import AppKit
import SwiftUI

/// A bounded list keeps long language menus inside the screen on smaller displays.
struct LanguagePicker<Value: Equatable>: View {
    let label: String
    @Binding var selection: Value
    let choices: [Value]
    let title: (Value) -> String

    @Environment(\.hewnReduceMotion) private var reduceMotion
    @Environment(\.isEnabled) private var enabled
    @Environment(\.hewnAccent) private var accent
    @Environment(\.colorScheme) private var scheme
    @State private var open = false
    @State private var query = ""
    @State private var cursor = 0
    @State private var hovered: Int?
    @State private var appeared = false

    private var tint: Color { accent.palette(isDark: scheme == .dark).primaryFill }
    private var animation: Animation? { reduceMotion ? nil : .easeOut(duration: 0.16) }
    private var matches: [Int] {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return choices.indices.filter { term.isEmpty || title(choices[$0]).localizedStandardContains(term) }
    }

    var body: some View {
        HStack(spacing: 8) {
            Text(label).fixedSize().accessibilityHidden(true)
            Button {
                query = ""
                hovered = nil
                cursor = choices.firstIndex(of: selection) ?? 0
                open = true
            } label: {
                HStack(spacing: 6) {
                    Text(title(selection)).lineLimit(1).truncationMode(.tail)
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.down")
                        .font(.system(size: 10, weight: .semibold))
                        .rotationEffect(.degrees(open ? 180 : 0))
                }
                .padding(.horizontal, 10).padding(.vertical, 6)
                .background(tint.opacity(open ? 0.12 : 0.06), in: RoundedRectangle(cornerRadius: 7))
                .overlay(RoundedRectangle(cornerRadius: 7).strokeBorder(tint.opacity(open ? 0.6 : 0.18)))
                .contentShape(Rectangle())
                .animation(animation, value: open)
            }
            .buttonStyle(QuillControlStyle())
            .opacity(enabled ? 1 : 0.45)
            .accessibilityLabel(label)
            .accessibilityValue(title(selection))
            .accessibilityHint("Opens a searchable language list")
            .help(title(selection))
            .popover(isPresented: $open, arrowEdge: .bottom) { menu }
        }
    }

    private var menu: some View {
        let rows = matches
        return VStack(spacing: 6) {
            LanguageSearch(query: $query, move: { delta in
                guard !rows.isEmpty else { return }
                hovered = nil
                let position = rows.firstIndex(of: cursor) ?? 0
                cursor = rows[min(max(0, position + delta), rows.count - 1)]
            }, submit: {
                if let index = rows.contains(cursor) ? cursor : rows.first { choose(index) }
            }, cancel: { open = false })
            .frame(height: 24).padding(4)
            Divider()
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(spacing: 2) {
                        if rows.isEmpty {
                            Text("No languages found").foregroundStyle(.secondary).padding()
                        }
                        ForEach(rows, id: \.self) { index in
                            row(index).id(index)
                        }
                    }
                }
                .onAppear { proxy.scrollTo(cursor, anchor: .center) }
                .onChange(of: cursor) { proxy.scrollTo($0) }
                .onChange(of: query) { _ in
                    hovered = nil
                    cursor = matches.first ?? 0
                    proxy.scrollTo(cursor, anchor: .top)
                }
            }
        }
        .padding(8).frame(width: 278, height: 324)
        .glassTracking()
        .opacity(appeared || reduceMotion ? 1 : 0)
        .offset(y: appeared || reduceMotion ? 0 : -5)
        .onAppear { withAnimation(animation) { appeared = true } }
        .onDisappear { appeared = false }
    }

    private func choose(_ index: Int) {
        guard enabled, choices.indices.contains(index) else { return }
        open = false
        if selection != choices[index] { selection = choices[index] }
    }

    private func row(_ index: Int) -> some View {
        let selected = choices[index] == selection
        let active = (hovered ?? cursor) == index
        return Button { choose(index) } label: {
            HStack(spacing: 8) {
                Image(systemName: "checkmark").font(.caption.bold())
                    .foregroundStyle(tint).opacity(selected ? 1 : 0).accessibilityHidden(true)
                Text(title(choices[index])).multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 9).padding(.vertical, 6)
            .background(tint.opacity(active ? 0.14 : 0), in: RoundedRectangle(cornerRadius: 6))
            .animation(animation, value: active)
            .contentShape(Rectangle())
        }
        .buttonStyle(QuillControlStyle())
        .accessibilityAddTraits(selected ? .isSelected : [])
        .onHover { inside in
            if inside { hovered = index }
            else if hovered == index { hovered = nil }
        }
    }
}

// Handle navigation in the search field's own editor, leaving IME composition
// and all key events outside this popover alone.
private struct LanguageSearch: NSViewRepresentable {
    @Binding var query: String
    let move: (Int) -> Void
    let submit: () -> Void
    let cancel: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSSearchField {
        let field = NSSearchField()
        field.placeholderString = "Search languages"
        field.setAccessibilityLabel("Search languages")
        field.delegate = context.coordinator
        DispatchQueue.main.async { field.window?.makeFirstResponder(field) }
        return field
    }

    func updateNSView(_ field: NSSearchField, context: Context) {
        context.coordinator.parent = self
        if field.stringValue != query { field.stringValue = query }
    }

    final class Coordinator: NSObject, NSSearchFieldDelegate {
        var parent: LanguageSearch
        init(_ parent: LanguageSearch) { self.parent = parent }

        func controlTextDidChange(_ notification: Notification) {
            if let field = notification.object as? NSSearchField { parent.query = field.stringValue }
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
            guard !textView.hasMarkedText() else { return false }
            switch command {
            case #selector(NSResponder.moveDown(_:)): parent.move(1)
            case #selector(NSResponder.moveUp(_:)): parent.move(-1)
            case #selector(NSResponder.insertNewline(_:)): parent.submit()
            case #selector(NSResponder.cancelOperation(_:)): parent.cancel()
            default: return false
            }
            return true
        }
    }
}
