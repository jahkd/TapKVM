# Remote access over the internet (D159)

The apps (Windows, macOS, Linux, the Pi kiosk, Android) can reach the box from anywhere through a Cloudflare tunnel. The connection of the apps is encrypted end to end. Their TLS runs inside the tunnel and ends on the box, pinned to the certificate of the box. Cloudflare carries only ciphertext. The admin pages in a browser stay on the private network.

The apps try the private address of the box first. If the box does not answer within 2 seconds, the apps check that the tunnel reaches the box. For this, the pinned certificate of the box must answer through the tunnel within 8 seconds. The apps do not use a tunnel that is down or that fails this check. While the apps use the tunnel, they check the private address again in the background. When it answers two times in a row, they go back to it.

An app learns the hostname of the tunnel from the box itself, on the private network. After you turn on remote access, add or pair the box at home one time. An app that is already paired learns the hostname the next time it connects at home.

Away from home, type the hostname instead. It goes in the *Internet address* field of the box:

- On Android: *Edit* on the card of the box.
- On Windows, macOS and Linux: File → Server settings, the Server page.

The field is optional, and a box without an internet address works on the private network as before.

The apps keep the internet address private and do not show it again after you save it. An empty field keeps the saved value. A wrong name does no harm, because the app accepts only the pinned certificate of the box through it.

**Status:** done on the box: the tunnel listener, cloudflared and the *Remote access* section of the admin page. Done in the apps too: Windows, macOS, Linux, the Pi kiosk and Android. It is tested end to end with a stand-in for Cloudflare. The first run over a real Cloudflare tunnel comes with the 1.0.18 release.

## Set up the tunnel in Cloudflare

You need a domain on Cloudflare. In the Cloudflare dashboard, open Zero Trust, then Networks, then Tunnels:

1. Create a tunnel of type **Cloudflared** and give it a name. Copy its **token**. You paste it into the admin page of the box (below). Keep the token private: anyone with it can run your tunnel.
2. **Do not run** the connector install command that Cloudflare shows. The box installs and runs its own cloudflared, locked down (below).
3. Add a **Published application** route. Do not use a *private hostname*. A private hostname needs the Cloudflare WARP app on every device, and the TapKVM apps do not use WARP.
   - **Hostname:** a subdomain of your choice, e.g. `kvm.example.com`.
   - **Path:** `e2e`.
   - **Service URL:** `unix:/run/tapkvm-e2e/e2e.sock`.
4. Leave WebSockets on. Add **no Cloudflare Access policy** to this route. The apps cannot sign in to Access, and the pinned encryption and accounts of the box protect it.

## What cloudflared on the box can reach

cloudflared runs as its own service user. Its unit cannot use any loopback or private address. Thus it cannot reach the other ports of the box or any device on your network, whatever the tunnel routes at Cloudflare say. It can open only the tunnel socket of the box, which serves the API for the apps over the TLS of the box. A client that comes through the tunnel always counts as the internet address that Cloudflare reports, never as local.

## Turn it on

On the admin page, open Settings, then Network, then *Remote access*. Enter the hostname from step 3, paste the token, then click *Turn on*. The box asks for your password again. The box downloads the cloudflared program from Cloudflare for its CPU, checks it, and starts the tunnel. The section shows whether the tunnel is connected, and the last log lines of cloudflared.

- The token is kept only in `/etc/tapkvm-tunnel/token`, which root and the cloudflared user can read. It is not in the TapKVM settings, backups or audit trail, and the page does not show it again. To change the token, turn remote access off and on again.
- *Turn remote access off* stops cloudflared and deletes the token.
- The daily job *Keep cloudflared up to date* (System → Jobs) keeps cloudflared current. *Update cloudflared now* does the same immediately. If a new version does not connect within a minute, the box puts the previous version back.
- Cloudflare does not supply cloudflared for RISC-V boards. On these boards, the section says that remote access is not available.
