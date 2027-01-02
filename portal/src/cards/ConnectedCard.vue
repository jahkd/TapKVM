<script setup lang="ts">
import { computed } from 'vue'
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import KeyValues from '@/components/KeyValues.vue'
import { BACKGROUND, api } from '@/lib/api'
import { useLoad } from '@/lib/load'
import { usePaging } from '@/lib/paging'
import { POLL_GAPS, USB_SPEED } from '@/lib/pure.js'

const near = useLoad((poll) => api('/api/connected', poll ? BACKGROUND : {}), { perm: 'dashboard.view', every: () => POLL_GAPS.connected })
const r = near.data
const netPages = usePaging<any>(() => r.value?.network)
const rows = computed<[string, unknown][]>(() => {
  const v = r.value
  if (!v) return []
  const src = v.hdmi.source, link = v.usb_host_link[0]
  return [
    ['HDMI source', src ? `${src[0]}×${src[1]} @ ${src[2]} Hz` : v.hdmi.hint || 'no signal'],
    ['Keyboard/mouse link to the source', link ? `${link.words}${link.speed && link.state === 'configured' ? ` (${link.speed})` : ''}` : 'not available on this board'], ['Viewers', String(v.viewers)],
  ]
})
</script>

<template>
  <div class="card wide" data-section="connected">
    <div class="row"><h2 class="!m-0">Connected devices</h2><span class="flex-1" /><button id="cd-refresh" class="btn btn-sm" type="button" @click="near.load">Refresh</button></div>
    <p class="muted small">USB devices plugged into this device, and other devices seen on the network recently.</p>
    <KeyValues id="cd-kv" class="mt-2" :rows="rows" />
    <h3 class="mt-3 text-sm font-medium">USB</h3>
    <DataTable id="cd-usb" fold="small" :heads="['Port', 'Device', 'ID', 'Speed']" :count="r?.usb.length ?? 0" :state="near.state.value" :error="near.error.value" empty="No USB devices found.">
      <tr v-for="u in r?.usb" :key="u.port"><td class="font-mono">{{ u.port }}</td><td>{{ [u.manufacturer, u.product].filter(Boolean).join(' ') || 'unknown' }}</td><td class="font-mono small">{{ u.vendor_id }}:{{ u.product_id }}</td><td>{{ (USB_SPEED as Record<string, string>)[u.speed] || u.speed }}</td></tr>
    </DataTable>
    <h3 class="mt-3 text-sm font-medium">Network neighbours</h3>
    <DataTable id="cd-net" fold="small" :heads="['Address', 'Hardware address', 'Interface']" :count="r?.network.length ?? 0" :state="near.state.value" :error="near.error.value" empty="No other devices seen on the network yet.">
      <tr v-for="n in netPages.rows" :key="`${n.interface} ${n.ip}`"><td class="font-mono">{{ n.ip }}</td><td class="font-mono small"><template v-if="n.mac">{{ n.mac }}</template><span v-else class="muted">hidden</span></td><td>{{ n.interface }}</td></tr>
    </DataTable>
    <PageBar id="cd-net-pages" :p="netPages" />
  </div>
</template>
