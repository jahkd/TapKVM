import GameController
import UIKit

/// The relative mouse type with a real mouse at an iPad (D274), as CapturedMouse in RealMouse.kt of
/// the Android app: after a click on the picture, each movement goes to the source, also at the edge
/// of the screen. It ends with control. Only with a real keyboard: Ctrl+Alt+R gives the mouse back.
@MainActor
final class CapturedMouse {
    private let out: RealMouseOut
    private let size: () -> CGSize
    private var held = 0
    private var rest = 0.0
    private weak var window: UIWindow?
    private var coming: NSObjectProtocol?

    init(_ out: RealMouseOut, size: @escaping () -> CGSize) { (self.out, self.size) = (out, size) }

    /// A movement in points, + is right and up.
    func moved(_ dx: Double, _ dy: Double) {
        let s = size()
        if s.width > 0, s.height > 0 { out.by(dx / s.width, 0 - dy / s.height, held) }
    }

    func button(_ b: Int, _ down: Bool) {
        let now = down ? held | b : held & ~b
        if now == held { return }
        held = now
        out.by(0, 0, held)
    }

    /// Parts of a step wait for the rest.
    func wheel(_ up: Double) {
        rest += up
        let steps = rest.rounded(.towardZero)
        if steps == 0 { return }
        rest -= steps
        out.turn(0, 0, held, Int(steps))
    }

    /// No button stays down.
    func gone() {
        rest = 0
        if held != 0 { button(held, false) }
    }

    // MARK: iPadOS

    /// iPadOS can refuse the lock, for example in a small window: then the pointer moves as before.
    var active: Bool { coming != nil && window?.windowScene?.pointerLockState?.isLocked == true }

    func take(_ w: UIWindow?) {
        guard coming == nil, let w, UIDevice.current.userInterfaceIdiom == .pad, GCKeyboard.coalesced != nil else { return }
        window = w
        GCMouse.mice().forEach(listen)
        coming = NotificationCenter.default.addObserver(forName: .GCMouseDidConnect, object: nil, queue: .main) { [weak self] n in
            let id = (n.object as? GCMouse).map(ObjectIdentifier.init)
            MainActor.assumeIsolated { GCMouse.mice().filter { ObjectIdentifier($0) == id }.forEach { self?.listen($0) } }
        }
        PointerLock.set(true, w)
    }

    func leave() {
        guard let c = coming else { return }
        NotificationCenter.default.removeObserver(c)
        coming = nil
        GCMouse.mice().forEach { $0.mouseInput?.mouseMovedHandler = nil }
        gone()
        PointerLock.set(false, window)
    }

    private func listen(_ mouse: GCMouse) {
        guard let i = mouse.mouseInput else { return }
        // Game Controller calls on the main queue.
        i.mouseMovedHandler = { [weak self] _, x, y in MainActor.assumeIsolated { if let self, self.active { self.moved(Double(x), Double(y)) } } }
        i.scroll.valueChangedHandler = { [weak self] _, _, y in MainActor.assumeIsolated { if let self, self.active { self.wheel(Double(y)) } } }
        var all: [(GCControllerButtonInput?, Int)] = [(i.leftButton, MouseButton.left), (i.rightButton, MouseButton.right), (i.middleButton, MouseButton.middle)]
        all += zip(i.auxiliaryButtons ?? [], [MouseButton.back, MouseButton.forward]).map { ($0, $1) }
        for (b, bit) in all {
            b?.pressedChangedHandler = { [weak self] _, _, down in MainActor.assumeIsolated { if let self, self.active { self.button(bit, down) } } }
        }
    }
}

/// iPadOS asks the first view controller of the window for the lock. SwiftUI makes that one and has
/// no setting for it: this gives its class the answer.
@MainActor
enum PointerLock {
    private static var wanted = false
    private static var ready: Set<ObjectIdentifier> = []

    static func set(_ on: Bool, _ window: UIWindow?) {
        wanted = on
        guard let first = window?.rootViewController else { return }
        if on { answer(for: type(of: first)) }
        first.setNeedsUpdateOfPrefersPointerLocked()
    }

    private static func answer(for c: UIViewController.Type) {
        if !ready.insert(ObjectIdentifier(c)).inserted { return }
        let lock: @convention(block) (AnyObject) -> Bool = { _ in MainActor.assumeIsolated { wanted } }
        let child: @convention(block) (AnyObject) -> AnyObject? = { _ in nil }
        put(c, #selector(getter: UIViewController.prefersPointerLocked), imp_implementationWithBlock(lock))
        put(c, #selector(getter: UIViewController.childViewControllerForPointerLock), imp_implementationWithBlock(child))
    }

    private static func put(_ c: UIViewController.Type, _ name: Selector, _ code: IMP) {
        guard let m = class_getInstanceMethod(UIViewController.self, name) else { return }
        class_replaceMethod(c, name, code, method_getTypeEncoding(m))
    }
}
