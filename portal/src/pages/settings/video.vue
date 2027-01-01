<script setup lang="ts">
import { computed, onScopeDispose, reactive, shallowRef, watch } from 'vue'
import HintText from '@/components/HintText.vue'
import KeyValues from '@/components/KeyValues.vue'
import PageForm from '@/components/PageForm.vue'
import { withRisk } from '@/lib/actions'
import { api, post } from '@/lib/api'
import { toast } from '@/lib/dialogs'
import { NUMBER } from '@/lib/field'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { budgetText, capabilityNote, cardOptions, encoderOptions, maxModeOptions } from '@/lib/pure.js'
import { can } from '@/lib/session'
import { status } from '@/lib/status'

const manage = can('settings.manage')
/** The settings after a save. The forms keep what a person typed. */
const lines = shallowRef<any>(null)
const settings = useLoad(() => api('/api/settings'), { perm: 'settings.view' })
const s = settings.data
const caps = useLoad(() => api('/api/capabilities'), { perm: 'dashboard.view' })
const note = (what: string) => capabilityNote(caps.data.value?.[what])
const source = computed(() => { const x = status.value?.input?.source; return x ? `${x[0]}×${x[1]} @ ${x[2]} Hz` : '' })

// ---- Quality. The levels come with the status of the box.
const q = reactive({ quality_auto: true, pinned_level: 0, budget_kbps: '' as number | '', max_viewers: '' as number | '', beyond_board_limit: false, max_mode: 'auto', second_stream: 'auto', encoder_mode: '' })
const card = shallowRef('auto')
const edid = reactive({ edid_profile: '', edid_color: 'auto', edid_force: false })
const audio = shallowRef(false)
watch(s, (v) => {
  Object.assign(q, { quality_auto: v.quality_auto, pinned_level: v.pinned_level, budget_kbps: v.budget_kbps, max_viewers: v.max_viewers, beyond_board_limit: !!v.board_limit?.lifted, max_mode: v.max_mode || 'auto', second_stream: v.second_stream || 'auto', encoder_mode: v.encoder_mode || '' })
  Object.assign(edid, { edid_profile: v.edid_profile, edid_color: v.edid_color || 'auto', edid_force: !!v.edid_force })
  card.value = v.card?.mode ?? 'auto'
  audio.value = v.audio_enabled
})
const ladder = computed<any[]>(() => status.value?.quality?.ladder ?? [])
const limit = computed(() => {
  const l = s.value?.board_limit ?? {}
  if (!(l.max_bitrate_kbps > 0 || l.max_fps > 0 || l.max_fps_1080 > 0)) return ''
  return `This board is set up for at most ${l.max_bitrate_kbps ? `${l.max_bitrate_kbps} kbit/s` : "its encoder's rate"}${l.max_fps ? ` and ${l.max_fps} frames a second` : ''}. Going beyond asks you to accept the risk first.`
})
async function saveQuality() {
  const { encoder_mode, ...rest } = q
  await withRisk('/api/settings', { ...rest, budget_kbps: Number(q.budget_kbps), max_viewers: Number(q.max_viewers), ...(encoder_mode ? { encoder_mode } : {}) })
  toast('Quality settings saved')
  lines.value = await api('/api/settings')
}

// ---- The lines that follow the box, without a change of the forms
const now = computed(() => lines.value ?? s.value)
const edidRows = computed<[string, unknown][]>(() => [
  ['Offered now', now.value?.edid_active && `${now.value.edid_active}${now.value.edid_force ? ' (only this mode)' : ' (and other modes the source may pick)'}`],
  ['Source is sending', source.value || 'no signal'], ['EDID fallback', now.value && (now.value.edid_fallback || 'none')],
])
let timer = 0
onScopeDispose(() => clearTimeout(timer))
async function saveEdid() {
  await post('/api/settings', { ...edid })
  toast('HDMI mode saved. The source is detecting the input again.')
  timer = window.setTimeout(guard(async () => { lines.value = await api('/api/settings') }), 6000)
}
async function saveCard() {
  await post('/api/settings', { card_mode: card.value })
  toast('Capture card mode saved. The picture starts again.')
}
const saveAudio = guard(async () => { await post('/api/settings', { audio_enabled: audio.value }); toast('Audio setting saved') })
</script>

