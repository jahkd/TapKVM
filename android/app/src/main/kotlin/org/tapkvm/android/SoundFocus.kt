package org.tapkvm.android

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager

/** What Android says about the sound of this app (D226). */
enum class Focus {
    /** This app can play. */
    Gained,

    /** For a moment another app needs the speaker: a call, a voice message. */
    Paused,

    /** Another app plays now. */
    Lost,

    /** The headphones are out: the sound must not go on from the speaker. */
    Unplugged,
}

/** The answer for a focus change of Android. A sound that asks for less volume (a notification) changes nothing: Android lowers it itself. */
fun focusOf(change: Int): Focus? = when (change) {
    AudioManager.AUDIOFOCUS_GAIN -> Focus.Gained
    AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> Focus.Paused
    AudioManager.AUDIOFOCUS_LOSS -> Focus.Lost
    else -> null
}

/** Asks Android for the speaker, and follows other apps and the headphones while the app has it. */
class SoundFocus(private val ctx: Context, private val changed: (Focus) -> Unit) {
    private val am = ctx.getSystemService(AudioManager::class.java)
    private val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
        .setAudioAttributes(
            AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MOVIE).build(),
        )
        .setOnAudioFocusChangeListener { focusOf(it)?.let(changed) }
        .build()
    private var held = false
    private val unplugged = object : BroadcastReceiver() {
        override fun onReceive(c: Context, i: Intent) {
            if (i.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) changed(Focus.Unplugged)
        }
    }

    /** Whether this app can play now (not during a call). */
    fun take(): Boolean {
        if (am.requestAudioFocus(request) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) return false
        if (!held) {
            held = true
            ctx.registerReceiver(unplugged, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY), Context.RECEIVER_NOT_EXPORTED)
        }
        return true
    }

    fun leave() {
        if (!held) return
        held = false
        am.abandonAudioFocusRequest(request)
        ctx.unregisterReceiver(unplugged)
    }
}
