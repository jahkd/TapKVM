package org.tapkvm.android

import android.view.Surface

/**
 * The Rust engine (crates/tapkvm-mobile/src/engine.rs): connections, pinned certificates, the
 * tunnel, the saved boxes, pairing, QR codes and the picture. The calls marked
 * "network" wait for the box: call them off the main thread. The others return
 * at once. Results come as JSON text; [Model] reads them.
 */
interface EngineApi {
    /** The saved boxes: `[{name, address, signedIn, tunnel, status}]`. */
    fun boxes(): String

    /** Boxes on this network that are not saved: `[{name, address}]`. */
    fun nearby(): String

    /** Look for boxes and check the saved ones (while the list shows). */
    fun watch(on: Boolean)

    /** Look again now (pull to refresh). */
    fun refresh()

    /** Network. First contact: `{name, protocol, fingerprint, reported}` or `{error}`. */
    fun contact(address: String): String

    /** Save a box with the certificate the person accepted: "" when saved, else the reason (a saved box with another certificate). */
    fun trust(address: String, name: String, fingerprint: String): String

    /** Network. Sign in: "" when done, else the reason. */
    fun signIn(address: String, user: String, password: String, code: String): String

    /** Sign in with the 6 digits of a pairing code (network): "" when done, else the reason. */
    fun pairCode(address: String, code: String): String

    /** The name a box lists this phone under: the model and a mark of this installation. */
    fun deviceName(): String

    /** Read a pairing link: `{host, code, fingerprint}` or `{error}`. */
    fun pairLink(text: String): String

    /**
     * The number of a pairing that starts now. A pairing from before is then not kept: ask for a
     * number also when the person does not wait for it any more.
     */
    fun newPairing(): Int

    /**
     * Network. Pair with the link's box, with the number from [newPairing]: `{name}`, `{error}`, or
     * `{stopped}` with the name of the box when the answer came too late.
     */
    fun pair(text: String, device: String, number: Int): String

    /** Rename a box and set its internet address (empty: keep it): "" or the reason. */
    fun edit(address: String, name: String, tunnel: String): String

    /** Remove a saved box and its token from this phone. */
    fun remove(address: String)

    /** The hardware decoder of this phone and its limits, from [limits]; "" without one. */
    fun videoHardware(limits: String)

    /** *Video decoding*: the name of a [Decoding]. Also for the stream that is open. */
    fun videoDecoding(choice: String)

    /** The box can show the details of this device (D259). Also for the stream that is open. */
    fun shareDetails(on: Boolean)

    /**
     * The screen in the first seconds of a stream, in 32 × 18 pixels (D244): are the colours right?
     * "" for yes, "memory" if the engine takes the pictures another way now, "software" if that is wrong too.
     */
    fun look(screen: IntArray): String

    /** The sound of the stream on this phone: on or off, and the volume from 0 to 100 (D226). */
    fun sound(on: Boolean, volume: Int)

    /** Whether *Automatic* uses the video hardware on Android (AUTOMATIC_USES_HARDWARE in crates/tapkvm-mobile/src/decoder.rs). */
    fun automaticUsesHardware(): Boolean

    /** Start the stream to a box: "" or the reason (for example, not signed in). */
    fun open(address: String): String

    /** Stop the stream. A recording ends too. */
    fun close()

    /** Record the open stream into a file with this name (D227): "" or the reason. */
    fun record(name: String): String

    /**
     * End the recording, if there is one: `{files, sound, error}`. `files` are all complete
     * recordings that are not in the gallery yet, also of a run before.
     */
    fun stopRecording(): String

    /** The stream: `{state, route, control, keyboard, width, height, fps, details, ended, restart: {text, reason, postpone}, surface, say, sound, playing, recording, controller, mouse, mayMouse, macros, quality: {may, auto, level, levels}}`. */
    fun stream(): String

    /** The pointer on the picture: x and y from 0 to 1, the buttons held, the wheel. */
    fun pointer(x: Float, y: Float, buttons: Int, wheel: Int)

    /** The pointer by this many pixels of the picture, for the relative mouse type. */
    fun moved(dx: Int, dy: Int, buttons: Int, wheel: Int)

    /** Play a macro of the box by its name. */
    fun playMacro(name: String)

    /** Relative mouse type: put the pointer back to a known place. */
    fun rehome()

    /** "wake" (over the network) or "press" (the power button). The answer comes in `say` of [stream]. */
    fun power(action: String)

    /** Change the box for everyone: the mouse type, or the quality ("auto" or a level). "" leaves one as it is. */
    fun tune(mouse: String, quality: String)

    /** Connection details: `[[name, value]]`. */
    fun details(): String

    /** Take (true) or release (false) the keyboard and mouse. */
    fun control(take: Boolean)

    /** The key combinations a phone has no keys for: `[label]`. */
    fun specialKeys(): String

    /** Send combination `index` of [specialKeys]. */
    fun sendSpecial(index: Int)

