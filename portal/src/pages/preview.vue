<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, shallowRef, useTemplateRef, watch } from 'vue'
import KvmTools from '@/components/KvmTools.vue'
import PowerActions from '@/components/PowerActions.vue'
import { api, post } from '@/lib/api'
import { toast } from '@/lib/dialogs'
import { saveFile } from '@/lib/files'
import { guard } from '@/lib/guard'
import { useControl } from '@/lib/control'
import { useLoad } from '@/lib/load'
import { powerChip } from '@/lib/power'
import { audioBox, fullScreenControl, fullScreenKeys, pictureMode } from '@/lib/pure.js'
import { can } from '@/lib/session'
import { status } from '@/lib/status'
import { useStream, wantAudio } from '@/lib/stream'

const canvas = useTemplateRef<HTMLCanvasElement>('canvas')
const player = useTemplateRef<HTMLElement>('player')
const { running, picture, overlay, hint, video, state, kvm, typed, stats, software, share, decoderNote, send, start, stop, setSoftware, setShare } = useStream(canvas)

const SCALE_KEY = 'tapkvm.pv.scale'
const MODES = [['stretch', 'Stretch'], ['fit', 'Fit'], ['fill', 'Fill (crop)']] as const
const scale = shallowRef<string>(pictureMode(localStorage.getItem(SCALE_KEY)))
watch(scale, (v) => localStorage.setItem(SCALE_KEY, v))
const { locked, sticky, pad, pointer, wheel, tap, toggleModifier, combo } = useControl({ canvas, kvm, scale, send })
/** Lets go of the list, so that the keys go to the source. */
const letGo = (e: Event) => (e.target as HTMLElement).blur()
const help = shallowRef('')
const HELP: Record<string, string> = {
  picture: 'How the picture fills its space: Stretch uses all of it (the shape changes), Fit keeps the shape with bars, Fill keeps the shape and cuts the edges.',
  decoding: 'Select Software if the picture is green, broken or black only in this browser. It uses the processor of this computer. This preview then gets at most 1080p at 30. Without a second stream, all viewers get the same while it is open. The choice stays in this browser.',
  share: 'An admin of the box can then see the name and version of this browser and its system. They also see the number of processor cores, and what the video hardware can do. Each ten seconds, this page also sends numbers about the stream, and no picture. The box forgets all of it when the preview stops. The choice stays in this browser.',
  screen: 'While you control the source, Chrome and Edge also capture keys like Ctrl+W and Alt+Tab for it in full screen. Press Esc to leave.',
}
const toggleHelp = (what: string) => { help.value = help.value === what ? '' : what }

const sound = computed(() => audioBox(state.value?.audio ?? status.value?.stream?.audio, wantAudio.value))
const badges = computed(() => {
  const src = status.value?.input?.source, v = video.value, s = state.value
  return [
    src && `HDMI in ${src[0]}×${src[1]} @ ${src[2]} Hz`, v && `${v.width}×${v.height}@${v.fps}`, v && `${(v.bitrate_kbps / 1000).toFixed(1)} Mbps`,
    s && s.audio !== 'active' && (s.audio === 'unavailable' ? 'No audio' : `audio ${s.audio}`), s && `${s.viewers} viewer${s.viewers === 1 ? '' : 's'}`,
  ].filter(Boolean) as string[]
})

let gone = false
const asking = shallowRef(false)
const begin = guard(async () => {
  asking.value = true
  try {
    const { token } = await post('/api/session/stream-token')
    if (!gone) start(token) // never play on a page that a person left
  } finally { asking.value = false }
})
const snapshot = () => canvas.value?.toBlob((b) => {
  if (b) saveFile(b, `tapkvm-snapshot-${new Date().toISOString().replace(/[:.]/g, '-')}.png`)
  else toast('No picture yet', true)
}, 'image/png')

