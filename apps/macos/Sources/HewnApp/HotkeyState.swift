import Foundation

/// Pure modifier tracker for the global Option push-to-talk monitor.
///
/// Tracks **physical** Option transitions separately from whether the press is still a clean
/// stand-alone dictation tap. A press that begins with Command/Control/Shift held is dirty from
/// the start and never becomes a clean Option press when those modifiers are released while
/// Option remains down. Any chord/key while a clean press is down invalidates it until the
/// physical Option key is fully released.
enum HotkeyTransition: Equatable, Sendable {
    case none
    case optionDown
    case optionUp
    case optionComboCancel
    case otherInput
}

struct HotkeyModifierState: Equatable, Sendable {
    private(set) var optionPhysicalDown = false
    private var optionPressAccepted = false
    private var chordNotified = false

    mutating func handleFlagsChanged(isOption: Bool, hasOtherMods: Bool) -> HotkeyTransition {
        if isOption && !optionPhysicalDown {
            optionPhysicalDown = true
            if hasOtherMods {
                // Option was pressed as part of a chord (for example Cmd→Option→release Cmd
                // while Option stays down). It must stay dirty until Option is fully released.
                optionPressAccepted = false
                chordNotified = true
                return .none
            }
            optionPressAccepted = true
            chordNotified = false
            return .optionDown
        }
        if isOption && optionPhysicalDown {
            if hasOtherMods && optionPressAccepted && !chordNotified {
                optionPressAccepted = false
                chordNotified = true
                return .optionComboCancel
            }
            return .none
        }
        if !isOption && optionPhysicalDown {
            let accepted = optionPressAccepted && !chordNotified
            optionPhysicalDown = false
            optionPressAccepted = false
            chordNotified = false
            return accepted ? .optionUp : .none
        }
        // Non-Option modifier FlagsChanged while Option is not physically down.
        return .otherInput
    }

    /// Non-modifier key pressed. While Option is physically down this is an Option chord; when
    /// the press was already dirty/cancelled, no duplicate callback is emitted.
    mutating func handleKeyDown() -> HotkeyTransition {
        if optionPhysicalDown {
            if optionPressAccepted && !chordNotified {
                optionPressAccepted = false
                chordNotified = true
                return .optionComboCancel
            }
            return .none
        }
        return .otherInput
    }

    /// Mouse/other input while Option may be held. Dirties an accepted press like a chord.
    mutating func handleOtherInput() -> HotkeyTransition {
        if optionPhysicalDown {
            if optionPressAccepted && !chordNotified {
                optionPressAccepted = false
                chordNotified = true
                return .optionComboCancel
            }
            return .none
        }
        return .otherInput
    }

    /// Escape cancels the active session; suppress the eventual Option release callback for the
    /// press that was in progress when Escape was pressed.
    mutating func invalidatePressForEscape() {
        if optionPhysicalDown {
            optionPressAccepted = false
            chordNotified = true
        }
    }

    mutating func reset() {
        optionPhysicalDown = false
        optionPressAccepted = false
        chordNotified = false
    }
}
