import Foundation
import Testing
import UIKit
@testable import TapKVM

@MainActor
private final class Moved: RealMouseOut {
    var log: [String] = []
    func at(_ x: Double, _ y: Double, _ b: Int) { log.append("at \(x) \(y) \(b)") }
    func by(_ dx: Double, _ dy: Double, _ b: Int) { log.append("by \(dx) \(dy) \(b)") }
    func turn(_ x: Double, _ y: Double, _ b: Int, _ steps: Int) { log.append("turn \(x) \(y) \(b) \(steps)") }
}

/// The default box and the typed pairing code (D232), and a real keyboard and mouse (D233).
@MainActor
struct StartTests {
    let b = Bench()
    var m: AppModel { b.m }

    private func boxes(_ address: String = "192.0.2.5:443", signedIn: Bool = true) async {
        b.e.answer("boxes", """
        [{"name":"rack","address":"\(address)","signedIn":\(signedIn),"tunnel":false,"status":"online","id":"abab"},
         {"name":"den","address":"192.0.2.6:443","signedIn":true,"tunnel":false,"status":"online","id":"cdcd"}]
        """)
        await m.poll()
    }

    @Test func theDefaultBoxOpensFullScreenWithoutControl() async {
        await boxes()
        await m.openDefault()
        #expect(m.screen == .boxes, "no default box: the list")
        m.chooseDefault(m.boxes[0])
        await boxes("192.0.2.99:443")
        #expect(m.defaultBox?.name == "rack", "it stays when its address changes")
        await m.openDefault()
        #expect(m.screen == .viewer(address: "192.0.2.99:443", name: "rack"))
        #expect(m.fullScreen)
        #expect(b.e.calls("control").isEmpty, "it only shows the box")
    }

    @Test func aRemovedBoxIsNoDefaultBox() async {
        await boxes()
        m.chooseDefault(m.boxes[0])
        m.open(.remove(address: "192.0.2.5:443", name: "rack"))
        await m.remove()
        #expect(m.defaultBox == nil)
        #expect(b.prefs.kept["default-box"] == "")
    }

    @Test func aDefaultBoxWithoutASignInAsksForIt() async {
        await boxes(signedIn: false)
        m.chooseDefault(m.boxes[0])
        await m.openDefault()
        #expect(m.sheet == .signIn(SignIn(address: "192.0.2.5:443", name: "rack")))
    }

    @Test func aPairingLinkComesBeforeTheDefaultBox() async {
        await boxes()
        m.chooseDefault(m.boxes[0])
        m.code("tapkvm://pair", fromOtherApp: true)
        await m.openDefault()
        #expect(m.screen == .boxes)
    }

    @Test func sixDigitsSignIn() async {
        await boxes(signedIn: false)
        m.open(m.boxes[0])
        await m.pairCode("12345")
        #expect(b.e.calls("pairCode").isEmpty)
        b.e.answer("pairCode", "This code is wrong.")
        await m.pairCode("654321")
        #expect(m.sheet == .signIn(SignIn(address: "192.0.2.5:443", name: "rack", error: "This code is wrong.")))
        b.e.answer("pairCode", "")
        await m.pairCode("123456")
        #expect(m.sheet == nil)
        #expect(m.note == "Signed in to rack.")
    }

    @Test func theKeyBarHasEnterNearItsStart() {
        #expect(barKeys.prefix(3).contains { $0.label == "Enter" && $0.code == "Enter" && !$0.holds })
    }

    @Test func eachKeyCountsByItsPlace() {
        #expect(hardKey(.keyboardA) == "KeyA")
        #expect(hardKey(.keyboardZ) == "KeyZ")
        #expect(hardKey(.keyboard1) == "Digit1")
        #expect(hardKey(.keyboard0) == "Digit0")
        #expect(hardKey(.keyboardF12) == "F12")
        #expect(hardKey(.keyboardF13) == "F13" && hardKey(.keyboardF24) == "F24")
        #expect(hardKey(.keyboardInternational1) == "IntlRo" && hardKey(.keyboardInternational5) == "NonConvert" && hardKey(.keyboardLANG2) == "Lang2")
        #expect(buttons([.button(4)]) == 8 && buttons([.primary, .button(5)]) == 17)
        #expect(hardKey(.keypad0) == "Numpad0")
        #expect(hardKey(.keyboardReturnOrEnter) == "Enter")
        #expect(hardKey(.keyboardVolumeUp) == nil, "it stays with iOS")
    }

