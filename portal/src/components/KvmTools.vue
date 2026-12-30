<script setup lang="ts">
import { shallowRef } from 'vue'
import { api } from '@/lib/api'
import { useLoad } from '@/lib/load'
import HintText from './HintText.vue'

/** What the source gets without a real key: text, special keys, combinations and macros. */
const { sticky, pad } = defineProps<{ sticky: ReadonlySet<string>; pad: string }>()
const emit = defineEmits<{ text: [text: string]; tap: [code: string]; modifier: [code: string]; combo: [keys: string]; macro: [name: string]; note: [text: string] }>()
const PASTE_MAX = 4000
const KEYS = [['Enter', 'Enter'], ['Escape', 'Esc'], ['Backspace', '⌫'], ['Tab', 'Tab'], ['ArrowLeft', '←'], ['ArrowUp', '↑'], ['ArrowDown', '↓'], ['ArrowRight', '→']] as const
const NAMES: Record<string, string> = { Backspace: 'Backspace', ArrowLeft: 'Left', ArrowUp: 'Up', ArrowDown: 'Down', ArrowRight: 'Right' }
const MODS = [['ControlLeft', 'Ctrl'], ['AltLeft', 'Alt'], ['ShiftLeft', 'Shift'], ['MetaLeft', 'Win']] as const
const COMBOS: [string, string][] = [
  ['ControlLeft+AltLeft+Delete', 'Ctrl+Alt+Del'], ['ControlLeft+KeyC', 'Ctrl+C (copy / stop a command)'], ['ControlLeft+KeyV', 'Ctrl+V (paste)'], ['ControlLeft+KeyX', 'Ctrl+X (cut)'], ['ControlLeft+KeyZ', 'Ctrl+Z (undo)'],
  ['ControlLeft+KeyA', 'Ctrl+A (select all)'], ['ControlLeft+KeyS', 'Ctrl+S (save)'], ['ControlLeft+KeyD', 'Ctrl+D (end of input / log out)'], ['ControlLeft+KeyL', 'Ctrl+L (clear screen)'], ['ControlLeft+KeyW', 'Ctrl+W (close tab)'],
  ['ControlLeft+ShiftLeft+KeyC', 'Ctrl+Shift+C (terminal copy)'], ['ControlLeft+ShiftLeft+KeyV', 'Ctrl+Shift+V (terminal paste)'], ['ControlLeft+ShiftLeft+Escape', 'Ctrl+Shift+Esc (Task Manager)'], ['ControlLeft+AltLeft+KeyT', 'Ctrl+Alt+T (Linux terminal)'],
  ['AltLeft+Tab', 'Alt+Tab'], ['AltLeft+F4', 'Alt+F4 (close window)'], ['MetaLeft', 'Win / Super'], ['MetaLeft+KeyR', 'Win+R (Run)'], ['MetaLeft+KeyD', 'Win+D (desktop)'], ['MetaLeft+KeyL', 'Win+L (lock)'],
  ['PrintScreen', 'Print Screen'], ['ContextMenu', 'Menu key'], ['Delete', 'Delete'], ['Insert', 'Insert'], ['Home', 'Home'], ['End', 'End'], ['PageUp', 'Page Up'], ['PageDown', 'Page Down'],
  ...Array.from({ length: 12 }, (_, i): [string, string] => [`F${i + 1}`, `F${i + 1}`]),
  ['ControlLeft+AltLeft+F1', 'Ctrl+Alt+F1 (Linux console 1)'], ['ControlLeft+AltLeft+F2', 'Ctrl+Alt+F2 (console 2)'], ['ControlLeft+AltLeft+F3', 'Ctrl+Alt+F3 (console 3)'], ['ControlLeft+AltLeft+F7', 'Ctrl+Alt+F7 (graphical session)'],
]
const text = shallowRef('')
const shown = shallowRef(false)
const combo = shallowRef(COMBOS[0]![0])
const macro = shallowRef('')
// Without an answer, the list stays away.
const macros = useLoad<string[]>(async () => {
  const names = await api('/api/kvm/macros').then((r) => (r.macros ?? []).map((m: any) => m.name), () => [])
  macro.value = names[0] ?? ''
  return names
})
function sendText() { emit('text', text.value); text.value = '' }
async function paste() {
  let t: string
  try { t = await navigator.clipboard.readText() } catch { emit('note', 'The browser did not allow reading the clipboard. Paste into the text box instead.'); return }
  if (t.length > PASTE_MAX) emit('note', `Clipboard has ${t.length} characters. Only ${PASTE_MAX} are typed.`)
  emit('text', t.slice(0, PASTE_MAX))
}
</script>

