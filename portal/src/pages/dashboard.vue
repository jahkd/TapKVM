<script setup lang="ts">
import { computed, onMounted, shallowRef, watch } from 'vue'
import ConnectedCard from '@/cards/ConnectedCard.vue'
import OverviewCards from '@/cards/OverviewCards.vue'
import StatsCards from '@/cards/StatsCards.vue'
import ViewersCard from '@/cards/ViewersCard.vue'
import DataTable from '@/components/DataTable.vue'
import KeyValues from '@/components/KeyValues.vue'
import { withRisk } from '@/lib/actions'
import { api, post } from '@/lib/api'
import { toast } from '@/lib/dialogs'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { needrestartChip } from '@/lib/needrestart'
import { diskWords, fmtBytes, fmtDisk, levelNote, recLabel, recToggleNext, secondText } from '@/lib/pure.js'
import { copyProtection } from '@/lib/protection'
import { can } from '@/lib/session'
import { poll, refreshStatus, status } from '@/lib/status'
import { notInstalled, tool, tools, useTools } from '@/lib/tools'

type Chip = [string, string]
type Rows = [string, unknown][]
const INPUT: Record<string, Chip> = { locked: ['Signal locked', 'ok'], unstable: ['Unstable (holding last frame)', 'warn'], lost: ['No signal / recovering', 'err'], starting: ['Starting…', 'warn'] }
const AUDIO: Record<string, Chip> = { active: ['Audio streaming', 'ok'], paused: ['Paused', 'warn'], unavailable: ['No audio', 'err'], disabled: ['Disabled', ''] }
const chipOf = (texts: Record<string, Chip>, key?: string): Chip => (key ? texts[key] ?? [key, ''] : ['…', ''])
const mbps = (kbps: number) => (kbps / 1000).toFixed(1)
// Without the dashboard permission the status has no stream.
const s = computed(() => (status.value?.stream ? status.value : null))

const banners = computed(() => {
  const v = s.value
  if (!v) return []
  const b = v.backup
  return ([
    ['err', v.stream.input !== 'locked' && v.input.hint], ['err', v.hardware?.key_problem], ['err', v.hardware?.rtc_problem && `Hardware clock: ${v.hardware.rtc_problem}`], ['warn', v.clock?.warning],
    ['warn', b?.last_error ? `Scheduled backup failed: ${b.last_error}` : b?.reminder && 'No backup in the last 30 days: download one (System → Storage & backup) or schedule automatic backups.'],
    ['err', v.storage?.last_error && `Saving the database failed: ${v.storage.last_error}`],
  ] as Chip[]).filter(([, text]) => text)
})
const input = computed<Rows>(() => {
  const i = s.value?.input
  return i ? [
    ['Source', i.source ? `${i.source[0]}×${i.source[1]} @ ${i.source[2]} fps` : '–'], ['Capture', `${i.backend} → ${i.encoder}${i.zero_copy ? ' (zero-copy)' : ''}`], ['EDID', i.edid_profile],
    ['Delivered', `${(i.delivered_fps || 0).toFixed(0)} fps`], ['Pipeline restarts', i.restarts], ['Recovery attempts', i.failures || '0'], ['Lost since', i.lost_since && fmtTime(i.lost_since)],
    ['Last error', i.last_error], ['Diagnosis', s.value.stream.input !== 'locked' ? i.hint : null], ['Copy protection', copyProtection(s.value.stream.input, i)],
  ] : []
})
const stream = computed<Rows>(() => {
  if (!s.value) return []
  const { video: v, quality: q, recording: rec } = s.value
  return [
    ['Resolution', v ? `${v.width}×${v.height}` : '–'], ['Bitrate', v ? `${mbps(v.bitrate_kbps)} Mbps` : '–'], ['Codec', v?.codec],
    ['Quality', `level ${q.level} of ${q.ladder.length - 1} · ${s.value.stream.auto_quality ? 'automatic' : 'fixed'}`], ['Light stream', secondText(s.value.input)], ['Note', levelNote(q, s.value.input)],
    ['Uplink budget', `${mbps(q.effective_budget_kbps)} Mbps${q.effective_budget_kbps < q.budget_kbps ? ` (learned, configured ${mbps(q.budget_kbps)})` : ''}`],
    ['Viewers', `${s.value.viewers} / ${s.value.max_viewers}`], ['Recording', rec?.active ? `${rec.file || 'starting…'} · ${fmtBytes(rec.bytes)}` : null],
  ]
})
const network = computed<Rows>(() => {
  if (!s.value) return []
  const w = s.value.wifi || {}, dbm = s.value.system.wifi_signal_dbm
  return [
    ['Mode', w.wifi_present === false ? 'No Wi-Fi on this device' : w.mode === 'hotspot' ? `Setup hotspot "${w.hotspot_ssid}" (${w.hotspot_clients ?? 0} connected)` : w.mode ? 'Wi-Fi client' : 'Wi-Fi helper not running'],
    ['Network', w.ssid ? `${w.ssid} (${w.signal ?? '?'} %)` : w.ethernet ? 'Ethernet' : w.mode && 'not connected'], ['Signal', dbm != null ? `${dbm} dBm` : null],
    ['IP', w.ip], ['Offline for', w.offline_secs ? `${w.offline_secs} s` : null], ['Last error', w.last_error],
  ]
})
const disk = computed(() => diskWords(s.value?.disk_kind))
const store = computed<Rows>(() => {
  if (!s.value) return []
  const t = s.value.storage || {}, ev = s.value.events_24h || {}
  return [
    ['Database', disk.value.db], ['Last saved', t.last_flush ? fmtTime(t.last_flush) : 'not yet this run'], ['Size', t.last_bytes ? fmtBytes(t.last_bytes) : null], ['SHA-256', t.last_sha256 && `${t.last_sha256.slice(0, 16)}…`],
    ['Flushes / skipped', `${t.flushes || 0} / ${t.skipped || 0}`], ['Error', t.last_error], ['Warnings / errors (24 h)', `${ev.warn || 0} / ${ev.error || 0}`],
  ]
})
const rescan = guard(async () => { await post('/api/input/rescan'); toast('Rescanning HDMI input…') })
const restart = guard(async () => { await post('/api/input/restart'); toast('Restarting video pipeline…') })
const flush = guard(async () => {
  const r = await post('/api/system/flush')
  toast(r === 'Unchanged' ? 'Nothing changed since the last save' : r.Written ? `Saved and verified (${fmtBytes(r.Written.bytes)})` : 'Saved')
})