    @Test func aRealKeyboardHoldsItsKeysOnTheSource() async {
        await b.watching()
        await b.inControl()
        b.e.forget()
        for (k, d) in [("ShiftLeft", true), ("KeyA", true), ("KeyA", true), ("KeyA", false), ("ShiftLeft", false), ("Escape", true)] { #expect(m.hardKey(k, d)) }
        #expect(b.e.calls == ["hold code=ShiftLeft down=true", "hold code=KeyA down=true", "hold code=KeyA down=false", "hold code=ShiftLeft down=false", "hold code=Escape down=true"])
        m.keyboardLost()
        m.keyboardLost()
        #expect(b.e.calls("keysUp").count == 1)
        m.open(.more)
        #expect(!m.hardKey("KeyA", true), "the sheet has the keyboard")
    }

    @Test func theShortcutsOfTheDesktopClientTakeAndGiveBackControl() async {
        await b.watching()
        await b.stream(#""control":false,"keyboard":true"#)
        b.e.forget()
        #expect(!m.hardKey("KeyA", true))
        _ = m.hardKey("KeyA", false)
        _ = m.hardKey("ControlLeft", true)
        _ = m.hardKey("AltLeft", true)
        #expect(m.hardKey("KeyC", true))
        #expect(b.e.calls == ["control take=true"])
        await b.inControl()
        b.e.forget()
        #expect(m.hardKey("KeyR", true))
        #expect(m.hardKey("KeyR", false))
        #expect(b.e.calls == ["keysUp", "control take=false"])
    }

    @Test func aRealMouseHasEachButtonAndItsWheel() {
        let to = Moved()
        let r = RealMouse(to, relative: false)
        for (x, y, n) in [(0.5, 0.25, 0), (0.5, 0.25, 0), (0.5, 0.25, 2), (0.75, 0.25, 0)] { r.move(x, y, n) }
        r.wheel(-1)
        r.wheel(0.5)
        r.wheel(0.5)
        r.move(1.5, -1, 1)
        r.gone()
        #expect(to.log == ["at 0.5 0.25 0", "at 0.5 0.25 2", "at 0.75 0.25 0", "turn 0.75 0.25 0 -1", "turn 0.75 0.25 0 1", "at 1.0 0.0 1", "at 1.0 0.0 0"])
        #expect(buttons([.primary, .secondary]) == 3)
        #expect(buttons(.button(3)) == 4)
    }

    @Test func aCapturedMouseGivesItsMovementsAndEachButton() {
        let to = Moved()
        var size = CGSize(width: 200, height: 100)
        let c = CapturedMouse(to) { size }
        c.moved(20, 10)
        c.button(MouseButton.left, true)
        c.button(MouseButton.left, true)
        c.moved(-10, 0)
        c.wheel(0.5)
        c.wheel(0.5)
        c.button(MouseButton.right, true)
        c.gone()
        c.gone()
        size = .zero
        c.moved(5, 5)
        #expect(to.log == ["by 0.1 -0.1 0", "by 0.0 0.0 1", "by -0.05 0.0 1", "turn 0.0 0.0 1 1", "by 0.0 0.0 3", "by 0.0 0.0 0"])
        #expect(!c.active, "only when iPadOS locks the pointer")
    }

    @Test func aShortcutFreesTheMouseAndCapturesItAgain() async {
        await b.watching()
        await b.inControl(#""mouse":"relative""#)
        #expect(m.stepsOfMouse)
        _ = m.hardKey("ControlLeft", true)
        _ = m.hardKey("AltLeft", true)
        b.e.forget()
        #expect(m.hardKey("KeyM", true))
        #expect(m.hardKey("KeyM", false))
        #expect(!m.stepsOfMouse)
        #expect(b.prefs.kept["capture-mouse"] == "no")
        #expect(b.e.calls == ["keysUp"], "the key is not for the source")
        m.chooseCapture(true)
        #expect(m.stepsOfMouse)
    }

    @Test func aRealMouseMovesARelativePointerBySteps() async {
        await b.watching()
        await b.inControl(#""mouse":"relative""#)
        b.e.forget()
        let r = RealMouse(m, relative: true)
        r.move(0.5, 0.5, 0)
        r.move(0.75, 0.5, 1)
        r.wheel(2)
        #expect(b.e.calls.last == "moved buttons=1 dx=0 dy=0 wheel=2")
        #expect(b.e.calls.contains("moved buttons=1 dx=320 dy=0 wheel=0"))
    }
}