<template>
  <div v-balance class="grid-forms">
    <p v-if="settings.state.value === 'failed'" class="card wide">Could not load the settings: {{ settings.error.value }}</p>
    <div class="card" data-section="quality">
      <h2>Video quality</h2>
      <template v-for="what in ['capture', 'encoder']" :key="what"><p v-if="note(what)" class="banner warn">{{ note(what) }}</p></template>
      <PageForm id="q-form" :submit="saveQuality">
        <label class="check"><input id="q-auto" v-model="q.quality_auto" type="checkbox"> Automatic (recommended)</label>
        <p class="muted small mt-1">Starts at the best quality, checked whenever a viewer joins or leaves. If the connection is too slow, the bitrate drops first, then the picture goes to 720p.</p>
        <label class="label" for="q-level">Fixed level (when automatic is off)</label>
        <select id="q-level" v-model="q.pinned_level" class="field w-full"><option v-for="(l, i) in ladder" :key="i" :value="i">{{ i }}: {{ l.width }}×{{ l.height }} @ {{ l.fps }} fps, {{ (l.bitrate_kbps / 1000).toFixed(0) }} Mbps</option><option v-if="!ladder.length" :value="q.pinned_level" disabled>Levels appear once an HDMI source is connected</option></select>
        <label class="label" for="q-budget">Uplink budget for all viewers (kbit/s)</label>
        <input id="q-budget" v-model="q.budget_kbps" class="field w-full" required min="1000" max="200000" data-setting="quality.budget_kbps" v-bind="NUMBER">
        <HintText id="q-budget-help">Upload speed shared by all viewers, 1000 to 200000 kbit/s (16000 unless the config file says otherwise). Lower it if the stream slows your network.<template #more>Automatic quality keeps the stream under it, and lowers it by itself for a while when the connection cannot carry it: Dashboard → Stream shows the value in use. A fixed level ignores it.</template></HintText>
        <p v-if="s" id="q-budget-need" class="muted small mt-1">{{ budgetText(ladder, now.budget_kbps) }}</p>
        <label class="label" for="q-viewers">Viewers at the same time</label>
        <input id="q-viewers" v-model="q.max_viewers" class="field w-full" required min="1" max="100" data-setting="server.max_viewers" v-bind="NUMBER">
        <HintText id="q-viewers-help">Apps and browser previews together, 1 to 100 (6 unless the config file says otherwise). The next one sees "server full".<template #more>A change counts from the next viewer on. A lower number sends nobody away. All viewers share the uplink budget. With more viewers, increase it too, or each one gets a lower quality.</template></HintText>
        <label class="label" for="q-max">Largest video</label>
        <select id="q-max" v-model="q.max_mode" class="field w-full"><option v-for="[v, t] in maxModeOptions(s?.encoder_limit)" :key="String(v)" :value="v">{{ t }}</option></select>
        <HintText>Automatic uses what the encoder of this device can do.<template #more>More than 1080p at 30 is used only while each viewer of the main stream can play it. Apps older than 1.6.0 cannot say that they can. They get the light stream if the second stream is possible, else they bring all viewers to 1080p at 30. Home Assistant always gets the main stream, so it does this too. If the encoder is too slow in use, TapKVM goes back to 1080p at 30 and shows it on the Dashboard.</template></HintText>
        <label class="label" for="q-second">Second stream</label>
        <select id="q-second" v-model="q.second_stream" class="field w-full"><option value="auto">Automatic (recommended)</option><option value="on">On</option><option value="off">Off</option></select>
        <HintText id="q-second-help">A light stream (720p at 30) for viewers that cannot follow the main one. The others keep the full picture.<template #more>Automatic needs enough reserve of the encoder. On works with less. If the encoder cannot do it, TapKVM refuses On. The light stream starts when a viewer cannot play the main one, or is slow for 3 seconds while others keep up. The picture then stops for a moment. The viewer goes back by itself later. Both streams count for the uplink budget.</template></HintText>
        <p v-if="now?.second_note" id="q-second-note" class="muted small mt-1">Not possible now: {{ now.second_note }}.</p>
        <label class="label" for="q-encoder">Video encoder</label>
        <select id="q-encoder" v-model="q.encoder_mode" class="field w-full"><option v-for="[v, t] in s ? encoderOptions(s) : []" :key="v" :value="v">{{ t }}</option></select>
        <p class="muted small mt-1">The picture stops for a moment when the encoder changes. System → Hardware shows why an encoder does not work.</p>
        <p v-if="now?.encoder_instead" id="q-encoder-note" class="banner warn" role="status">{{ now.encoder_instead }} TapKVM selects the encoder automatically.</p>
        <div v-if="limit" id="q-beyond-row" class="mt-3"><label class="check"><input id="q-beyond" v-model="q.beyond_board_limit" type="checkbox"> Go beyond this board's recommended limits</label><p class="muted small mt-1">{{ limit }}</p></div>
        <p v-if="manage" class="mt-3"><button id="q-save" class="btn btn-primary" type="submit" :disabled="!s">Save</button></p>
      </PageForm>
    </div>
    <div v-if="s?.card" id="card-mode-card" class="card" data-section="card">
      <h2>Capture card mode</h2>
      <PageForm id="card-form" :submit="saveCard">
        <label class="label" for="card-mode">Size and frame rate</label>
        <select id="card-mode" v-model="card" class="field w-full"><option v-for="[v, t] in cardOptions(s.card)" :key="v" :value="v">{{ t }}</option></select>
        <HintText>These are the modes that the connected capture card offers.<template #more>If the capture card does not have the saved mode, TapKVM uses the nearest one. Select the size and the frame rate that viewers must get. Automatic uses 1080p at 30, or a larger or faster 16:9 mode if the encoder, Largest video and the uplink budget permit it. A mode in the config file stays. Video quality → Largest video is the limit for viewers.</template></HintText>
        <KeyValues id="card-kv" class="my-2" :rows="[['Card is sending', source || 'no picture']]" />
        <p v-if="manage" class="mt-3"><button id="card-save" class="btn btn-primary" type="submit">Save</button></p>
      </PageForm>
    </div>
    <div v-else id="edid-card" class="card" data-section="input">
      <h2>HDMI input mode</h2>
      <PageForm id="edid-form" :submit="saveEdid">
        <label class="label" for="edid-profile">Mode offered to the HDMI source</label>
        <select id="edid-profile" v-model="edid.edid_profile" class="field w-full"><option v-for="c in s?.edid_choices" :key="c.value" :value="c.value">{{ c.label }}</option></select>
        <label class="label mt-2" for="edid-color">Colour format offered</label>
        <select id="edid-color" v-model="edid.edid_color" class="field w-full"><option value="auto">Automatic: RGB and YCbCr (the source picks)</option><option value="rgb">RGB only (try this if colours are wrong or the picture stays black)</option></select>
        <label class="check mt-2"><input id="edid-force" v-model="edid.edid_force" type="checkbox"> Force this mode: offer only this one</label>
        <HintText>Normally the source may also pick other listed modes (720p, 1280×1024, 1600×900 and more), so it can always send something it supports.<template #more>Forcing leaves only the mode above, like a dummy plug made for one resolution. If the picture then stays black, the source cannot send that mode. Untick it.</template></HintText>
        <HintText>The capture board tells the source (e.g. your DVR) which modes it accepts. The source then switches to this one.<template #more>Pick 720p 60 Hz for the smoothest menus and mouse, 1080p for detail, 24 Hz for films. 1080p 50/60 Hz is not offered: small boards cannot capture or encode it. Saving makes the source re-detect the input (a few seconds without picture). If the picture does not change, also set the output resolution in the source's own menu.</template></HintText>
        <KeyValues id="edid-kv" class="my-2" :rows="edidRows" />
        <p v-if="manage" class="mt-3"><button id="edid-save" class="btn btn-primary" type="submit" :disabled="!s">Save and re-detect</button></p>
      </PageForm>
    </div>
    <div class="card" data-section="audio">
      <h2>Audio</h2>
      <label class="check"><input id="a-enabled" v-model="audio" type="checkbox"> Stream HDMI audio</label>
      <p v-if="note('audio')" class="banner warn">{{ note('audio') }}</p>
      <HintText>On boards with an HDMI-to-CSI capture board (such as the C790), needs its I2S audio wires connected to the board.<template #more>Without them viewers see "No audio". Connect them and audio starts by itself.</template></HintText>
      <p v-if="manage" class="mt-3"><button id="a-save" class="btn" type="button" :disabled="!s" @click="saveAudio">Save</button></p>
    </div>
  </div>
</template>