// ---- Recording. A status from before the click must not turn the button back (P-A8).
const recording = shallowRef(false)
const recBusy = shallowRef('')
let recAfter = 0
watch(status, (v) => { if (poll.shown > recAfter && !recBusy.value) recording.value = !!v?.recording?.active }, { immediate: true })
const toggleRecording = guard(async () => {
  const next = recToggleNext(recording.value)
  recBusy.value = next.busy
  try {
    const r = recording.value ? await post(next.route) : await withRisk('/api/recording/start', {})
    recAfter = poll.asked
    recording.value = !!r.active
  } finally { recBusy.value = '' }
  toast(recording.value ? 'Recording started (see System → Storage & backup)' : 'Recording stopped')
  void refreshStatus()
})

// ---- Tools: the last results, without a new scan
const bans = useLoad(() => api('/api/fail2ban'), { perm: 'compliance.view', now: false })
const loadTools = useTools(() => (tool('fail2ban').installed ? bans.load() : undefined))
onMounted(guard(async () => { if (can('dashboard.view')) await loadTools() }))
const restarts = computed(() => {
  const t = tool('needrestart'), last = tools.value?.needrestart_last
  if (!t.supported) return null
  return {
    chip: t.installed ? needrestartChip(last) : [notInstalled(), 'warn'],
    rows: (t.installed && last ? [['Services', String(last.services?.length ?? 0)], ['Kernel', last.kernel?.reboot ? 'restart needed' : 'current'], ['Checked', fmtTime(last.checked)]] : []) as Rows,
  }
})
const guardCard = computed(() => {
  const t = tool('fail2ban'), f = bans.data.value
  if (!t.supported || !can('compliance.view')) return null
  if (!t.installed) return { chip: [notInstalled(), 'warn'], rows: [] as Rows }
  if (!f) return { chip: ['…', ''], rows: [] as Rows }
  const jails: any[] = f.jails ?? []
  const sum = (k: string) => String(jails.reduce((n, j) => n + (j[k] || 0), 0))
  return { chip: f.active ? ['on', 'ok'] : ['not running', 'warn'], rows: [['Banned now', sum('banned_now')], ['Banned since start', sum('banned_total')], ['Jails', jails.map((j) => j.name).join(', ') || '–']] as Rows }
})

const hw = useLoad(() => api('/api/system/hardware'), { perm: 'dashboard.view' })
const IF_TONE: Record<string, string> = { up: 'ok', dormant: 'warn', lowerlayerdown: 'warn' }
const nets = computed<any[]>(() => (hw.data.value?.interfaces ?? []).filter((i: any) => i.kind !== 'virtual' || i.state === 'up'))
const disks = computed<any[]>(() => hw.data.value?.disks ?? [])
</script>

