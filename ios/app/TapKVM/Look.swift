import SwiftUI
import UIKit

/// The TapKVM colours, the same as in the other apps (crates/tapkvm-client/src/touch_theme.rs).
enum Look {
    private static func both(_ light: UInt32, _ dark: UInt32) -> Color {
        Color(uiColor: UIColor { of($0.userInterfaceStyle == .dark ? dark : light) })
    }

    private static func of(_ rgb: UInt32) -> UIColor {
        UIColor(red: CGFloat(rgb >> 16 & 255) / 255, green: CGFloat(rgb >> 8 & 255) / 255, blue: CGFloat(rgb & 255) / 255, alpha: 1)
    }

    static let primary = both(0x0A6E9C, 0x5CC8F2)
    static let onPrimary = both(0xFFFFFF, 0x00283B)
    static let tonal = both(0xD6EEF9, 0x0C3A52)
    static let onTonal = both(0x063448, 0xCDEBFA)
    static let background = both(0xF6F8FA, 0x0B1015)
    static let card = both(0xFFFFFF, 0x141B23)
    static let quiet = both(0x475569, 0x9AA8B8)
    static let error = both(0xB91C1C, 0xF87171)
    static let success = both(0x166534, 0x4ADE80)
    /// Reads on the black of the picture with each theme.
    static let onPicture = Color(uiColor: of(0xE6EDF3))
}

/// The main button of a sheet, and the others. All are at least 44 points high, for a finger.
struct Filled: ButtonStyle {
    @Environment(\.isEnabled) private var on
    var tonal = false

    func makeBody(configuration c: Configuration) -> some View {
        c.label.fontWeight(.medium).padding(.horizontal, 18).padding(.vertical, 8).frame(minHeight: 44)
            .foregroundStyle(tonal ? Look.onTonal : Look.onPrimary)
            .background(tonal ? Look.tonal : Look.primary, in: .capsule)
            .opacity(!on ? 0.4 : c.isPressed ? 0.7 : 1)
            .contentShape(.capsule)
    }
}

struct Outlined: ButtonStyle {
    @Environment(\.isEnabled) private var on

    func makeBody(configuration c: Configuration) -> some View {
        c.label.fontWeight(.medium).padding(.horizontal, 18).padding(.vertical, 8).frame(minHeight: 44)
            .foregroundStyle(Look.primary)
            .overlay(Capsule().strokeBorder(Look.quiet.opacity(0.5)))
            .opacity(!on ? 0.4 : c.isPressed ? 0.6 : 1)
            .contentShape(.capsule)
    }
}

struct Small: View {
    let text: String
    var error = false

    init(_ text: String, error: Bool = false) { (self.text, self.error) = (text, error) }

    var body: some View {
        Text(text).font(.subheadline).foregroundStyle(error ? Look.error : Look.quiet).fixedSize(horizontal: false, vertical: true)
    }
}

struct Badge: View {
    let icon: String
    var size: CGFloat = 44

    var body: some View {
        Image(systemName: icon).font(.system(size: size * 0.42)).foregroundStyle(Look.onTonal)
            .frame(width: size, height: size).background(Look.tonal, in: .circle).accessibilityHidden(true)
    }
}

/// Buttons side by side. With large text they go to the next row.
struct Flow: Layout {
    var space: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let rows = place(subviews, proposal.width ?? .infinity)
        return CGSize(width: rows.map { $0.maxX }.max() ?? 0, height: rows.map { $0.maxY }.max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (v, r) in zip(subviews, place(subviews, bounds.width)) {
            v.place(at: CGPoint(x: bounds.minX + r.minX, y: bounds.minY + r.minY), proposal: ProposedViewSize(r.size))
        }
    }

    private func place(_ views: Subviews, _ width: CGFloat) -> [CGRect] {
        var (x, y, row): (CGFloat, CGFloat, CGFloat) = (0, 0, 0)
        return views.map { v in
            var s = v.sizeThatFits(.unspecified)
            if s.width > width { s = v.sizeThatFits(ProposedViewSize(width: width, height: nil)) }
            if x > 0, x + s.width > width { (x, y, row) = (0, y + row + space, 0) }
            defer {
                x += s.width + space
                row = max(row, s.height)
            }
            return CGRect(origin: CGPoint(x: x, y: y), size: s)
        }
    }
}

/// A row of a menu: an icon, a name, and what it does.
struct MenuRow: View {
    var icon: String?
    let label: String
    var detail: String?
    let tap: () -> Void

    init(_ icon: String?, _ label: String, _ detail: String? = nil, tap: @escaping () -> Void) {
        (self.icon, self.label, self.detail, self.tap) = (icon, label, detail, tap)
    }

    var body: some View {
        Button(action: tap) {
            HStack(spacing: 16) {
                if let icon { Image(systemName: icon).font(.title3).foregroundStyle(Look.quiet).frame(width: 28).accessibilityHidden(true) }
                VStack(alignment: .leading, spacing: 2) {
                    Text(label).foregroundStyle(.primary)
                    if let detail { Text(detail).font(.footnote).foregroundStyle(Look.quiet) }
                }
                Spacer(minLength: 0)
            }
            .multilineTextAlignment(.leading).frame(minHeight: 48).contentShape(.rect)
        }
        .buttonStyle(.plain)
    }
}

