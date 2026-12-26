import AppKit
import ApplicationServices
import CoreGraphics
import Foundation

/// Resolves the target display and field frame (in AppKit screen coordinates) for positioning
/// floating controls near the active dictation target.
///
/// Lookup order:
/// 1. AX caret bounds (`kAXSelectedTextRangeAttribute` -> `kAXBoundsForRangeParameterizedAttribute`)
/// 2. AX focused element bounds (`kAXPositionAttribute` + `kAXSizeAttribute`)
/// 3. AX window bounds (`kAXWindowAttribute`, then `kAXFocusedWindowAttribute`, then `kAXMainWindowAttribute`)
/// 4. Frontmost visible layer-0 window for `target.pid` via `CGWindowListCopyWindowInfo`
/// 5. Display containing the mouse pointer (for `screen(for:)`)
/// 6. Main display (`NSScreen.main ?? NSScreen.screens.first`) (for `screen(for:)`)
///
/// Never reads text content (`kAXValueAttribute`, `kAXSelectedTextAttribute`, window titles, etc.).
/// All AX IPC calls are bounded by a per-call messaging timeout, total wall-clock budget, and
/// maximum call count.
@MainActor
enum TargetDisplay {
    nonisolated static let axPerCallTimeout: TimeInterval = 0.10
    nonisolated static let axTotalBudget: TimeInterval = 0.09
    nonisolated static let maxAXCalls = 12

    enum RectKind {
        case caret
        case element
        case window
    }

    struct AXBudget {
        let perCallTimeout: TimeInterval
        let totalBudget: TimeInterval
        let maxCalls: Int
        private let now: () -> TimeInterval
        private let deadline: TimeInterval
        private(set) var callsMade = 0
        private(set) var aborted = false
        private var consecutiveCannotComplete = 0

        init(
            perCallTimeout: TimeInterval = TargetDisplay.axPerCallTimeout,
            totalBudget: TimeInterval = TargetDisplay.axTotalBudget,
            maxCalls: Int = TargetDisplay.maxAXCalls,
            now: @escaping () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }
        ) {
            self.perCallTimeout = perCallTimeout
            self.totalBudget = totalBudget
            self.maxCalls = maxCalls
            self.now = now
            self.deadline = now() + totalBudget
        }

        mutating func nextTimeout() -> Float? {
            guard !aborted, callsMade < maxCalls else { return nil }
            let remaining = deadline - now()
            guard remaining >= 0.005 else {
                aborted = true
                return nil
            }
            return Float(min(perCallTimeout, remaining))
        }

        mutating func perform<T>(
            on element: AXUIElement,
            setTimeout: (AXUIElement, Float) -> Void = { AXUIElementSetMessagingTimeout($0, $1) },
            body: () -> (AXError, T?)
        ) -> (AXError, T?) {
            guard let timeout = nextTimeout() else {
                return (.cannotComplete, nil)
            }
            setTimeout(element, timeout)
            callsMade += 1
            let start = now()
            let (error, value) = body()
            let elapsed = now() - start
            recordOutcome(error: error, elapsed: elapsed, timeout: TimeInterval(timeout))
            return (error, value)
        }