<template>
  <div id="kvm-touch" class="mt-2">
    <div class="row">
      <input id="kvm-text" v-model="text" class="field flex-1 min-w-0" :type="shown ? 'text' : 'password'" autocomplete="new-password" autocapitalize="none" autocorrect="off" spellcheck="false" placeholder="Type text to send (e.g. a password)" data-lpignore="true" data-1p-ignore name="kvm_text" aria-label="Text to send to the source" @keydown.enter.prevent="sendText">
      <label class="check small"><input v-model="shown" type="checkbox"> show</label><button id="kvm-text-send" class="btn btn-sm" type="button" @click="sendText">Send text</button>
    </div>
    <div class="row mt-2"><button v-for="[code, label] in KEYS" :key="code" class="btn btn-sm" type="button" :aria-label="NAMES[code]" @click="emit('tap', code)">{{ label }}</button></div>
    <HintText>Hold a modifier key down, or send a combination.<template #more>Ctrl, Alt, Shift and Win stay down until you tap them again. On a phone: tap Ctrl, then type c for Ctrl+C.</template></HintText>
    <div class="row mt-2">
      <span class="small muted">Hold:</span><button v-for="[code, label] in MODS" :key="code" class="btn btn-sm" :class="{ 'btn-primary': sticky.has(code) }" type="button" :aria-pressed="sticky.has(code)" :title="code === 'MetaLeft' ? 'Windows / Super / Command key' : undefined" @click="emit('modifier', code)">{{ label }}</button>
      <select id="kvm-combo" v-model="combo" class="field" aria-label="Key combination"><option v-for="[keys, label] in COMBOS" :key="keys" :value="keys">{{ label }}</option></select><button id="kvm-combo-send" class="btn btn-sm" type="button" @click="emit('combo', combo)">Send keys</button>
      <span v-if="macros.data.value?.length" id="kvm-macro-row" class="row"><select id="kvm-macro" v-model="macro" class="field" aria-label="Macro"><option v-for="m in macros.data.value" :key="m">{{ m }}</option></select><button id="kvm-macro-run" class="btn btn-sm" type="button" title="Plays the saved key sequence on the source" @click="emit('macro', macro)">Run macro</button></span>
      <button id="kvm-paste" class="btn btn-sm" type="button" title="Types the text on your computer's clipboard into the source" @click="paste">Paste my clipboard</button>
    </div>
    <HintText>Keyboard: every key and combination you press goes to the source (Ctrl+C, Ctrl+V…).<template #more>Your browser and computer keep some keys for themselves (Ctrl+W, Ctrl+T, Alt+Tab, the Windows key, Ctrl+Alt+Del): send those with <b>Send keys</b>, or use <b>Full screen</b> in Chrome or Edge, which passes most of them on. You cannot copy <i>from</i> the source because the picture is only video. <b>Paste my clipboard</b> types your clipboard into the source.</template></HintText>
    <p class="muted small mt-1">Touch: tap = click, touch and move = drag (draw an unlock pattern), hold still = right-click (menu). Mouse and keyboard work directly on the picture.</p>
    <HintText>Gamepad: left stick moves the pointer, A clicks, B right-clicks. Press a button once so the browser sees the pad. <span v-if="pad" id="kvm-pad" class="chip">Gamepad: {{ pad }}</span><template #more>Hold RT for a slow pointer. Hold A to drag. X or Start = Enter, Y or Back = Esc, D-pad = arrows, LB/RB or the right stick = scroll.</template></HintText>
  </div>
</template>
