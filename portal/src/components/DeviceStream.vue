<script setup lang="ts">
import { computed } from 'vue'
import DataTable from '@/components/DataTable.vue'
import { fmtMs } from '@/lib/format'

/** What the app of a device told about it and about its stream (D259, D262): now, or in a connection that is over (D263). */
const { about, stream } = defineProps<{ about: any; stream: any }>()
const device = computed(() => [['App', about?.app], ['System', about?.system], ['Decoder', about?.playing], ['Video hardware', about?.hardware]].filter((x) => x[1]))
const findings = computed<{ level: string; text: string }[]>(() => stream?.findings ?? [])
const rows = computed<any[]>(() => (stream?.snapshots ?? []).slice(0, 12))
const perSecond = (n: number, s: any) => (s.seconds ? Math.round(n / s.seconds) : 0)
</script>

<template>
  <template v-for="[name, value] in device" :key="name"><p class="label">{{ name }}</p><div class="secret small">{{ value }}</div></template>
  <h3 class="mt-4">Stream</h3>
  <ul class="vd-findings mt-1 grid gap-1"><li v-for="f in findings" :key="f.text" class="flex items-start gap-2"><span class="chip shrink-0" :class="f.level === 'ok' ? 'ok' : 'warn'">{{ f.level === 'ok' ? 'OK' : 'Check' }}</span><span>{{ f.text }}</span></li></ul>
  <p v-if="!rows.length" class="muted small mt-2">No report of the stream. The app sends the first one after six seconds.</p>
  <DataTable v-else class="vd-table mt-2" :heads="['Time', 'Received', 'Sent', 'Pictures/s', 'Left out', 'Decoding', 'Longest wait', 'Sound gaps']" :count="rows.length" state="ready">
    <tr v-for="s in rows" :key="s.at"><td>{{ fmtMs(s.at) }}</td><td>{{ (s.kbps / 1000).toFixed(1) }} Mbps</td><td>{{ (s.sent_kbps / 1000).toFixed(1) }} Mbps</td><td>{{ perSecond(s.shown, s) }} of {{ perSecond(s.received, s) }}</td><td>{{ s.dropped }}</td><td>{{ s.decode_ms ? `${s.decode_ms.toFixed(1)} ms` : '–' }}, {{ s.hardware ? 'hardware' : 'software' }}</td><td>{{ s.longest_gap_ms }} ms</td><td>{{ s.sound_gaps }}</td></tr>
  </DataTable>
</template>