    /** Press and release one key (a USB key code name), with the sticky modifiers held. */
    fun key(code: String, sticky: List<String>)

    /** Text typed on the phone's keyboard, with the sticky modifiers held. */
    fun typed(text: String, sticky: List<String>)

    /** A key of a real keyboard went down, or up. */
    fun hold(code: String, down: Boolean)

    /** No key and no button is down any more. */
    fun keysUp()

    /** Text the box types on the source in its keyboard layout. */
    fun text(text: String)

    /** Ask the box for a new full picture. */
    fun keyframe()

    /** Ask the box to restart later (D198). The box answers in [stream]. */
    fun postponeRestart()

    /** What runs on this phone (diagnostics), one line each. */
    fun diagnostics(): String

    /** Network. The box's admin page (D185): `{remote, tunnel, canOpen, canChange}` or `{error}`. */
    fun adminPage(address: String): String

    /**
     * Network. The switch for the admin page over the internet: `{remote}`, `{error}`, or
     * `{confirm, why}` when the box wants the "code" or the "password" ([kind], [answer]).
     */
    fun adminPageRemote(address: String, on: Boolean, kind: String, answer: String): String

    /** Network. Open the admin page: `{link}` (works once), `{error}` or `{confirm, why}`. */
    fun adminPageOpen(address: String, kind: String, answer: String): String

    /** Close the admin page: its port on this phone ends. */
    fun adminPageClose()

    /** Network. The newest release on GitHub (D171): `{version}`, `{}` when this app is current, or `{error}`. */
    fun updateFind(): String

    /** Network. Download and check the release found: `{path, version}` or `{error}`. */
    fun updateDownload(dir: String): String
}

/** The engine in libtapkvm_android.so. */
object Engine : EngineApi {
    init {
        System.loadLibrary("tapkvm_android")
    }

    /** Once at start: where the saved boxes live, what seals their tokens, and the model of this phone. */
    external fun start(dir: String, sealer: Sealer, model: String, device: String)

    /** The surface the picture goes to, or null when it is gone. */
    external fun surface(surface: Surface?)

    /** A camera frame's luma plane: the code text read, or null. */
    external fun scanFrame(luma: ByteArray, width: Int, height: Int, stride: Int, rotation: Int): String?

    /** A picture's pixels (ARGB): the code text read, or null. */
    external fun scanPicture(argb: IntArray, width: Int, height: Int): String?

    external override fun boxes(): String
    external override fun nearby(): String
    external override fun watch(on: Boolean)
    external override fun refresh()
    external override fun contact(address: String): String
    external override fun trust(address: String, name: String, fingerprint: String): String
    external override fun signIn(address: String, user: String, password: String, code: String): String
    external override fun pairCode(address: String, code: String): String
    external override fun hold(code: String, down: Boolean)
    external override fun keysUp()
    external override fun deviceName(): String
    external override fun pairLink(text: String): String
    external override fun newPairing(): Int
    external override fun pair(text: String, device: String, number: Int): String
    external override fun edit(address: String, name: String, tunnel: String): String
    external override fun remove(address: String)
    external override fun videoHardware(limits: String)
    external override fun look(screen: IntArray): String
    external override fun videoDecoding(choice: String)

    external override fun shareDetails(on: Boolean)
    external override fun sound(on: Boolean, volume: Int)
    external override fun automaticUsesHardware(): Boolean
    external override fun open(address: String): String
    external override fun close()
    external override fun record(name: String): String
    external override fun stopRecording(): String
    external override fun stream(): String
    external override fun pointer(x: Float, y: Float, buttons: Int, wheel: Int)
    external override fun moved(dx: Int, dy: Int, buttons: Int, wheel: Int)
    external override fun playMacro(name: String)
    external override fun rehome()
    external override fun power(action: String)
    external override fun tune(mouse: String, quality: String)
    external override fun details(): String
    external override fun control(take: Boolean)
    external override fun specialKeys(): String
    external override fun sendSpecial(index: Int)
    override fun key(code: String, sticky: List<String>) = keyJoined(code, sticky.joinToString(","))
    override fun typed(text: String, sticky: List<String>) = typedJoined(text, sticky.joinToString(","))
    external override fun text(text: String)
    external override fun keyframe()
    external override fun postponeRestart()
    external override fun diagnostics(): String
    external override fun adminPage(address: String): String
    external override fun adminPageRemote(address: String, on: Boolean, kind: String, answer: String): String
    external override fun adminPageOpen(address: String, kind: String, answer: String): String
    external override fun adminPageClose()
    external override fun updateFind(): String
    external override fun updateDownload(dir: String): String

    private external fun keyJoined(code: String, sticky: String)
    private external fun typedJoined(text: String, sticky: String)
}

/** Seals the device tokens with a key that stays in the Android Keystore (store.rs). */
interface Sealer {
    fun seal(plain: ByteArray): ByteArray?
    fun unseal(sealed: ByteArray): ByteArray?
}
