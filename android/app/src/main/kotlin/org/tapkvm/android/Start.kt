package org.tapkvm.android

import android.app.Activity
import android.app.role.RoleManager
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.net.Uri
import android.provider.Settings
import android.util.Log

/** The settings of the start (D232). */
const val DEFAULT_BOX = "default-box"
const val CAPTURE_MOUSE = "capture-mouse"
const val SHARE_DETAILS = "share-details"
const val START_AFTER_BOOT = "start-after-boot"
const val KIOSK = "kiosk"

/** The name that a saved box keeps when its address changes: its certificate. */
fun idOf(b: SavedBox): String = b.id.ifEmpty { b.address }

/** Opens TapKVM after the device started, when the person wants it and Android allows it. */
class Booted : BroadcastReceiver() {
    override fun onReceive(ctx: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_BOOT_COMPLETED) return
        val prefs = SharedPrefs(ctx.getSharedPreferences("tapkvm", Context.MODE_PRIVATE))
        // In kiosk mode, Android opens TapKVM itself: it is the Home app.
        if (prefs.get(START_AFTER_BOOT, "") != "yes" || prefs.get(KIOSK, "") == "yes") return
        // Android lets an app open its window from the background only with this permission.
        if (!Settings.canDrawOverlays(ctx)) return
        runCatching { ctx.startActivity(Intent(ctx, TapKvmActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            .onFailure { Log.w("TapKVM", "no start after boot: $it") }
    }
}

/** TapKVM as the Home app: the entry in the manifest is off until the person turns on kiosk mode. */
class HomeApp(private val a: Activity) {
    private val entry = ComponentName(a.packageName, "org.tapkvm.android.KioskHome")
    private val roles = a.getSystemService(RoleManager::class.java)

    val now: Boolean get() = roles?.isRoleHeld(RoleManager.ROLE_HOME) == true

    fun offer(on: Boolean) = a.packageManager.setComponentEnabledSetting(
        entry,
        if (on) PackageManager.COMPONENT_ENABLED_STATE_ENABLED else PackageManager.COMPONENT_ENABLED_STATE_DISABLED,
        PackageManager.DONT_KILL_APP,
    )

    /** Android's question, or null on a device that has no Home app to change. */
    fun question(): Intent? = roles?.takeIf { it.isRoleAvailable(RoleManager.ROLE_HOME) }?.createRequestRoleIntent(RoleManager.ROLE_HOME)
}

fun overlaySettings(ctx: Context): Intent = Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.fromParts("package", ctx.packageName, null))

fun pixelsOf(b: Bitmap): IntArray = IntArray(b.width * b.height).also { b.getPixels(it, 0, b.width, 0, 0, b.width, b.height) }
