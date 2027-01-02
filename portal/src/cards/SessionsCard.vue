<script setup lang="ts">
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import { api, post } from '@/lib/api'
import { toast } from '@/lib/dialogs'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { usePaging } from '@/lib/paging'
import { canSignOut, fmtDur } from '@/lib/pure.js'
import { session } from '@/lib/session'

const list = useLoad(() => api('/api/sessions'))
const webPages = usePaging<any>(() => list.data.value?.web), appPages = usePaging<any>(() => list.data.value?.apps)
const mayEnd = (x: any) => canSignOut(x, list.data.value?.me, session.perms)
const end = guard(async (id: string) => { await post('/api/sessions/revoke', { id }); toast('Signed out'); await list.load() })
const endOthers = guard(async () => { const r = await post('/api/sessions/revoke-others'); toast(`${r.revoked} other session(s) signed out`); await list.load() })
</script>

<template>
  <div class="card wide" data-section="sessions">
    <div class="row"><h2 class="!m-0">Signed-in sessions</h2><span class="flex-1" /><button id="ss-others" class="btn btn-sm" type="button" @click="endOthers">Sign out everywhere else</button></div>
    <DataTable id="ss-web" class="mt-2" fold="wide" :heads="['User', 'From', 'Browser', 'Signed in', 'Idle', '']" :count="list.data.value?.web.length ?? 0" :state="list.state.value" :error="list.error.value" empty="No admin-page sessions.">
      <tr v-for="x in webPages.rows" :key="x.id"><td>{{ x.username }} <span v-if="x.current" class="chip ok">this browser</span> <span v-if="x.elevated" class="chip warn">elevated</span></td><td class="font-mono">{{ x.ip }}</td><td class="small">{{ String(x.agent || '').slice(0, 60) }}</td><td>{{ fmtTime(x.created) }}</td><td>{{ fmtDur(x.idle_secs) }}</td><td class="actions"><button v-if="mayEnd(x)" class="btn btn-sm btn-danger" type="button" @click="end(x.id)">Sign out</button></td></tr>
    </DataTable>
    <PageBar id="ss-web-pages" :p="webPages" />
    <h3>App sign-ins</h3>
    <DataTable id="ss-apps" fold="wide" :heads="['User', 'Device', 'Last seen', 'From', 'Expires', '']" :count="list.data.value?.apps.length ?? 0" :state="list.state.value" :error="list.error.value" empty="No app sign-ins.">
      <tr v-for="x in appPages.rows" :key="x.id"><td>{{ x.username }}</td><td>{{ x.device }} <span class="muted">{{ x.platform }}</span></td><td>{{ fmtTime(x.last_seen) }}</td><td class="font-mono">{{ x.last_ip }}</td><td>{{ fmtTime(x.expires) }}</td><td class="actions"><button v-if="mayEnd(x)" class="btn btn-sm btn-danger" type="button" @click="end(x.id)">Sign out</button></td></tr>
    </DataTable>
    <PageBar id="ss-apps-pages" :p="appPages" />
  </div>
</template>