        mutating func recordOutcome(error: AXError, elapsed: TimeInterval, timeout: TimeInterval) {
            if error == .apiDisabled {
                aborted = true
                return
            }
            if error == .cannotComplete {
                consecutiveCannotComplete += 1
                if elapsed >= timeout * 0.75 || consecutiveCannotComplete >= 2 {
                    aborted = true
                }
            } else {
                consecutiveCannotComplete = 0
            }
        }
    }

    static func screen(for target: CapturedTarget?) -> NSScreen? {
        screen(near: target.flatMap { fieldFrame(for: $0) })
    }

    static func screen(near frame: CGRect?) -> NSScreen? {
        let screens = NSScreen.screens
        let screenFrames = screens.map(\.frame)
        if let frame, let index = screenIndex(for: frame, in: screenFrames) {
            return screens[index]
        }
        if let index = screenIndex(containing: NSEvent.mouseLocation, in: screenFrames) {
            return screens[index]
        }

        if let fallback = NSScreen.main ?? screens.first {
            return fallback
        }
        return nil
    }

    static func fieldFrame(for target: CapturedTarget) -> CGRect? {
        let screens = NSScreen.screens
        guard let primaryHeight = primaryDisplayHeight(from: screens) else { return nil }
        return resolveFieldFrame(
            for: target,
            primaryHeight: primaryHeight,
            screenFrames: screens.map(\.frame)
        )
    }

    /// Converts a Quartz global rect (top-left origin of the primary display, +Y down) into
    /// AppKit global screen coordinates (bottom-left origin of the primary display, +Y up).
    static func appKitRect(fromQuartz quartzRect: CGRect, primaryHeight: CGFloat) -> CGRect? {
        guard primaryHeight.isFinite, primaryHeight > 0, isFiniteRect(quartzRect) else {
            return nil
        }
        guard quartzRect.size.width >= 0, quartzRect.size.height >= 0 else {
            return nil
        }
        return CGRect(
            x: quartzRect.origin.x,
            y: primaryHeight - (quartzRect.origin.y + quartzRect.size.height),
            width: quartzRect.size.width,
            height: quartzRect.size.height
        )
    }

    static func isValidRect(_ rect: CGRect, kind: RectKind) -> Bool {
        guard isFiniteRect(rect), rect.size.width >= 0, rect.size.height >= 0 else {
            return false
        }
        switch kind {
        case .caret:
            return rect.size.height >= 4
        case .element:
            return rect.size.width >= 4 && rect.size.height >= 4
        case .window:
            return rect.size.width >= 32 && rect.size.height >= 20
        }
    }

    /// Returns the index of the screen with the largest positive overlap with `rect`.
    /// Handles 0-width vertical caret rects (where `CGRect.intersects` would otherwise return false)
    /// and multi-display negative origins.
    static func screenIndex(for rect: CGRect, in screenFrames: [CGRect]) -> Int? {
        guard isFiniteRect(rect), rect.size.width >= 0, rect.size.height >= 0 else {
            return nil
        }
        guard rect.size.width > 0 || rect.size.height > 0 else {
            return nil
        }

        if rect.size.width > 0 && rect.size.height > 0 {
            var bestIndex: Int?
            var bestArea: CGFloat = 0
            for (index, frame) in screenFrames.enumerated() {
                let overlap = rect.intersection(frame)
                guard !overlap.isNull, !overlap.isEmpty else { continue }
                let area = overlap.width * overlap.height
                if area > bestArea {
                    bestArea = area
                    bestIndex = index
                }
            }
            return bestIndex
        }

        // Degenerate line rect (e.g. a 0-width insertion caret): check exact midpoint ownership
        // first (handles subpixel coordinates like x = -0.5 accurately), then fall back to a 1pt
        // probe overlap for partially off-screen lines, and finally closed-boundary containment
        // for a caret pinned exactly on an outer maxX/maxY edge.
        let midpoint = CGPoint(x: rect.midX, y: rect.midY)
        if let index = screenFrames.firstIndex(where: { $0.contains(midpoint) }) {
            return index
        }

        let probe = CGRect(
            x: rect.minX,
            y: rect.minY,
            width: max(rect.width, 1),
            height: max(rect.height, 1)
        )
        var bestIndex: Int?
        var bestArea: CGFloat = 0
        for (index, frame) in screenFrames.enumerated() {
            let overlap = probe.intersection(frame)
            guard !overlap.isNull, !overlap.isEmpty else { continue }
            let area = overlap.width * overlap.height
            if area > bestArea {
                bestArea = area
                bestIndex = index
            }
        }
        if let bestIndex {
            return bestIndex
        }

        return screenIndex(containing: midpoint, in: screenFrames)
    }

    static func screenIndex(containing point: CGPoint, in screenFrames: [CGRect]) -> Int? {
        guard point.x.isFinite, point.y.isFinite else { return nil }
        if let index = screenFrames.firstIndex(where: { $0.contains(point) }) {
            return index
        }
        return screenFrames.firstIndex(where: {
            point.x >= $0.minX && point.x <= $0.maxX &&
            point.y >= $0.minY && point.y <= $0.maxY
        })
    }

    /// Selects the frontmost visible layer-0 window belonging to `pid` from a front-to-back
    /// `CGWindowListCopyWindowInfo` snapshot, returning its frame in AppKit screen coordinates.
    static func frontmostWindowFrame(
        for pid: pid_t,
        in windowList: [[String: Any]],
        primaryHeight: CGFloat,
        screenFrames: [CGRect]
    ) -> CGRect? {
        guard pid > 0 else { return nil }
        for entry in windowList {
            guard let ownerPID = (entry[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value,
                  ownerPID == pid else {
                continue
            }
            guard let layer = (entry[kCGWindowLayer as String] as? NSNumber)?.intValue,
                  layer == 0 else {
                continue
            }
            if let isOnscreen = (entry[kCGWindowIsOnscreen as String] as? NSNumber)?.boolValue,
               !isOnscreen {
                continue
            }
            let alpha = (entry[kCGWindowAlpha as String] as? NSNumber)?.doubleValue ?? 1.0
            guard alpha > 0.01 else { continue }
            guard let boundsDict = entry[kCGWindowBounds as String] as? NSDictionary,
                  let quartzRect = CGRect(dictionaryRepresentation: boundsDict as CFDictionary),
                  let appKitRect = validateOnScreen(
                      quartzRect: quartzRect,
                      kind: .window,
                      primaryHeight: primaryHeight,
                      screenFrames: screenFrames
                  ) else {
                continue
            }
            return appKitRect
        }
        return nil
    }

    private static func resolveFieldFrame(
        for target: CapturedTarget,
        primaryHeight: CGFloat,
        screenFrames: [CGRect]
    ) -> CGRect? {
        guard target.pid > 0, !screenFrames.isEmpty else { return nil }
        let isSelf = target.isSelfApp || target.pid == ProcessInfo.processInfo.processIdentifier

        if !isSelf, AXIsProcessTrusted() {
            if let axFrame = resolveAXFrame(
                for: target,
                primaryHeight: primaryHeight,
                screenFrames: screenFrames
            ) {
                return axFrame
            }
        }

        if isSelf, let selfWindowFrame = visibleSelfWindowFrame(in: screenFrames) {
            return selfWindowFrame
        }

        guard let rawList = CGWindowListCopyWindowInfo(
            [.optionOnScreenOnly, .excludeDesktopElements],
            kCGNullWindowID
        ) as? [[String: Any]] else {
            return nil
        }
        return frontmostWindowFrame(
            for: target.pid,
            in: rawList,
            primaryHeight: primaryHeight,
            screenFrames: screenFrames
        )
    }

    private static func visibleSelfWindowFrame(in screenFrames: [CGRect]) -> CGRect? {
        guard let app = NSApp else { return nil }
        for candidate in [app.keyWindow, app.mainWindow] {
            guard let window = candidate, window.isVisible else { continue }
            let frame = window.frame
            if isValidRect(frame, kind: .window),
               screenIndex(for: frame, in: screenFrames) != nil {
                return frame
            }
        }
        return nil
    }

    private static func resolveAXFrame(
        for target: CapturedTarget,
        primaryHeight: CGFloat,
        screenFrames: [CGRect]
    ) -> CGRect? {
        var budget = AXBudget()
        let appElement = AXUIElementCreateApplication(target.pid)
        var seenWindows: [AXUIElement] = []
        var needsFocusedLookup = target.element == nil

        if let capturedElement = target.element {
            defer { AXUIElementSetMessagingTimeout(capturedElement, 0) }
            let result = probeElement(
                element: capturedElement,
                target: target,
                usingCapturedElement: true,
                primaryHeight: primaryHeight,
                screenFrames: screenFrames,
                seenWindows: &seenWindows,
                budget: &budget
            )
            if let frame = result.frame {
                return frame
            }
            if budget.aborted {
                return nil
            }
            needsFocusedLookup = result.invalidElement
        }

        if needsFocusedLookup, !budget.aborted {
            let (error, focused) = copyElementAttribute(
                kAXFocusedUIElementAttribute as CFString,
                from: appElement,
                budget: &budget
            )
            if error == .success, let focused {
                let result = probeElement(
                    element: focused,
                    target: target,
                    usingCapturedElement: false,
                    primaryHeight: primaryHeight,
                    screenFrames: screenFrames,
                    seenWindows: &seenWindows,
                    budget: &budget
                )
                if let frame = result.frame {
                    return frame
                }
            }
        }

        guard !budget.aborted else { return nil }
        return resolveAppWindowFrame(
            from: appElement,
            skipping: &seenWindows,
            primaryHeight: primaryHeight,
            screenFrames: screenFrames,
            budget: &budget
        )
    }

    private static func probeElement(
        element: AXUIElement,
        target: CapturedTarget,
        usingCapturedElement: Bool,
        primaryHeight: CGFloat,
        screenFrames: [CGRect],
        seenWindows: inout [AXUIElement],
        budget: inout AXBudget
    ) -> (frame: CGRect?, invalidElement: Bool) {
        // 1. AX caret bounds (skip for secure fields).
        if !target.isSecure {
            let (rangeError, liveRange) = copySelectedRange(from: element, budget: &budget)
            if rangeError == .invalidUIElement {
                return (nil, true)
            }
            let effectiveRange = liveRange ?? (usingCapturedElement ? target.selectedRange : nil)
            if !budget.aborted, let range = effectiveRange {
                let (boundsError, caretQuartz) = copyBounds(for: range, from: element, budget: &budget)
                if boundsError == .invalidUIElement {
                    return (nil, true)
                }
                if let caretQuartz,
                   let caretAppKit = validateOnScreen(
                       quartzRect: caretQuartz,
                       kind: .caret,
                       primaryHeight: primaryHeight,
                       screenFrames: screenFrames
                   ) {
                    return (caretAppKit, false)
                }
            }
        }

        if budget.aborted { return (nil, false) }

        // 2. AX focused element bounds.
        let (elementError, elementQuartz) = copyElementFrame(from: element, budget: &budget)
        if elementError == .invalidUIElement {
            return (nil, true)
        }
        if let elementQuartz,
           let elementAppKit = validateOnScreen(
               quartzRect: elementQuartz,
               kind: .element,
               primaryHeight: primaryHeight,
               screenFrames: screenFrames
           ) {
            return (elementAppKit, false)
        }

        if budget.aborted { return (nil, false) }

        // 3. AX window bounds for this element (app-level focused/main window runs next if nil).
        let (windowError, windowElement) = copyElementAttribute(
            kAXWindowAttribute as CFString,
            from: element,
            budget: &budget
        )
        if windowError == .invalidUIElement {
            return (nil, true)
        }
        if let windowElement {
            seenWindows.append(windowElement)
            let (_, windowQuartz) = copyElementFrame(from: windowElement, budget: &budget)
            if let windowQuartz,
               let windowAppKit = validateOnScreen(
                   quartzRect: windowQuartz,
                   kind: .window,
                   primaryHeight: primaryHeight,
                   screenFrames: screenFrames
               ) {
                return (windowAppKit, false)
            }
        }

        return (nil, false)
    }

    private static func resolveAppWindowFrame(
        from appElement: AXUIElement,
        skipping seenWindows: inout [AXUIElement],
        primaryHeight: CGFloat,
        screenFrames: [CGRect],
        budget: inout AXBudget
    ) -> CGRect? {
        for attribute in [kAXFocusedWindowAttribute as CFString, kAXMainWindowAttribute as CFString] {
            guard !budget.aborted else { return nil }
            let (_, window) = copyElementAttribute(attribute, from: appElement, budget: &budget)
            guard let window else { continue }
            if seenWindows.contains(where: { CFEqual($0, window) }) {
                continue
            }
            seenWindows.append(window)
            let (_, windowQuartz) = copyElementFrame(from: window, budget: &budget)
            if let windowQuartz,
               let windowAppKit = validateOnScreen(
                   quartzRect: windowQuartz,
                   kind: .window,
                   primaryHeight: primaryHeight,
                   screenFrames: screenFrames
               ) {
                return windowAppKit
            }
        }
        return nil
    }

    private static func validateOnScreen(
        quartzRect: CGRect,
        kind: RectKind,
        primaryHeight: CGFloat,
        screenFrames: [CGRect]
    ) -> CGRect? {
        guard let appKitRect = appKitRect(fromQuartz: quartzRect, primaryHeight: primaryHeight),
              isValidRect(appKitRect, kind: kind),
              screenIndex(for: appKitRect, in: screenFrames) != nil else {
            return nil
        }
        return appKitRect
    }

    private static func primaryDisplayHeight(from screens: [NSScreen]) -> CGFloat? {
        let mainDisplayID = CGMainDisplayID()
        if let primary = screens.first(where: { screenID(of: $0) == mainDisplayID }) {
            let height = primary.frame.height
            if height.isFinite, height > 0 { return height }
        }
        if let originZero = screens.first(where: { $0.frame.origin == .zero }) {
            let height = originZero.frame.height
            if height.isFinite, height > 0 { return height }
        }
        let cgHeight = CGDisplayBounds(mainDisplayID).height
        if cgHeight.isFinite, cgHeight > 0 {
            return cgHeight
        }
        return screens.first?.frame.height
    }

    private static func screenID(of screen: NSScreen) -> CGDirectDisplayID? {
        (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)
            .map { CGDirectDisplayID($0.uint32Value) }
    }

    private static func isFiniteRect(_ rect: CGRect) -> Bool {
        rect.origin.x.isFinite &&
        rect.origin.y.isFinite &&
        rect.size.width.isFinite &&
        rect.size.height.isFinite
    }

    private static func copyElementAttribute(
        _ attribute: CFString,
        from source: AXUIElement,
        budget: inout AXBudget
    ) -> (AXError, AXUIElement?) {
        budget.perform(on: source) {
            var ref: CFTypeRef?
            let error = AXUIElementCopyAttributeValue(source, attribute, &ref)
            guard error == .success, let ref, CFGetTypeID(ref) == AXUIElementGetTypeID() else {
                return (error, nil)
            }
            return (error, unsafeDowncast(ref, to: AXUIElement.self))
        }
    }

    private static func copySelectedRange(
        from element: AXUIElement,
        budget: inout AXBudget
    ) -> (AXError, CFRange?) {
        budget.perform(on: element) {
            var ref: CFTypeRef?
            let error = AXUIElementCopyAttributeValue(
                element,
                kAXSelectedTextRangeAttribute as CFString,
                &ref
            )
            guard error == .success,
                  let ref,
                  CFGetTypeID(ref) == AXValueGetTypeID() else {
                return (error, nil)
            }
            let axValue = unsafeDowncast(ref, to: AXValue.self)
            guard AXValueGetType(axValue) == .cfRange else { return (error, nil) }
            var range = CFRange()
            guard AXValueGetValue(axValue, .cfRange, &range),
                  range.location >= 0,
                  range.length >= 0 else {
                return (error, nil)
            }
            return (error, range)
        }
    }

    private static func copyBounds(
        for range: CFRange,
        from element: AXUIElement,
        budget: inout AXBudget
    ) -> (AXError, CGRect?) {
        var mutableRange = range
        guard let rangeValue = AXValueCreate(.cfRange, &mutableRange) else {
            return (.illegalArgument, nil)
        }
        return budget.perform(on: element) {
            var ref: CFTypeRef?
            let error = AXUIElementCopyParameterizedAttributeValue(
                element,
                kAXBoundsForRangeParameterizedAttribute as CFString,
                rangeValue,
                &ref
            )
            guard error == .success,
                  let ref,
                  CFGetTypeID(ref) == AXValueGetTypeID() else {
                return (error, nil)
            }
            let axValue = unsafeDowncast(ref, to: AXValue.self)
            guard AXValueGetType(axValue) == .cgRect else { return (error, nil) }
            var rect = CGRect.zero
            guard AXValueGetValue(axValue, .cgRect, &rect) else { return (error, nil) }
            return (error, rect)
        }
    }

    private static func copyElementFrame(
        from element: AXUIElement,
        budget: inout AXBudget
    ) -> (AXError, CGRect?) {
        let (posError, position) = budget.perform(on: element) { () -> (AXError, CGPoint?) in
            var ref: CFTypeRef?
            let error = AXUIElementCopyAttributeValue(
                element,
                kAXPositionAttribute as CFString,
                &ref
            )
            guard error == .success,
                  let ref,
                  CFGetTypeID(ref) == AXValueGetTypeID() else {
                return (error, nil)
            }
            let axValue = unsafeDowncast(ref, to: AXValue.self)
            guard AXValueGetType(axValue) == .cgPoint else { return (error, nil) }
            var point = CGPoint.zero
            guard AXValueGetValue(axValue, .cgPoint, &point) else { return (error, nil) }
            return (error, point)
        }
        guard posError == .success, let position else {
            return (posError, nil)
        }

        let (sizeError, size) = budget.perform(on: element) { () -> (AXError, CGSize?) in
            var ref: CFTypeRef?
            let error = AXUIElementCopyAttributeValue(
                element,
                kAXSizeAttribute as CFString,
                &ref
            )
            guard error == .success,
                  let ref,
                  CFGetTypeID(ref) == AXValueGetTypeID() else {
                return (error, nil)
            }
            let axValue = unsafeDowncast(ref, to: AXValue.self)
            guard AXValueGetType(axValue) == .cgSize else { return (error, nil) }
            var sz = CGSize.zero
            guard AXValueGetValue(axValue, .cgSize, &sz) else { return (error, nil) }
            return (error, sz)
        }
        guard sizeError == .success, let size else {
            return (sizeError, nil)
        }
        return (.success, CGRect(origin: position, size: size))
    }
}
