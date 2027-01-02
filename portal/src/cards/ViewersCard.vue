<script setup lang="ts">
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import ViewerDialog from '@/components/ViewerDialog.vue'
import { ensureElevated } from '@/lib/actions'
import { BACKGROUND, api, post } from '@/lib/api'
import { openDialog } from '@/lib/ask'
import { toast } from '@/lib/dialogs'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { usePaging } from '@/lib/paging'
import { decoderText, fmtBytes, streamText } from '@/lib/pure.js'
import { can } from '@/lib/session'

const viewers = useLoad<any[]>(() => api('/api/viewers', BACKGROUND), { perm: 'users.view', every: () => 2000 })
const pages = usePaging<any>(() => viewers.data.value)
const kick = guard(async (id: string) => { await post(`/api/viewers/${id}/kick`); toast('Viewer disconnected'); await viewers.load() })
/** The device of a viewer: the box asks for the code first and records who looked (D259). */
const details = guard(async (id: number) => {
  await ensureElevated()
  const d = await post(`/api/viewers/${id}/details`)
  const again = async () => { await ensureElevated(); return post(`/api/viewers/${id}/details`) }
  await openDialog(ViewerDialog, { first: d, again }).catch(() => {})
})
</script>

<template>
  <div id="dw-viewers" class="card wide" data-section="viewers">
    <h2>Connected viewers</h2>
    <DataTable id="viewers-table" fold="wide" :heads="['User', 'Device', 'IP', 'Connected', 'Sent', 'RTT', 'Can play', 'Stream', 'State', '']" :count="viewers.data.value?.length ?? 0" :state="viewers.state.value" :error="viewers.error.value" empty="No viewers connected.">
      <tr v-for="v in pages.rows" :key="v.id"><td>{{ v.user }}</td><td>{{ v.device_name }} <span class="muted">{{ v.platform }}</span></td><td class="mono">{{ v.ip }}</td><td>{{ fmtTime(v.connected_at) }}</td><td>{{ fmtBytes(v.bytes_sent) }}</td><td>{{ v.rtt_ms != null ? `${v.rtt_ms} ms` : '–' }}</td><td class="small">{{ decoderText(v.decoder) }}</td><td class="small">{{ streamText(v) }}</td><td><span class="chip" :class="v.lagging ? 'warn' : 'ok'">{{ v.lagging ? 'lagging' : 'ok' }}</span> <span v-if="v.skipped" class="muted">{{ v.skipped }} skipped</span></td><td class="actions"><button v-if="v.details" class="btn btn-sm viewer-details" type="button" @click="details(v.id)">Details</button> <button v-if="can('devices.manage')" class="btn btn-sm btn-danger" type="button" @click="kick(v.id)">Disconnect</button></td></tr>
    </DataTable>
    <PageBar id="viewers-pages" :p="pages" />
  </div>
</template>
