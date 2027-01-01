<script setup lang="ts">
import { computed, shallowRef } from 'vue'
import DataTable from '@/components/DataTable.vue'
import { fmtMs } from '@/lib/format'
import { guard } from '@/lib/guard'
import ModalDialog from './ModalDialog.vue'

/** The device and the stream of a viewer, as its app tells them (D259, D262). Each look is in the audit trail. */
const { first, again } = defineProps<{ first: any; again: () => Promise<any> }>()
const emit = defineEmits<{ close: [] }>()
const d = shallowRef(first)
const device = computed(() => [['App', d.value.app], ['System', d.value.system], ['Decodes now', d.value.playing], ['Video hardware', d.value.hardware]].filter((x) => x[1]))
const findings = computed<{ level: string; text: string }[]>(() => d.value.stream?.findings ?? [])
const rows = computed<any[]>(() => (d.value.stream?.snapshots ?? []).slice(0, 12))
const perSecond = (n: number, s: any) => (s.seconds ? Math.round(n / s.seconds) : 0)
const refresh = guard(async () => { d.value = await again() })
</script>

<template>
  <ModalDialog v-slot="{ close }" class="max-w-4xl" @close="emit('close')">
    <h2>{{ d.device_name }} of {{ d.user }}</h2>
    <template v-for="[name, value] in device" :key="name"><p class="label">{{ name }}</p><div class="secret small">{{ value }}</div></template>
    <h3 class="mt-4">Stream</h3>
    <ul id="vd-findings" class="mt-1 grid gap-1"><li v-for="f in findings" :key="f.text" class="flex items-start gap-2"><span class="chip shrink-0" :class="f.level === 'ok' ? 'ok' : 'warn'">{{ f.level === 'ok' ? 'OK' : 'Check' }}</span><span>{{ f.text }}</span></li></ul>
    <p v-if="!rows.length" class="muted small mt-2">No report of the stream yet. The app sends one each ten seconds.</p>
    <DataTable v-else id="vd-table" class="mt-2" :heads="['Time', 'Received', 'Sent', 'Pictures/s', 'Left out', 'Decoding', 'Longest wait', 'Sound gaps']" :count="rows.length" state="ready">
      <tr v-for="s in rows" :key="s.at"><td>{{ fmtMs(s.at) }}</td><td>{{ (s.kbps / 1000).toFixed(1) }} Mbps</td><td>{{ (s.sent_kbps / 1000).toFixed(1) }} Mbps</td><td>{{ perSecond(s.shown, s) }} of {{ perSecond(s.received, s) }}</td><td>{{ s.dropped }}</td><td>{{ s.decode_ms ? `${s.decode_ms.toFixed(1)} ms` : '–' }}, {{ s.hardware ? 'hardware' : 'software' }}</td><td>{{ s.longest_gap_ms }} ms</td><td>{{ s.sound_gaps }}</td></tr>
    </DataTable>
    <p class="muted small mt-2">The app sends these values, because the person there allowed it. The box checks them, and forgets them when the viewer disconnects.</p>
    <div class="row mt-4 justify-end"><button id="vd-refresh" class="btn" type="button" @click="refresh">Refresh</button><button class="btn" type="button" @click="close">Close</button></div>
  </ModalDialog>
</template>
