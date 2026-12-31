import CoreGraphics
import Testing
@testable import TapKVM

@MainActor
private final class Said: MouseOut {
    var log: [String] = []
    func click(_ x: Double, _ y: Double, _ button: Int) { log.append("click \(x) \(y) \(button)") }
    func drag(_ x: Double, _ y: Double, held: Bool) { log.append("drag \(x) \(y) \(held)") }
    func moveBy(_ dx: Double, _ dy: Double, held: Bool) { log.append("move \(dx) \(dy) \(held)") }
    func wheel(_ x: Double, _ y: Double, _ steps: Int) { log.append("wheel \(x) \(y) \(steps)") }
}

@MainActor
struct TouchMouseTests {
    private let said = Said()

    private func touch(relative: Bool = false) -> TouchMouse {
        TouchMouse(said, relative: relative, size: CGSize(width: 100, height: 100), slop: 10, step: 20)
    }

    private func fingers(_ n: Int, _ y: CGFloat = 50) -> [CGPoint] { Array(repeating: CGPoint(x: 50, y: y), count: n) }

    @Test(arguments: [(1, false, 1), (1, true, 2), (2, false, 2), (3, false, 4)])
    func taps(_ n: Int, _ long: Bool, _ button: Int) {
        let t = touch()
        t.fingers(fingers(n))
        if long { t.longPress() }
        t.end()
        #expect(said.log == ["click 0.5 0.5 \(button)"])
    }

    @Test func oneFingerDragsAndLetsGo() {
        let t = touch()
        t.fingers(fingers(1))
        t.fingers(fingers(1, 55))
        #expect(said.log.isEmpty, "a finger is never quite still")
        t.fingers(fingers(1, 75))
        t.end()
        #expect(said.log == ["drag 0.5 0.5 true", "drag 0.5 0.75 true", "drag 0.5 0.75 false"])
    }

    @Test func twoFingersTurnTheWheel() {
        let t = touch()
        t.fingers(fingers(1))
        t.fingers(fingers(2))
        t.fingers(fingers(2, 100))
        t.fingers(fingers(1, 0))
        t.fingers(fingers(1, 90))
        t.end()
        #expect(said.log == ["wheel 0.5 0.5 2"], "the finger that stays does not drag")
    }

    @Test func aSecondFingerEndsTheDrag() {
        let t = touch()
        t.fingers(fingers(1))
        t.fingers(fingers(1, 75))
        t.fingers(fingers(2, 75))
        #expect(said.log.last == "drag 0.5 0.75 false")
    }

    @Test func theRelativeTypeIsATouchpad() {
        let t = touch(relative: true)
        t.fingers(fingers(1))
        t.fingers(fingers(1, 75))
        t.end()
        #expect(said.log == ["move 0.0 0.25 false"])
        said.log = []
        let held = touch(relative: true)
        held.fingers(fingers(1))
        held.longPress()
        held.fingers(fingers(1, 75))
        held.end()
        #expect(said.log == ["move 0.0 0.25 true", "move 0.0 0.0 false"])
    }

    @Test func aTapAndThenATouchThatMovesIsADragOfTheTouchpad() {
        func again(_ relative: Bool) -> TouchMouse {
            TouchMouse(said, relative: relative, size: CGSize(width: 100, height: 100), slop: 10, step: 20, again: true)
        }
        let tap = touch(relative: true)
        tap.fingers(fingers(1))
        #expect(tap.end(), "a tap with one finger")
        let two = touch(relative: true)
        two.fingers(fingers(2))
        #expect(!two.end())
        said.log = []
        let d = again(true)
        d.fingers(fingers(1))
        d.fingers(fingers(1, 75))
        #expect(!d.end())
        #expect(said.log == ["move 0.0 0.25 true", "move 0.0 0.0 false"])
        said.log = []
        let double = again(true)
        double.fingers(fingers(1))
        double.end()
        #expect(said.log.count == 1 && said.log[0].hasPrefix("click"))
    }

    @Test func aTouchThatIOSTakesAwayIsNoClickAndHoldsNoButton() {
        let t = touch()
        t.fingers(fingers(1))
        t.end(cancelled: true)
        #expect(said.log.isEmpty)
        let d = touch()
        d.fingers(fingers(1))
        d.fingers(fingers(1, 75))
        d.end(cancelled: true)
        #expect(said.log.last == "drag 0.5 0.75 false")
    }

    @Test func thePictureKeepsItsShape() {
        let hd = CGSize(width: 1920, height: 1080)
        let upright = CGSize(width: 360, height: 800)
        #expect(pictureSize(.whole, place: upright, picture: hd, scale: 3) == CGSize(width: 360, height: 202.5))
        #expect(pictureSize(.crop, place: CGSize(width: 180, height: 900), picture: hd, scale: 3) == CGSize(width: 1600, height: 900))
        #expect(pictureSize(.stretch, place: upright, picture: hd, scale: 3) == upright)
        #expect(pictureSize(.actual, place: upright, picture: hd, scale: 3) == CGSize(width: 640, height: 360))
        #expect(pictureSize(.whole, place: upright, picture: .zero, scale: 3) == upright, "no picture yet")
    }
}
