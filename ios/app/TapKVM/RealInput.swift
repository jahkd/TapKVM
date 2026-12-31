import UIKit

/// The names of the keys of a real keyboard for the box, by their places (USB HID usages).
/// A key that is missing here stays with iOS.
private let hardKeys: [UIKeyboardHIDUsage: String] = {
    var all: [UIKeyboardHIDUsage: String] = [
        .keyboardReturnOrEnter: "Enter", .keyboardEscape: "Escape", .keyboardDeleteOrBackspace: "Backspace", .keyboardTab: "Tab", .keyboardSpacebar: "Space",
        .keyboardHyphen: "Minus", .keyboardEqualSign: "Equal", .keyboardOpenBracket: "BracketLeft", .keyboardCloseBracket: "BracketRight",
        .keyboardBackslash: "Backslash", .keyboardSemicolon: "Semicolon", .keyboardQuote: "Quote", .keyboardGraveAccentAndTilde: "Backquote",
        .keyboardComma: "Comma", .keyboardPeriod: "Period", .keyboardSlash: "Slash", .keyboardCapsLock: "CapsLock",
        .keyboardPrintScreen: "PrintScreen", .keyboardScrollLock: "ScrollLock", .keyboardPause: "Pause", .keyboardInsert: "Insert",
        .keyboardHome: "Home", .keyboardPageUp: "PageUp", .keyboardDeleteForward: "Delete", .keyboardEnd: "End", .keyboardPageDown: "PageDown",
        .keyboardRightArrow: "ArrowRight", .keyboardLeftArrow: "ArrowLeft", .keyboardDownArrow: "ArrowDown", .keyboardUpArrow: "ArrowUp",
        .keypadNumLock: "NumLock", .keypadSlash: "NumpadDivide", .keypadAsterisk: "NumpadMultiply", .keypadHyphen: "NumpadSubtract",
        .keypadPlus: "NumpadAdd", .keypadEnter: "NumpadEnter", .keypadPeriod: "NumpadDecimal", .keyboardApplication: "ContextMenu",
        .keyboardLeftControl: "ControlLeft", .keyboardLeftShift: "ShiftLeft", .keyboardLeftAlt: "AltLeft", .keyboardLeftGUI: "MetaLeft",
        .keyboardRightControl: "ControlRight", .keyboardRightShift: "ShiftRight", .keyboardRightAlt: "AltRight", .keyboardRightGUI: "MetaRight",
    ]
    // The numbers of these keys follow each other.
    func row(_ first: UIKeyboardHIDUsage, _ names: [String]) {
        for (i, n) in names.enumerated() { if let u = UIKeyboardHIDUsage(rawValue: first.rawValue + i) { all[u] = n } }
    }
    row(.keyboardA, "ABCDEFGHIJKLMNOPQRSTUVWXYZ".map { "Key\($0)" })
    row(.keyboard1, "1234567890".map { "Digit\($0)" })
    row(.keyboardF1, (1...12).map { "F\($0)" })
    row(.keyboardF13, (13...24).map { "F\($0)" })
    // Japanese and Korean keyboards.
    row(.keyboardInternational1, ["IntlRo", "KanaMode", "IntlYen", "Convert", "NonConvert"])
    row(.keyboardLANG1, ["Lang1", "Lang2"])
    all[.keyboardNonUSBackslash] = "IntlBackslash"
    row(.keypad1, "1234567890".map { "Numpad\($0)" })
    return all
}()

func hardKey(_ usage: UIKeyboardHIDUsage) -> String? { hardKeys[usage] }

/// What a real mouse does on the source. Places are from 0 to 1 on the picture.
@MainActor
protocol RealMouseOut: AnyObject {
    func at(_ x: Double, _ y: Double, _ buttons: Int)
    func by(_ dx: Double, _ dy: Double, _ buttons: Int)
    func turn(_ x: Double, _ y: Double, _ buttons: Int, _ steps: Int)
}

extension AppModel: RealMouseOut {}

/// A mouse or a trackpad at an iPad, as RealMouse.kt of the Android app: the pointer of the
/// source follows it, and each button and the wheel are those of the source.
@MainActor
final class RealMouse {
    private let out: RealMouseOut
    private let relative: Bool
    private var last: CGPoint?
    private var held = 0
    private var rest = 0.0

    init(_ out: RealMouseOut, relative: Bool) { (self.out, self.relative) = (out, relative) }

    /// The pointer is at `x`, `y` from 0 to 1. Each change goes out once.
    func move(_ x: Double, _ y: Double, _ buttons: Int) {
        let p = CGPoint(x: min(max(x, 0), 1), y: min(max(y, 0), 1))
        let before = last
        if p == before, buttons == held { return }
        (last, held) = (p, buttons)
        if !relative { return out.at(p.x, p.y, buttons) }
        out.by(before.map { p.x - $0.x } ?? 0, before.map { p.y - $0.y } ?? 0, buttons)
    }

    /// Steps of the wheel, + is up. A trackpad turns it in small parts: they go out as whole steps.
    func wheel(_ up: Double) {
        rest += up
        let steps = rest.rounded(.towardZero)
        if steps == 0 { return }
        rest -= steps
        let p = last ?? .zero
        out.turn(p.x, p.y, held, Int(steps))
    }

    /// The pointer left the picture, or the viewer closes: no button stays down.
    func gone() {
        if held != 0, let p = last { move(p.x, p.y, 0) }
        (last, rest) = (nil, 0)
    }
}

/// The buttons as in the messages to the box.
func buttons(_ mask: UIEvent.ButtonMask) -> Int {
    (mask.contains(.primary) ? MouseButton.left : 0) | (mask.contains(.secondary) ? MouseButton.right : 0) | (mask.contains(.button(3)) ? MouseButton.middle : 0)
        | (mask.contains(.button(4)) ? MouseButton.back : 0) | (mask.contains(.button(5)) ? MouseButton.forward : 0)
}
