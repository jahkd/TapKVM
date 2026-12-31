import SwiftUI

/// The saved boxes and the boxes on this network, as BoxesScreen.kt of the Android app.
struct BoxesScreen: View {
    let m: AppModel
    private var empty: Bool { m.boxes.isEmpty && m.nearby.isEmpty }

    var body: some View {
        NavigationStack {
            ScrollView {
                if m.networkOff { NetworkOff() }
                // One column on a phone held upright, more on an iPad.
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 270), spacing: 12)], alignment: .leading, spacing: 12) {
                    if !m.boxes.isEmpty {
                        Section { ForEach(m.boxes) { BoxCard(m: m, b: $0) } } header: { heading("Your boxes") }
                    }
                    if !m.nearby.isEmpty {
                        Section { ForEach(m.nearby) { f in NearbyCard(f: f) { Task { await m.add(f.address) } } } } header: { heading("On this network") }
                    }
                }
                .padding(.horizontal, 16).padding(.bottom, empty ? 0 : 96)
                if empty { EmptyList(m: m) }
            }
            .refreshable {
                m.refresh()
                try? await Task.sleep(for: .seconds(1))
            }
            .background(Look.background)
            .navigationTitle("TapKVM")
            .toolbar {
                ToolbarItemGroup(placement: .topBarTrailing) {
                    Button { m.open(.scan) } label: { Label("Scan pairing code", systemImage: "qrcode.viewfinder") }
                    Button { m.show(.settings) } label: { Label("Settings", systemImage: "gearshape") }
                }
            }
            .overlay(alignment: .bottomTrailing) {
                // The empty page has *Type address* for this.
                if !empty {
                    Button { m.open(.add) } label: { Label("Add box", systemImage: "plus") }
                        .buttonStyle(Filled()).shadow(radius: 4, y: 2).padding(20)
                }
            }
        }
    }

    private func heading(_ t: String) -> some View {
        Text(t).font(.subheadline.weight(.semibold)).foregroundStyle(Look.primary).padding(.top, 12).padding(.leading, 4)
            .frame(maxWidth: .infinity, alignment: .leading).accessibilityAddTraits(.isHeader)
    }
}

/// iOS blocks this network until the person allows it: say so, with the way to allow it.
private struct NetworkOff: View {
    @Environment(\.openURL) private var open

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Label("Local network is off", systemImage: "wifi.slash").font(.headline)
            Small("iOS blocks the boxes on this network until you allow Local Network for TapKVM. Boxes with internet access still work.")
            Button("Open the iOS settings") { if let u = URL(string: UIApplication.openSettingsURLString) { open(u) } }.buttonStyle(Filled(tonal: true))
        }
        .padding(16).frame(maxWidth: .infinity, alignment: .leading)
        .background(Look.error.opacity(0.12), in: .rect(cornerRadius: 16)).padding(.horizontal, 16).padding(.top, 8)
    }
}

private struct EmptyList: View {
    let m: AppModel

    var body: some View {
        VStack(spacing: 16) {
            Badge(icon: "server.rack", size: 88)
            Text("No boxes yet").font(.title2)
            Small("On the box's admin page, open Clients & users and add a client. Then scan the pairing code that the page shows.").multilineTextAlignment(.center)
            ViewThatFits {
                HStack { buttons }
                VStack { buttons }
            }
        }
        .frame(maxWidth: 420).padding(.top, 48).padding(.horizontal, 24)
    }

    @ViewBuilder private var buttons: some View {
        Button { m.open(.scan) } label: { Label("Scan code", systemImage: "qrcode.viewfinder") }.buttonStyle(Filled(tonal: true))
        Button("Type address") { m.open(.add) }.buttonStyle(Outlined())
    }
}

private struct Card: ViewModifier {
    func body(content: Content) -> some View {
        content.padding(.leading, 16).padding(.vertical, 12).padding(.trailing, 8).frame(maxWidth: .infinity, alignment: .leading)
            .background(Look.card, in: .rect(cornerRadius: 16)).contentShape(.rect(cornerRadius: 16))
    }
}

private struct BoxCard: View {
    let m: AppModel
    let b: SavedBox

    var body: some View {
        HStack(spacing: 4) {
            Button { m.open(b) } label: {
                HStack(spacing: 16) {
                    Badge(icon: "server.rack")
                    VStack(alignment: .leading, spacing: 4) {
                        Text(b.name).font(.headline).lineLimit(1)
                        HStack(spacing: 6) {
                            Circle().fill(dot).frame(width: 8, height: 8)
                            Text(b.status.label + (b.signedIn ? "" : " · Not signed in") + (m.defaultBox == b ? " · Opens at start" : "")).font(.footnote).foregroundStyle(Look.quiet)
                            if b.tunnel { Image(systemName: "globe").font(.caption).foregroundStyle(Look.quiet).accessibilityLabel("Internet access") }
                        }
                    }
                    Spacer(minLength: 0)
                }
                .multilineTextAlignment(.leading).contentShape(.rect)
            }
            .buttonStyle(.plain)
            Menu {
                Button { m.open(.signIn(SignIn(address: b.address, name: b.name))) } label: {
                    Label(b.signedIn ? "Sign in again" : "Sign in", systemImage: "person.badge.key")
                }
                if b.signedIn {
                    Button { Task { await m.pageOptions(b) } } label: { Label("Admin page", systemImage: "slider.horizontal.3") }
                }
                let opens = m.defaultBox == b
                Button { m.chooseDefault(opens ? nil : b) } label: { Label(opens ? "Do not open at start" : "Open at start", systemImage: "play.rectangle") }
                Button { m.edit(b) } label: { Label("Edit", systemImage: "pencil") }
                Button(role: .destructive) { m.open(.remove(address: b.address, name: b.name)) } label: { Label("Remove", systemImage: "trash") }
            } label: {
                Image(systemName: "ellipsis").rotationEffect(.degrees(90)).foregroundStyle(Look.quiet).frame(width: 44, height: 44).contentShape(.rect)
            }
            .accessibilityLabel("Options for \(b.name)")
        }
        .modifier(Card())
    }

    private var dot: Color {
        switch b.status {
        case .online: Look.success
        case .offline, .other: Look.error
        case .unknown: Look.quiet
        }
    }
}

private struct NearbyCard: View {
    let f: Found
    let add: () -> Void

    var body: some View {
        HStack(spacing: 16) {
            Badge(icon: "wifi")
            VStack(alignment: .leading, spacing: 4) {
                Text(f.name).font(.headline)
                Text(f.address).font(.footnote).foregroundStyle(Look.quiet)
            }
            .lineLimit(1)
            Spacer(minLength: 0)
            Button("Add", action: add).buttonStyle(Filled(tonal: true)).accessibilityLabel("Add \(f.name)")
        }
        .modifier(Card())
    }
}