<template>
  <div id="d-banners"><div v-for="[tone, text] in banners" :key="text" class="banner" :class="tone">{{ text }}</div></div>
  <StatsCards />
  <div v-balance class="grid-cards">
    <div class="card" data-section="input">
      <h2>HDMI input</h2><p><span id="d-input" class="chip" :class="chipOf(INPUT, s?.stream.input)[1]">{{ chipOf(INPUT, s?.stream.input)[0] }}</span></p><KeyValues id="d-input-kv" class="mt-2" :rows="input" />
      <div v-if="can('input.control')" class="row mt-3"><button id="btn-rescan" class="btn btn-sm" type="button" @click="rescan">Rescan input</button><button id="btn-restart-pipe" class="btn btn-sm" type="button" @click="restart">Restart pipeline</button></div>
    </div>
    <div class="card" data-section="stream">
      <h2>Stream</h2><div id="d-mode" class="big">{{ s?.video ? `${s.video.height}p${s.video.fps}` : '–' }}</div><KeyValues id="d-stream-kv" class="mt-2" :rows="stream" />
      <div v-if="can('recording.manage')" class="row mt-3"><button id="rec-toggle" class="btn btn-sm" :class="{ 'btn-danger': recLabel(recording).danger }" type="button" :disabled="!!recBusy" @click="toggleRecording">{{ recBusy || recLabel(recording).text }}</button><RouterLink class="btn btn-sm" to="/system/storage">Recordings…</RouterLink></div>
    </div>
    <OverviewCards />
    <div v-if="restarts" id="dw-restarts" class="card" data-section="restarts"><div class="row"><h2 class="!m-0">Restarts</h2><span class="flex-1" /><span class="chip" :class="restarts.chip[1]">{{ restarts.chip[0] }}</span></div><KeyValues class="mt-2" :rows="restarts.rows" /><div class="row mt-3"><RouterLink class="btn btn-sm" to="/system/restarts">Open</RouterLink></div></div>
    <div v-if="guardCard" id="dw-f2b" class="card" data-section="fail2ban"><div class="row"><h2 class="!m-0">Brute-force protection</h2><span class="flex-1" /><span class="chip" :class="guardCard.chip[1]">{{ guardCard.chip[0] }}</span></div><KeyValues class="mt-2" :rows="guardCard.rows" /><div class="row mt-3"><RouterLink class="btn btn-sm" to="/compliance/fail2ban">Open</RouterLink></div></div>
    <div class="card" data-section="audio"><h2>Audio</h2><p><span id="d-audio" class="chip" :class="chipOf(AUDIO, s?.stream.audio)[1]">{{ chipOf(AUDIO, s?.stream.audio)[0] }}</span></p><KeyValues v-if="s" id="d-audio-kv" class="mt-2" :rows="[['Source', s.audio.source], ['Channels', s.audio.channels], ['Rate', s.audio.rate && `${s.audio.rate} Hz`], ['Level', s.audio.silent && s.stream.audio === 'active' ? 'Silence: the source sends no sound now' : ''], ['Reason', s.audio.reason]]" /></div>
    <div class="card" data-section="network"><h2>Network</h2><KeyValues id="d-net-kv" :rows="network" /></div>
    <div class="card" data-section="database"><h2>Storage &amp; integrity</h2><KeyValues id="d-store-kv" :rows="store" /><div v-if="can('settings.manage')" class="row mt-3"><button id="btn-flush" class="btn btn-sm" type="button" @click="flush">{{ disk.button }}</button></div></div>
    <div id="dw-ifaces" class="card" data-section="interfaces">
      <div class="row"><h2 class="!m-0">Network interfaces</h2><span class="flex-1" /><RouterLink class="small" to="/system/hardware">All hardware</RouterLink></div>
      <DataTable id="dw-if-table" class="mt-2" fold="small" :heads="['Interface', 'Kind', 'State', 'Address']" :count="nets.length" :state="hw.state.value" :error="hw.error.value" empty="No network interfaces found.">
        <tr v-for="i in nets" :key="i.name"><td class="font-mono">{{ i.name }}</td><td>{{ i.kind }}{{ i.speed_mbps ? `, ${i.speed_mbps} Mbit/s` : '' }}</td><td><span class="chip" :class="IF_TONE[i.state]">{{ i.state }}</span></td><td class="font-mono">{{ i.addresses?.[0] || '–' }} <span v-if="i.addresses?.length > 1" class="muted">+{{ i.addresses.length - 1 }}</span></td></tr>
      </DataTable>
    </div>
    <div id="dw-disks" class="card" data-section="disks">
      <div class="row"><h2 class="!m-0">Disks</h2><span class="flex-1" /><RouterLink class="small" to="/system/hardware">All hardware</RouterLink></div>
      <DataTable id="dw-disk-table" class="mt-2" fold="small" :heads="['Device', 'Kind', 'Size', 'Model']" :count="disks.length" :state="hw.state.value" :error="hw.error.value" empty="No disks found.">
        <tr v-for="d in disks" :key="d.name"><td class="font-mono">{{ d.name }}</td><td>{{ d.kind }}</td><td>{{ fmtDisk(d.size_bytes) }}</td><td>{{ d.model || '–' }}</td></tr>
      </DataTable>
    </div>
    <ViewersCard v-if="can('users.view')" />
    <ConnectedCard />
  </div>
</template>
