# Remote access over the internet (D159)

The apps (Windows, macOS, Linux, the Pi kiosk, Android) can reach the box from anywhere through a Cloudflare tunnel. The apps' connection is encrypted end to end: their TLS runs inside the tunnel and ends on the box, pinned to the box's certificate, so Cloudflare carries only ciphertext. The admin pages in a browser stay on the private network.

The apps try the box's private address first. When it does not answer within 2 seconds they check that the tunnel reaches the box (its own pinned certificate must answer through it, within 8 seconds) and only then use it; a tunnel that is down or leads elsewhere is not used. While on the tunnel they check the private address again in the background and move back as soon as it answers twice in a row.

An app learns the tunnel's hostname from the box itself, on the private network: add or pair the box at home once after turning remote access on (an app already paired learns it the next time it connects there). Away from home, type it in instead: the box's *Internet address* (Android: *Edit* on the box's card; Windows, macOS and Linux: File → Server settings, the Server page). It is optional: a box without one works on the private network as before. The apps treat it as private and never show it again once saved; an empty field keeps it. A wrong name is harmless: the app only accepts the box's own pinned certificate through it.

**Status:** in place on the box (the tunnel listener, cloudflared, the admin page's *Remote access* section) and in the apps (Windows, macOS, Linux, the Pi kiosk, Android). Tested end to end with a stand-in for Cloudflare; the first run over a real Cloudflare tunnel comes with the 1.0.18 release.

## Set up the tunnel in Cloudflare

You need a domain on Cloudflare. In the Cloudflare dashboard, open Zero Trust, then Networks, then Tunnels:

1. Create a tunnel of type **Cloudflared** and give it a name. Copy its **token**; you paste it into the box's admin page (below). Keep it private: anyone with it can run your tunnel.
2. **Do not run** the connector install command Cloudflare shows. The box installs and runs its own cloudflared, locked down (below).
3. Add a **Published application** route (not a *private hostname*: that needs Cloudflare's WARP app on every device, and the TapKVM apps don't use it):
   - **Hostname:** a subdomain of your choice, e.g. `kvm.example.com`.
   - **Path:** `e2e`.
   - **Service URL:** `unix:/run/tapkvm-e2e/e2e.sock`.
4. Leave WebSockets on, and add **no Cloudflare Access policy** to this route: the apps cannot sign in to Access, and the box's own pinned encryption and accounts protect it.

## What cloudflared on the box can reach

cloudflared runs as its own service user. Its unit is denied every loopback and private address, so it cannot reach the box's other ports or any device on your network, whatever the tunnel's routes at Cloudflare say. The only thing it can open is the box's tunnel socket, which serves the apps' API over the box's own TLS. A client coming through the tunnel always counts as the internet address Cloudflare reports, never as local.

## Turn it on

On the admin page, open Settings, then Network, then *Remote access*. Enter the hostname from step 3 and paste the token, then *Turn on*; you are asked for your password again. The box downloads Cloudflare's cloudflared for its CPU, checks it, and starts the tunnel. The section shows whether it is connected and cloudflared's last log lines.

- The token is kept only in `/etc/tapkvm-tunnel/token`, readable by root and cloudflared's user; it is not in TapKVM's settings, backups or audit trail, and the page never shows it again. To change it, turn remote access off and on again.
- *Turn remote access off* stops cloudflared and deletes the token.
- cloudflared is kept current by the daily job *Keep cloudflared up to date* (System → Jobs); *Update cloudflared now* does the same at once. A new version that does not connect within a minute is replaced by the previous one.
- RISC-V boards have no cloudflared from Cloudflare; the section says remote access is not available there.
