package org.tapkvm.android

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.content.IntentCompat
import java.io.File

/**
 * The app's own update (D171): the APK that the engine downloaded and checked against
 * the release's signed checksum list goes to Android's installer. Android installs it
 * only when it has the same signature as this app.
 *
 * From Android 12, when TapKVM installed the app before, the update needs no question
 * (USER_ACTION_NOT_REQUIRED); the first time, Android asks once. Android closes the app
 * while it installs; [Updated] then shows a notification that opens the new version.
 */
object ApkInstaller {
    /** Failures for the screens (set by the activity). */
    @Volatile
    var failed: (String) -> Unit = {}

    /** Whether the app is on the screen: Android lets only then a receiver open a question. */
    @Volatile
    var visible = false

    /** Hand [apk] to Android's installer. */
    fun install(ctx: Context, apk: String) {
        val pm = ctx.packageManager
        if (!pm.canRequestPackageInstalls()) {
            // Android's switch "Install unknown apps" for TapKVM: once, by the person.
            val i = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${ctx.packageName}"))
            ctx.startActivity(i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            failed("Allow TapKVM to install updates, then select Check for updates again.")
            return
        }
        val installer = pm.packageInstaller
        var id = -1
        try {
            val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
                setAppPackageName(ctx.packageName)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
            }
            id = installer.createSession(params)
            installer.openSession(id).use { s ->
                val file = File(apk)
                s.openWrite("tapkvm.apk", 0, file.length()).use { out ->
                    file.inputStream().use { it.copyTo(out) }
                    s.fsync(out)
                }
                // Mutable: the installer adds the result. Explicit: only this app's receiver gets it.
                val status = Intent(ctx, InstallStatus::class.java).setPackage(ctx.packageName)
                val pi = PendingIntent.getBroadcast(ctx, id, status, PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
                s.commit(pi.intentSender)
            }
        } catch (e: Exception) {
            // An open session keeps its copy of the APK on the phone.
            if (id != -1) {
                try {
                    installer.abandonSession(id)
                } catch (gone: RuntimeException) {
                    Log.w("TapKVM", "update session: ${gone.javaClass.simpleName}")
                }
            }
            failed("The update did not start: ${e.message ?: e.javaClass.simpleName}")
        }
    }
}

/** The installer's answer: its question to the person, or why it failed. */
class InstallStatus : BroadcastReceiver() {
    override fun onReceive(ctx: Context, intent: Intent) {
        when (val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                val ask = IntentCompat.getParcelableExtra(intent, Intent.EXTRA_INTENT, Intent::class.java) ?: return
                ask.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                if (ApkInstaller.visible) {
                    ctx.startActivity(ask)
                } else {
                    // In the background Android blocks the question: a notification opens it.
                    val open = PendingIntent.getActivity(ctx, 1, ask, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
                    if (!notice(ctx, "An update of TapKVM is ready", "Tap to install it.", open)) {
                        ApkInstaller.failed("The update waits for your answer. Select Check for updates again.")
                    }
                }
            }
            PackageInstaller.STATUS_SUCCESS -> {}
            else -> {
                val why = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: "status $status"
                ApkInstaller.failed("The update was not installed: $why")
            }
        }
    }
}

/** Android installed a new version of TapKVM: a notification opens it. */
class Updated : BroadcastReceiver() {
    override fun onReceive(ctx: Context, intent: Intent) {
        if (intent.action != Intent.ACTION_MY_PACKAGE_REPLACED) return
        val version = ctx.packageManager.getPackageInfo(ctx.packageName, 0).versionName ?: ""
        val open = PendingIntent.getActivity(
            ctx,
            0,
            Intent(ctx, TapKvmActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_IMMUTABLE,
        )
        notice(ctx, "TapKVM $version is installed", "Tap to open TapKVM.", open)
    }
}

/** A notification about the app's update; false when Android does not allow one. */
private fun notice(ctx: Context, title: String, text: String, open: PendingIntent): Boolean {
    if (ctx.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) return false
    val nm = ctx.getSystemService(NotificationManager::class.java) ?: return false
    nm.createNotificationChannel(NotificationChannel("updates", "Updates", NotificationManager.IMPORTANCE_DEFAULT))
    val n = NotificationCompat.Builder(ctx, "updates")
        .setSmallIcon(R.mipmap.ic_launcher)
        .setContentTitle(title)
        .setContentText(text)
        .setContentIntent(open)
        .setAutoCancel(true)
        .build()
    nm.notify(1, n)
    return true
}
