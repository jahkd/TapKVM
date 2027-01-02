# Remote access over the internet (D159)

The apps (Windows, macOS, Linux, the Pi kiosk, Android, iPhone and iPad) can reach the box from anywhere through a Cloudflare tunnel. The connection of the apps is encrypted end to end. Their TLS runs inside the tunnel and ends on the box, pinned to the certificate of the box. Cloudflare carries only ciphertext. The admin page stays on the private network, unless you turn on [the admin page over the internet](#the-admin-page-over-the-internet-d185).

The apps try the private address of the box first. If the box does not answer within 2 seconds, the apps check that the tunnel reaches the box. For this, the pinned certificate of the box must answer through the tunnel within 8 seconds. The apps do not use a tunnel that is down or that fails this check. While the apps use the tunnel, they check the private address again in the background. When it answers two times in a row, they go back to it.

If the private address of the box changed, the apps look for the box on the network before they use the tunnel (D192). An app that is on the tunnel also finds the box at its new address when you come home. The tunnel itself needs no change: the box makes the connection to Cloudflare, so your public address is not saved anywhere.

An app learns the hostname of the tunnel from the box itself, on the private network. An app that is already paired learns the hostname the next time it connects at home.

To add a box that is not on your network, use its pairing code. While remote access is on, the pairing link has the hostname, a code for one use and the certificate fingerprint. On the admin page, open *Clients & users*, then *Add a client* (or *Pairing code* of a user):

- On Android, iPhone and iPad: scan the QR code.
- On Windows, macOS and Linux: click *Copy* at the pairing link, then paste the link under *Add by address*.

The code is valid for 10 minutes. The hostname alone does not add a box, because the app cannot check the certificate then.

For a box that the app already has, you can also type the hostname. It goes in the *Internet address* field of the box:

- On Android, iPhone and iPad: *Edit* in the menu of the box.
- On Windows, macOS and Linux: *Settings…* of the box in the server list, the Server page. While you watch, use File → Server settings.

The field is optional, and a box without an internet address works on the private network as before.

The apps keep the internet address private and do not show it again after you save it. An empty field keeps the saved value. On Windows, macOS and Linux, *Remove* deletes it when you save. A wrong name does no harm, because the app accepts only the pinned certificate of the box through it.

**Status:** done on the box: the tunnel listener, cloudflared and the *Remote access* section of the admin page. Done in the apps too: Windows, macOS, Linux, the Pi kiosk, Android, iPhone and iPad. It is tested end to end with a stand-in for Cloudflare, and on a Pi Zero W over a real Cloudflare tunnel.

## Set up the tunnel in Cloudflare

You need a domain on Cloudflare. In the Cloudflare dashboard, open Zero Trust, then Networks, then Tunnels:

1. Create a tunnel of type **Cloudflared** and give it a name. Copy its **token**. You paste it into the admin page of the box (below). Keep the token private: anyone with it can run your tunnel.
   - **Each box needs its own tunnel and its own token.** Never paste the token of one box into a second box. Cloudflare then sends each connection to one of the two boxes, and nobody can select which one. The apps find the wrong certificate and refuse the connection, so remote access fails at random for both boxes.
   - For a second box, do all the steps again: a new tunnel, a new token and another hostname. This is also correct for a box that takes the place of an old one.
2. **Do not run** the connector install command that Cloudflare shows. The box installs and runs its own cloudflared, locked down (below).
3. Add a **Published application** route. Do not use a *private hostname*. A private hostname needs the Cloudflare WARP app on every device, and the TapKVM apps do not use WARP.
   - **Hostname:** a subdomain of your choice, e.g. `kvm.example.com`.
   - **Path:** `e2e`.
   - **Service URL:** `unix:/run/tapkvm-e2e/e2e.sock`.
4. Leave WebSockets on. Add **no Cloudflare Access policy** to this route. The apps cannot sign in to Access, and the pinned encryption and accounts of the box protect it.

## The admin page over the internet (D185)

An administrator can open the full admin page of the box away from home, from a TapKVM app that is signed in. For this, the account needs the right to manage security. Other accounts can open the page at home only. The hostname of the tunnel in a browser shows no admin page.

**Turn it on.** This is off by default, and it is for the whole box. Remote access must be on. Only an account with the right to manage security can change it:

- On the admin page: Settings → Network → *Remote access* → *Admin page over the internet*.
- On Android, iPhone and iPad: *Admin page* in the menu of the box.
- On Windows, macOS and Linux: *Admin page over the internet…* in the ⋯ menu of the box, or in the *File* menu while you watch it.

The box asks for the authenticator code of the account, or for the password if the account has no authenticator.

**Open the page.**

- On Android, iPhone and iPad: *Admin page* in the menu of the box, then *Open admin page*. The page opens in the app.
- On Windows, macOS and Linux: *Open the admin page* in the ⋯ menu of the box, or in the *File* menu while you watch it. The page opens in your browser. It works while the TapKVM program runs.

On the network of the box, the page opens immediately. Away from it, the box first asks for the code or the password. After that, the page has all its functions, also the terminal and the files. Use an authenticator on each administrator account.

If you leave home while the page is open, it stops. Open it again from the app.

**How it works.** The app opens a port on its own device (`127.0.0.1`), and the page comes from there. The app sends each request to the box through its encrypted connection, with the certificate of the box pinned. Thus Cloudflare cannot read the page or your password. The link to the page works one time, for one minute.

**What ends an open page:** the switch, `page-off` on the box, and *Turn remote access off*. Also the removal of the app on *Clients & users*, a new password, and the idle limit of a sign-in.

**Close it on the box.** Use this if you think that somebody has the sign-in of an administrator. Over SSH, run:

```bash
sudo tapkvm-server admin tunnel page-off
```

This closes each page that is open over the internet, and locks the function. The apps, the stream and the admin page at home continue to work. No administrator can turn it on again on the admin page or in an app. To remove the lock and turn the page on, run:

```bash
sudo tapkvm-server admin tunnel page-on
```

A person who can use a root terminal on the box can also remove the lock.

## What cloudflared on the box can reach

cloudflared runs as its own service user. Its unit can connect to the tunnel servers and resolvers of Cloudflare only (D196). Thus it cannot reach SSH or another port of the box, a device on your network, or the rest of the internet. The tunnel routes at Cloudflare cannot change that. On the box, it can open only the tunnel socket, which serves the API for the apps over the TLS of the box. A client that comes through the tunnel always counts as the internet address that Cloudflare reports, never as local.

**If somebody takes over Cloudflare:** they can change the routes of the tunnel. But the kernel of the box still refuses each address on your network. They see only encrypted data. They can stop the tunnel.

Every 3 minutes, TapKVM looks at the routes that Cloudflare gives the tunnel. If a route is not from TapKVM, the bell shows an alert, and the card *Remote access* names the route. If you did not add it, change the password of your Cloudflare account. Then make a new token.

The block needs a function of the kernel (cgroup BPF). The systems of Raspberry Pi, Debian, Ubuntu and Fedora have it. The tunnel checks the block before each start. Without it, remote access does not start, and the admin page says why (D270).

## Turn it on

On the admin page, open Settings, then Network, then *Remote access*. Enter the hostname from step 3, paste the token, then click *Turn on*. The box asks for your authenticator code, or for your password if the authenticator is off. The box downloads the cloudflared program from Cloudflare for its CPU, checks it, and starts the tunnel. The section shows whether the tunnel is connected, and the last log lines of cloudflared.

The state comes from the last event of each connection in the log of cloudflared. *turning on* means that the box turns remote access on now. *connecting* means that no connection to Cloudflare is open now. *running* means that cloudflared runs, but its log no longer tells the state. This occurs when the start of the log is gone and not all four connections of cloudflared show a loss.

The box checks the state every 3 minutes. If two checks in a row find no connection, an alert goes to the persons who manage security.

While the box turns remote access on, a second request with another hostname or token is refused. Wait until the first one is done, then change the values.

- The token is kept only in `/etc/tapkvm-tunnel/token`, which root and the cloudflared user can read. It is not in the TapKVM settings, backups or audit trail, and the page does not show it again. To change the token, paste the new one and click *Replace token*.
- *Turn remote access off* stops cloudflared and deletes the token. On the box, `sudo tapkvm-server admin tunnel off` does the same, and `sudo tapkvm-server admin tunnel status` shows the state.
- When cloudflared does not stop, or the token cannot be deleted, you get an error. Remote access stays on. cloudflared can still stop later. It starts again with the server. To turn remote access off, click *Turn remote access off* again.
- If the page shows *off, but the tunnel still has a token*, a tunnel from before a factory reset or a restore is still there. Click *Turn remote access off* to delete it.
- The daily job *Keep cloudflared up to date* (System → Jobs) keeps cloudflared current. *Update cloudflared now* does the same immediately. If a new version does not connect within a minute, the box puts the previous version back.
- Cloudflare does not supply cloudflared for RISC-V boards. On these boards, the section says that remote access is not available.

## Updates, a new install and a reset

| Action | The tunnel's token | After it |
|---|---|---|
| An update | stays | Remote access stays on |
| `uninstall.sh`, `apt remove`, `dnf remove` | stays, with the other data | The tunnel does not start. After a new install, remote access is on again if it was on before |
| `uninstall.sh --purge`, `apt purge` | deleted, with cloudflared and its user | Paste a token to turn remote access on again |
| `setup-pi.sh --reset`, `factory-reset` | deleted | Paste a token to turn remote access on again |

After a removal and a new install, the setting in the database decides, not the token. TapKVM 1.4.0 left the token on the box after `--purge`, `--reset` and `factory-reset`. Such a token does not turn remote access on.

Before you sell a box or give it away, use a reset or `--purge`. An `.rpm` package has no purge: `dnf remove` shows the command that deletes the token. Then delete the tunnel in Cloudflare too. Thus a copy of the token has no use.