/// The name of a group of tiles or rows.
struct GroupName: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View { Text(text).font(.subheadline.weight(.medium)).foregroundStyle(Look.primary).accessibilityAddTraits(.isHeader) }
}

/// Actions as tiles, as many in a row as the width and the text size have room for.
struct Tiles<Content: View>: View {
    @ScaledMetric(relativeTo: .caption) private var width = 74.0
    @ViewBuilder let content: Content

    var body: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: min(width, 140)), spacing: 8)], spacing: 8) { content }
    }
}

/// An action of the open box: a symbol with its name under it. `on`: a switch.
struct Tile: View {
    let icon: String
    let label: String
    var detail: String?
    var on: Bool?
    let tap: () -> Void

    init(_ icon: String, _ label: String, _ detail: String? = nil, on: Bool? = nil, tap: @escaping () -> Void) {
        (self.icon, self.label, self.detail, self.on, self.tap) = (icon, label, detail, on, tap)
    }

    var body: some View {
        Button(action: tap) {
            VStack(spacing: 4) {
                Image(systemName: icon).font(.title3).frame(height: 24).accessibilityHidden(true)
                Text(label).font(.caption.weight(.medium)).multilineTextAlignment(.center)
                if let detail { Text(detail).font(.caption.monospacedDigit()).foregroundStyle(Look.quiet) }
            }
            .padding(.horizontal, 4).padding(.vertical, 8).frame(maxWidth: .infinity, minHeight: 72, maxHeight: .infinity, alignment: .top)
            .foregroundStyle(on == true ? Look.onTonal : .primary)
            .background(on == true ? Look.tonal : Look.card, in: .rect(cornerRadius: 12))
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on == nil ? [] : .isToggle)
        .accessibilityValue(on.map { $0 ? "On" : "Off" } ?? "")
    }
}

/// A setting of the open box and its value, on one line while both have room.
struct ValueRow: View {
    let icon: String
    let label: String
    let value: String
    let tap: () -> Void

    init(_ icon: String, _ label: String, _ value: String, tap: @escaping () -> Void) {
        (self.icon, self.label, self.value, self.tap) = (icon, label, value, tap)
    }

    var body: some View {
        Button(action: tap) {
            HStack(spacing: 16) {
                Image(systemName: icon).font(.title3).foregroundStyle(Look.quiet).frame(width: 28).accessibilityHidden(true)
                ViewThatFits(in: .horizontal) {
                    HStack {
                        Text(label)
                        Spacer(minLength: 12)
                        Small(value)
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        Text(label)
                        Small(value)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .multilineTextAlignment(.leading).frame(minHeight: 48).contentShape(.rect)
        }
        .buttonStyle(.plain)
    }
}

/// One of a few values, as rows with a mark.
struct Choice<T: Hashable>: View {
    let all: [T]
    let now: T
    let label: (T) -> String
    let choose: (T) -> Void

    var body: some View {
        VStack(spacing: 0) {
            ForEach(all, id: \.self) { v in
                Button { choose(v) } label: {
                    HStack(spacing: 14) {
                        Image(systemName: v == now ? "largecircle.fill.circle" : "circle").font(.title3)
                            .foregroundStyle(v == now ? Look.primary : Look.quiet)
                        Text(label(v))
                        Spacer(minLength: 0)
                    }
                    .multilineTextAlignment(.leading).frame(minHeight: 48).contentShape(.rect)
                }
                .buttonStyle(.plain).accessibilityAddTraits(v == now ? .isSelected : [])
            }
        }
    }
}

/// A text field with a frame, as on the other screens of the app.
struct Framed: ViewModifier {
    func body(content: Content) -> some View {
        content.padding(.horizontal, 14).frame(minHeight: 48)
            .background(Look.card, in: .rect(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Look.quiet.opacity(0.4)))
    }
}

/// A field whose text shows only after a tap on the eye.
struct SecretField: View {
    let label: String
    @Binding var text: String
    var type: UITextContentType?
    @State private var shown = false

    var body: some View {
        HStack {
            Group {
                if shown { TextField(label, text: $text) } else { SecureField(label, text: $text) }
            }
            .textContentType(type).textInputAutocapitalization(.never).autocorrectionDisabled()
            Button { shown.toggle() } label: { Image(systemName: shown ? "eye.slash" : "eye").frame(width: 44, height: 44) }
                .accessibilityLabel(shown ? "Hide" : "Show")
        }
        .modifier(Framed())
    }
}

struct Fingerprint: View {
    let of: String

    var body: some View {
        Text(pretty(of)).font(.footnote.monospaced()).textSelection(.enabled).padding(12).frame(maxWidth: .infinity, alignment: .leading)
            .background(Look.quiet.opacity(0.12), in: .rect(cornerRadius: 12))
    }
}