// ---- Control
const barShown = computed(() => kvm.value.available || !!kvm.value.controller)
const takeText = computed(() => (kvm.value.controller && !kvm.value.you ? `Take over from ${kvm.value.controller}` : 'Take control'))
const note = shallowRef('')
const kvmText = computed(() => {
  const k = kvm.value
  return note.value || typed.value || [k.you ? 'You are controlling: click and type on the picture.' : k.controller ? `${k.controller} is controlling.` : '', k.note].filter(Boolean).join(' ')
})
watch([kvm, typed], () => { note.value = '' })
const take = () => send({ type: 'kvm_take' })
const release = () => send({ type: 'kvm_release' })
const typeText = (text: string) => send({ type: 'kvm_text', text: text.replace(/\r\n?/g, '\n') })

// ---- Full screen: the browser gives more keys to the page, and the end of it gives back control that a person took there (D142).
const full = shallowRef(false)
const keyLock = fullScreenKeys((navigator as any).keyboard)
const control = fullScreenControl(release)
watch([full, () => kvm.value.you], ([f, you]) => { keyLock.update(f, you); control.update(f, you) }, { flush: 'sync' })
const screenChange = () => { full.value = !!document.fullscreenElement }
const leaveFull = () => document.exitFullscreen()
async function toggleFull() {
  try {
    if (document.fullscreenElement) await leaveFull()
    else await player.value!.requestFullscreen({ navigationUI: 'hide' })
  } catch { /* the browser refused, for example on an iPhone */ }
}
onMounted(() => document.addEventListener('fullscreenchange', screenChange))
onBeforeUnmount(() => {
  gone = true
  document.removeEventListener('fullscreenchange', screenChange)
  stop()
})

// Not in the poll: the box asks its root helper to read the LED.
const power = useLoad(() => api('/api/power'), { perm: 'power.control' })
</script>

