import CoreGraphics

/// The buttons of the mouse, as in the messages to the box.
enum MouseButton {
    static let left = 1, right = 2, middle = 4, back = 8, forward = 16
}

/// What the fingers do on the source. Places are from 0 to 1 on the picture.
@MainActor
protocol MouseOut: AnyObject {
    func click(_ x: Double, _ y: Double, _ button: Int)
    func drag(_ x: Double, _ y: Double, held: Bool)
    func moveBy(_ dx: Double, _ dy: Double, held: Bool)
    func wheel(_ x: Double, _ y: Double, _ steps: Int)
}

extension AppModel: MouseOut {}

/// One touch of the picture while the device controls the source (D229), from the first finger
/// down to the last one up. The rules are those of TouchMouse.kt of the Android app:
/// - a tap clicks, a long press is a right click, a tap with three fingers is a middle click;
/// - two fingers turn the wheel, a tap with two is a right click;
/// - one finger drags with the left button. With the `relative` mouse type it moves the pointer
///   as on a touchpad, and drags after a long press or directly after a tap (`again`, D239).
@MainActor
final class TouchMouse {
    private let out: MouseOut
    private let relative: Bool
    private let size: CGSize
    private let slop: CGFloat
    private let step: CGFloat
    private let again: Bool
    private var start = CGPoint.zero
    private var at = CGPoint.zero
    private var last = 0
    private var most = 0
    private var moved = false
    private var long = false
    private var held = false
    private var rest: CGFloat = 0

    init(_ out: MouseOut, relative: Bool, size: CGSize, slop: CGFloat = 10, step: CGFloat = 24, again: Bool = false) {
        (self.out, self.relative, self.size, self.slop, self.step, self.again) = (out, relative, size, slop, step, again)
    }

    /// Whether a long press can still come.
    var waits: Bool { !moved && !long && most <= 1 }

    private func part(_ p: CGPoint) -> (Double, Double) { (p.x / max(size.width, 1), p.y / max(size.height, 1)) }

    /// The fingers that are down now.
    func fingers(_ p: [CGPoint]) {
        if p.isEmpty { return }
        let n = CGFloat(p.count)
        let c = CGPoint(x: p.reduce(0) { $0 + $1.x } / n, y: p.reduce(0) { $0 + $1.y } / n)
        if p.count != last {
            // Another finger moves the middle of them, not the hand.
            if last == 0 { start = c }
            if p.count > 1 { release() }
            last = p.count
            most = max(most, last)
            at = c
            return
        }
        if !moved {
            if hypot(c.x - at.x, c.y - at.y) < slop { return }
            moved = true
        }
        let (sx, sy) = part(start)
        if most > 1 {
            // The last finger of a scroll leaves the glass: no drag.
            if last > 1 {
                rest += c.y - at.y
                let steps = (rest / step).rounded(.towardZero)
                rest -= steps * step
                if steps != 0 { out.wheel(sx, sy, Int(steps)) }
            }
        } else if relative {
            held = long || again
            let (dx, dy) = part(CGPoint(x: c.x - at.x, y: c.y - at.y))
            out.moveBy(dx, dy, held: held)
        } else {
            if !held { out.drag(sx, sy, held: true) }
            held = true
            let (x, y) = part(c)
            out.drag(x, y, held: true)
        }
        at = c
    }

    func longPress() { long = true }

    /// The last finger is up. `cancelled`: iOS took the touch away, so it is no click. True: it was a tap.
    @discardableResult
    func end(cancelled: Bool = false) -> Bool {
        if held {
            release()
            return false
        }
        if cancelled || moved || most == 0 { return false }
        let (x, y) = part(start)
        let button = most > 2 ? MouseButton.middle : most == 2 || long ? MouseButton.right : MouseButton.left
        out.click(x, y, button)
        return button == MouseButton.left
    }

    private func release() {
        if !held { return }
        held = false
        let (x, y) = part(at)
        if relative { out.moveBy(0, 0, held: false) } else { out.drag(x, y, held: false) }
    }
}

/// The size of the picture on the screen for a fit, a place and a picture (in pixels, 0 while none came yet).
func pictureSize(_ fit: Fit, place: CGSize, picture: CGSize, scale: CGFloat) -> CGSize {
    if picture.width <= 0 || picture.height <= 0 || place.width <= 0 || place.height <= 0 { return place }
    let aspect = picture.width / picture.height
    switch fit {
    case .stretch: return place
    case .actual: return CGSize(width: picture.width / scale, height: picture.height / scale)
    case .whole, .crop:
        let byWidth = CGSize(width: place.width, height: place.width / aspect)
        let byHeight = CGSize(width: place.height * aspect, height: place.height)
        return (fit == .whole) == (byWidth.height <= place.height) ? byWidth : byHeight
    }
}
