<script setup lang="ts">
import { computed } from 'vue'
import KeyValues from '@/components/KeyValues.vue'
import MeterBar from '@/components/MeterBar.vue'
import SparkLine from '@/components/SparkLine.vue'
import { BACKGROUND, api } from '@/lib/api'
import { fmtTime } from '@/lib/format'
import { useLoad } from '@/lib/load'
import { POLL_GAPS, fmtBytes, fmtDur, fmtRate, niceMax, pct } from '@/lib/pure.js'
import { status } from '@/lib/status'

// The box measures only while a page asks for it (D78).
const stats = useLoad(() => api('/api/system/stats', BACKGROUND), { perm: 'dashboard.view', every: () => (document.hidden ? 1000 : POLL_GAPS.stats) })
const r = stats.data
const samples = computed<any[]>(() => r.value?.samples ?? [])
const cur = computed(() => samples.value.at(-1))
// The time on the graph grows from 3 minutes to all of the history: a new graph is then not a thin strip.
const slots = computed(() => Math.min(r.value?.history_max ?? 36, Math.max(samples.value.length, 36)))
const cores = (n: number) => `${n} core${n === 1 ? '' : 's'}`
const info = computed<[string, unknown][]>(() => {
  const i = r.value?.info
  return i ? [
    ['Name', i.hostname], ['Model', i.model], ['Processor', i.cpu_model ? `${i.cpu_model} · ${cores(i.cores)}` : cores(i.cores)], ['System', i.os],
    ['Kernel', i.kernel ? `${i.kernel} (${i.arch})` : i.arch], ['TapKVM', `v${i.version} · board profile ${i.board}`], ['Board profile', i.board_status],
  ] : []
})
const memory = computed(() => (cur.value ? pct(cur.value.mem_used_mb, cur.value.mem_total_mb) : 0))
const nets = computed(() => {
  const all: any[] = cur.value?.net ?? []
  const of = (s: any, name: string) => s.net.find((n: any) => n.iface === name)
  // The interfaces with traffic. Without any traffic, the first one.
  const busy = all.filter((n) => samples.value.some((s) => { const x = of(s, n.iface); return x && (x.rx || x.tx) }))
  return (busy.length ? busy : all.slice(0, 1)).map((n) => {
    const rx = samples.value.map((s) => of(s, n.iface)?.rx ?? null), tx = samples.value.map((s) => of(s, n.iface)?.tx ?? null)
    return { ...n, rxs: rx, txs: tx, top: niceMax(Math.max(...rx, ...tx), 1000) }
  })
})
const health = computed<[string, unknown][]>(() => {
  const s = status.value, y = s?.system
  if (!y) return []
  const c = s.clock
  const how = c?.synced ? 'NTP' : c?.last_fix && `${c.last_fix.source}, ${fmtTime(c.last_fix.at)}`
  return [
    ['Power', y.throttled && `${y.throttled} ${y.throttled_flags.length ? `– ${y.throttled_flags.join(', ')}` : '(OK)'}${y.voltage_ignored ? ', low voltage ignored (config.txt)' : ''}`],
    ['Uptime', y.uptime_s && fmtDur(y.uptime_s)], ['Server uptime', fmtDur(s.server.uptime_s)],
    ['TLS fingerprint', s.server.fingerprint + (s.server.custom_tls ? ' (custom certificate)' : '')],
    ['Clock', c && `${c.trusted ? 'OK' : 'not synchronised'}${how ? ` (${how})` : ''}`],
  ]
})
</script>

<template>
  <div id="st-row" v-balance class="grid-cards mb-4">
    <div class="card" data-section="system"><div class="row"><h2 class="!m-0">System</h2><span class="flex-1" /><span v-if="r?.uptime_s" id="st-up" class="muted small">up {{ fmtDur(r.uptime_s) }}</span></div><p v-if="stats.state.value === 'failed'" class="muted">{{ stats.error.value }}</p><KeyValues id="st-info" :rows="info" /></div>
    <div class="card" data-section="cpu">
      <div class="row"><h2 class="!m-0">CPU</h2><span class="flex-1" /><span v-if="cur?.temp_c != null" id="st-temp" class="muted small">{{ cur.temp_c.toFixed(1) }} °C</span></div>
      <div class="stat"><span id="st-cpu" class="big">{{ !cur ? '–' : cur.cpu == null ? '…' : `${cur.cpu.toFixed(0)} %` }}</span><span v-if="cur" id="st-load" class="muted small">load {{ cur.load.map((x: number) => x.toFixed(2)).join(' · ') }}</span></div>
      <SparkLine :values="samples.map((s) => s.cpu)" :max="100" :slots="slots" label="CPU use, last minutes" />
      <div v-if="cur?.cores.length > 1" id="st-cores" class="cores"><div v-for="(c, i) in cur.cores" :key="i"><span>Core {{ Number(i) + 1 }}</span><MeterBar :percent="c" /><span>{{ c.toFixed(0) }} %</span></div></div>
    </div>
    <div class="card" data-section="memory">
      <div class="row"><h2 class="!m-0">Memory</h2><span class="flex-1" /><span v-if="cur" id="st-swap" class="muted small">{{ cur.swap_total_mb ? `swap ${cur.swap_used_mb} / ${cur.swap_total_mb} MB` : 'no swap' }}</span></div>
      <div class="stat"><span id="st-mem" class="big">{{ cur ? `${memory.toFixed(0)} %` : '–' }}</span><span v-if="cur" class="muted small">{{ cur.mem_used_mb }} of {{ cur.mem_total_mb }} MB in use</span></div>
      <SparkLine :values="samples.map((s) => pct(s.mem_used_mb, s.mem_total_mb))" :max="100" :slots="slots" label="Memory in use, last minutes" />
      <p v-if="cur?.tapkvm_rss_mb != null" id="st-rss" class="muted small mt-2">TapKVM itself uses {{ cur.tapkvm_rss_mb }} MB.</p>
    </div>
    <div class="card" data-section="traffic">
      <h2>Network traffic</h2>
      <div id="st-net" class="flex flex-col gap-3">
        <div v-for="n in nets" :key="n.iface"><div class="row small"><b>{{ n.iface }}</b><span class="flex-1" /><span class="legend">in {{ fmtRate(n.rx) }}</span><span class="legend tx">out {{ fmtRate(n.tx) }}</span></div><SparkLine :values="n.rxs" :second="n.txs" :max="n.top" :slots="slots" :label="`Traffic on ${n.iface}`" /></div>
        <p v-if="!nets.length" class="muted small">{{ cur ? 'No network interface.' : '…' }}</p>
      </div>
    </div>
    <div class="card" data-section="space">
      <h2>Storage</h2>
      <div id="st-disks" class="flex flex-col gap-3">
        <div v-for="d in cur?.disks" :key="d.name"><div class="row small"><b>{{ d.name === 'data' ? 'TapKVM data' : 'System' }}</b><span class="flex-1" /><span>{{ fmtBytes(d.total - d.free) }} of {{ fmtBytes(d.total) }} used · {{ fmtBytes(d.free) }} free</span></div><MeterBar :percent="pct(d.total - d.free, d.total)" /></div>
        <p v-if="!cur?.disks.length" class="muted small">{{ cur ? 'Unknown.' : '…' }}</p>
      </div>
    </div>
    <div class="card" data-section="health"><h2>Health</h2><KeyValues id="d-sys-kv" :rows="health" /></div>
  </div>
</template>