<template>
  <div class="card">
    <div class="row mb-3">
      <button id="pv-start" class="btn btn-primary" type="button" :disabled="running || asking" @click="begin">Start preview</button><button id="pv-stop" class="btn" type="button" :disabled="!running" @click="stop()">Stop</button>
      <label class="check" :class="{ 'opacity-50': sound.disabled }" :title="sound.title"><input id="pv-audio" type="checkbox" :checked="sound.checked" :disabled="sound.disabled" @change="wantAudio = ($event.target as HTMLInputElement).checked"> audio</label><span v-if="sound.title" id="pv-audio-why" class="muted small">{{ sound.title }}</span>
      <button id="pv-snap" class="btn btn-sm" type="button" :disabled="!picture" @click="snapshot">Snapshot (PNG)</button>
      <label class="check">picture <select id="pv-scale" v-model="scale" class="field" @change="letGo"><option v-for="[v, t] in MODES" :key="v" :value="v">{{ t }}</option></select></label><button type="button" class="hint-btn" :aria-expanded="help === 'picture'" aria-label="More about the picture" @click="toggleHelp('picture')">?</button>
      <label class="check">video decoding <select id="pv-dec" class="field" :value="software ? 'software' : 'auto'" @change="setSoftware(($event.target as HTMLSelectElement).value === 'software'); letGo($event)"><option value="auto">Automatic</option><option value="software">Software</option></select></label><button type="button" class="hint-btn" :aria-expanded="help === 'decoding'" aria-label="More about video decoding" @click="toggleHelp('decoding')">?</button>
      <span id="pv-dec-note" class="muted small" role="status">{{ decoderNote }}</span>
      <label class="check"><input id="pv-share" type="checkbox" :checked="share" @change="setShare(($event.target as HTMLInputElement).checked); letGo($event)"> share device details</label><button type="button" class="hint-btn" :aria-expanded="help === 'share'" aria-label="More about device details" @click="toggleHelp('share')">?</button>
      <button id="kvm-fs" class="btn btn-sm" type="button" @click="toggleFull">Full screen</button><button type="button" class="hint-btn" :aria-expanded="help === 'screen'" aria-label="More about full screen" @click="toggleHelp('screen')">?</button>
      <span class="flex-1" /><span id="pv-stats" class="muted">{{ stats }}</span>
    </div>
    <div v-if="help" class="hint-detail mb-3">{{ HELP[help] }}</div>
    <div id="pv-badges" class="badges" aria-label="Stream status"><span v-for="b in badges" :key="b">{{ b }}</span></div>
    <div ref="player" class="player" :class="`pic-${scale}`">
      <canvas id="pv-canvas" ref="canvas" width="1280" height="720" :style="kvm.you ? { cursor: 'crosshair', touchAction: 'none' } : undefined" @pointermove="pointer" @pointerdown="pointer" @pointerup="pointer" @pointercancel="pointer" @wheel="wheel" @contextmenu="kvm.you && $event.preventDefault()" />
      <div v-if="overlay" id="pv-overlay" class="overlay"><div v-if="overlay.busy" class="spinner" /><div>{{ overlay.text }}</div><div v-if="overlay.more" class="mt-2 max-w-xl text-sm">{{ overlay.more }}</div></div>
      <div v-if="full" id="pv-fsbar" class="fs-bar" role="toolbar" aria-label="Full screen controls">
        <template v-if="barShown"><button v-if="kvm.you" id="fs-release" class="btn btn-sm" type="button" @click="release">Release control</button><button v-else id="fs-take" class="btn btn-sm btn-primary" type="button" :disabled="!kvm.available" @click="take">{{ takeText }}</button></template>
        <select id="fs-scale" v-model="scale" class="field" aria-label="Picture" @change="letGo"><option v-for="[v, t] in MODES" :key="v" :value="v">{{ t }}</option></select>
        <button id="fs-exit" class="btn btn-sm" type="button" @click="leaveFull">Exit full screen</button><span id="fs-status" class="small opacity-80">{{ badges.join(' · ') }}</span>
      </div>
    </div>
    <div v-if="hint" id="pv-hint" class="pv-note" role="status">{{ hint }}</div>
    <div v-if="can('power.control') && power.data.value" id="pv-power" class="row mt-3"><span class="small muted">Power</span><span id="pv-power-state" class="chip" :class="powerChip(power.data.value)[1]">{{ powerChip(power.data.value)[0] }}</span><span class="row"><PowerActions :power="power.data.value" @changed="power.load()" /></span></div>
    <div v-if="barShown" id="kvm-bar" class="row mt-3">
      <template v-if="kvm.you"><button id="kvm-release" class="btn btn-sm" type="button" @click="release">Release control</button><button v-if="kvm.mode === 'relative'" id="kvm-rehome" class="btn btn-sm" type="button" title="Moves the pointer to the corner again if it drifted" @click="send({ type: 'kvm_rehome' })">Re-home pointer</button></template>
      <button v-else id="kvm-take" class="btn btn-sm btn-primary" type="button" :disabled="!kvm.available" @click="take">{{ takeText }}</button>
      <span v-if="kvm.you && kvm.mode === 'relative' && !locked" id="kvm-lock-hint" class="muted small">Relative mouse: click the picture to capture your mouse, Esc to let go.</span>
      <span v-if="kvm.you && kvm.mode === 'absolute'" id="kvm-abs-hint" class="muted small">Pointer on the source not moving? Many DVRs and firmware screens ignore an absolute mouse: set Settings → Remote control → Mouse type to Relative.</span>
      <span id="kvm-status" class="small" role="status">{{ kvmText }}</span>
    </div>
    <KvmTools v-if="kvm.you" :sticky="sticky" :pad="pad" @text="typeText" @tap="tap" @modifier="toggleModifier" @combo="combo" @macro="send({ type: 'kvm_macro', name: $event })" @note="note = $event" />
    <p class="muted small mt-2">Uses WebCodecs (Chrome, Edge, Safari 16.4+). The preview counts as one viewer.</p>
  </div>
</template>
