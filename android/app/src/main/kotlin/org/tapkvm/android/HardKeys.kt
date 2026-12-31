package org.tapkvm.android

import android.view.KeyEvent.*

/** A key of a real keyboard: Android's code, the number of its place (Linux input-event-codes.h), and its name for the box. */
private class HardKey(val android: Int, val place: Int, val code: String)

private val KEYS: List<HardKey> = buildList {
    fun k(android: Int, place: Int, code: String) = add(HardKey(android, place, code))
    // The letters by their places on the keyboard, row by row.
    for ((first, row) in listOf(16 to "QWERTYUIOP", 30 to "ASDFGHJKL", 44 to "ZXCVBNM")) {
        row.forEachIndexed { i, c -> k(KEYCODE_A + (c - 'A'), first + i, "Key$c") }
    }
    for (d in 1..9) k(KEYCODE_0 + d, 1 + d, "Digit$d")
    k(KEYCODE_0, 11, "Digit0")
    k(KEYCODE_MINUS, 12, "Minus")
    k(KEYCODE_EQUALS, 13, "Equal")
    k(KEYCODE_LEFT_BRACKET, 26, "BracketLeft")
    k(KEYCODE_RIGHT_BRACKET, 27, "BracketRight")
    k(KEYCODE_SEMICOLON, 39, "Semicolon")
    k(KEYCODE_APOSTROPHE, 40, "Quote")
    k(KEYCODE_GRAVE, 41, "Backquote")
    k(KEYCODE_BACKSLASH, 43, "Backslash")
    k(KEYCODE_COMMA, 51, "Comma")
    k(KEYCODE_PERIOD, 52, "Period")
    k(KEYCODE_SLASH, 53, "Slash")
    // From here on, the place is not asked: these keys are the same on each layout.
    k(KEYCODE_ESCAPE, 0, "Escape")
    k(KEYCODE_DEL, 0, "Backspace")
    k(KEYCODE_TAB, 0, "Tab")
    k(KEYCODE_ENTER, 0, "Enter")
    k(KEYCODE_SPACE, 0, "Space")
    k(KEYCODE_CTRL_LEFT, 0, "ControlLeft")
    k(KEYCODE_CTRL_RIGHT, 0, "ControlRight")
    k(KEYCODE_SHIFT_LEFT, 0, "ShiftLeft")
    k(KEYCODE_SHIFT_RIGHT, 0, "ShiftRight")
    k(KEYCODE_ALT_LEFT, 0, "AltLeft")
    k(KEYCODE_ALT_RIGHT, 0, "AltRight")
    k(KEYCODE_META_LEFT, 0, "MetaLeft")
    k(KEYCODE_META_RIGHT, 0, "MetaRight")
    k(KEYCODE_CAPS_LOCK, 0, "CapsLock")
    k(KEYCODE_NUM_LOCK, 0, "NumLock")
    k(KEYCODE_SCROLL_LOCK, 0, "ScrollLock")
    k(KEYCODE_SYSRQ, 0, "PrintScreen")
    k(KEYCODE_BREAK, 0, "Pause")
    k(KEYCODE_INSERT, 0, "Insert")
    k(KEYCODE_FORWARD_DEL, 0, "Delete")
    k(KEYCODE_MOVE_HOME, 0, "Home")
    k(KEYCODE_MOVE_END, 0, "End")
    k(KEYCODE_PAGE_UP, 0, "PageUp")
    k(KEYCODE_PAGE_DOWN, 0, "PageDown")
    k(KEYCODE_DPAD_UP, 0, "ArrowUp")
    k(KEYCODE_DPAD_DOWN, 0, "ArrowDown")
    k(KEYCODE_DPAD_LEFT, 0, "ArrowLeft")
    k(KEYCODE_DPAD_RIGHT, 0, "ArrowRight")
    k(KEYCODE_MENU, 0, "ContextMenu")
    for (f in 1..12) k(KEYCODE_F1 + f - 1, 0, "F$f")
    for (d in 0..9) k(KEYCODE_NUMPAD_0 + d, 0, "Numpad$d")
    k(KEYCODE_NUMPAD_DIVIDE, 0, "NumpadDivide")
    k(KEYCODE_NUMPAD_MULTIPLY, 0, "NumpadMultiply")
    k(KEYCODE_NUMPAD_SUBTRACT, 0, "NumpadSubtract")
    k(KEYCODE_NUMPAD_ADD, 0, "NumpadAdd")
    k(KEYCODE_NUMPAD_DOT, 0, "NumpadDecimal")
    k(KEYCODE_NUMPAD_ENTER, 0, "NumpadEnter")
    k(KEYCODE_MEDIA_PLAY_PAUSE, 0, "MediaPlayPause")
    k(KEYCODE_MEDIA_NEXT, 0, "MediaTrackNext")
    k(KEYCODE_MEDIA_PREVIOUS, 0, "MediaTrackPrevious")
    k(KEYCODE_MEDIA_STOP, 0, "MediaStop")
}

/**
 * Keys that Android has no name for, or another name in each version: F13 to F24, and the keys
 * of Japanese and Korean keyboards. They count only by their place.
 */
private val ONLY_PLACE: Map<Int, String> = (13..24).associate { 170 + it to "F$it" } +
    mapOf(86 to "IntlBackslash", 89 to "IntlRo", 92 to "Convert", 93 to "KanaMode", 94 to "NonConvert", 122 to "Lang1", 123 to "Lang2", 124 to "IntlYen")

private val BY_PLACE = KEYS.filter { it.place > 0 }.associate { it.place to it.code }
private val BY_KEY = KEYS.associateBy { it.android }

/**
 * The name of a key for the box, or null for a key that stays with Android (volume, Back, Home).
 * The source has its own keyboard layout, so a letter key counts by its place: a French keyboard
 * has another letter there. An event without a place counts by its letter.
 */
fun hardKey(keyCode: Int, place: Int): String? {
    ONLY_PLACE[place]?.let { return it }
    val k = BY_KEY[keyCode] ?: return null
    return if (k.place > 0) BY_PLACE[place] ?: k.code else k.code
}
