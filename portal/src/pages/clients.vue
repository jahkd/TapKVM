<script setup lang="ts">
import { computed, reactive } from 'vue'
import AccessDialog from '@/components/AccessDialog.vue'
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import PageForm from '@/components/PageForm.vue'
import PairingDialog from '@/components/PairingDialog.vue'
import ReportsDialog from '@/components/ReportsDialog.vue'
import { ensureElevated, withRisk } from '@/lib/actions'
import { api, post } from '@/lib/api'
import { openDialog } from '@/lib/ask'
import { ask } from '@/lib/ask-fields'
import { confirmDialog, toast } from '@/lib/dialogs'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { showInfo } from '@/lib/info'
import { useLoad } from '@/lib/load'
import { usePaging } from '@/lib/paging'
import { addUserRoles, clientUsername, deleteGroup, passwordRules, removeDevice } from '@/lib/pure.js'
import { can, session } from '@/lib/session'

const manage = can('users.manage'), devicesToo = can('devices.manage')
const HELPERS = { ask: confirmDialog, request: api }
const users = useLoad<any[]>(() => api('/api/users'), { perm: 'users.view' })
const devices = useLoad<any[]>(() => api('/api/devices'), { perm: 'users.view' })
const catalog = useLoad(() => api('/api/perms'), { perm: 'users.view' })
const userPages = usePaging(() => users.data.value), devicePages = usePaging(() => devices.data.value)
const groups = computed<any[]>(() => catalog.data.value?.groups ?? [])
const groupName = (id: number) => groups.value.find((g) => g.id === id)?.name ?? `#${id}`
const everyPerm = computed(() => catalog.data.value?.perms.length ?? 0)
const reload = () => Promise.all([users.load(), devices.load(), catalog.load()])
const showPairing = (props: { client?: any; pairing?: any }) => openDialog(PairingDialog, props).catch(() => {})

// ---- Clients
const form = reactive({ name: '', note: '' })
const userName = computed(() => clientUsername(form.name))
async function addClient() {
  const r = await post('/api/clients', { name: form.name.trim(), note: form.note.trim() || null, pairing: true })
  Object.assign(form, { name: '', note: '' })
  void reload()
  void showPairing({ client: r, pairing: r.pairing })
}

// ---- Users
const addUser = guard(async () => {
  const rule = passwordRules((await api('/api/session')).password_rules)
  const v = await ask({
    title: 'Add user', action: 'Create',
    fields: [
      { name: 'new_username', label: 'Username', required: true, attrs: { 'pattern': '[A-Za-z0-9._\\-]{2,32}', 'data-rule': '2 to 32 letters, digits and . _ -' } },
      { name: 'role', label: 'Role', kind: 'select', value: 'viewer', options: addUserRoles(session.perms, catalog.data.value).map((r: any) => [r.value, r.label] as [string, string]) },
      { name: 'password', label: `Password (empty = generate, ${rule.label})`, kind: 'password', repeat: 'Repeat the password', attrs: { minlength: rule.minlength, maxlength: rule.maxlength } },
    ],
  })
  const r = await withRisk('/api/users', { username: v.new_username.trim(), role: v.role, password: v.password || null })
  void reload()
  await showInfo({ title: `User "${r.username}" created`, text: `Role: ${r.role}. The password is shown only once.`, secret: r.password })
})
const pair = guard(async (u: any) => { await showPairing({ pairing: await post(`/api/users/${u.id}/pairing`) }) })
const resetPassword = guard(async (u: any) => {
  const yes = await confirmDialog(`Give "${u.username}" a new password? The old one stops working and their admin-page sessions end now.`, { title: 'Reset password', action: 'Reset password', danger: true, option: 'Also sign out their apps (they must sign in again)' })
  if (!yes) return
  const r = await post(`/api/users/${u.id}`, { reset_password: true, sign_out_apps: typeof yes === 'object' && yes.option })
  const n = Number(r.ended_sessions) || 0
  await showInfo({
    title: 'New password', secret: r.password,
    after: `${n === 1 ? '1 admin-page session was' : `${n} admin-page sessions were`} signed out. ${r.apps_signed_out ? 'Their apps were signed out.' : 'App sign-ins keep working: revoke their devices to make the apps sign in again.'}`,
  })
})
const editAccess = guard(async (u: any) => {
  await post(`/api/users/${u.id}`, await openDialog<object>(AccessDialog, { catalog: catalog.data.value, user: u }))
  toast('Access saved')
  await reload()
})
const setDisabled = guard(async (u: any) => {
  if (!u.disabled && !(await confirmDialog(`Disable "${u.username}"? They are signed out of the admin page and the apps now. They cannot sign in until you enable them again.`, { title: 'Disable user', action: 'Disable', danger: true }))) return
  await post(`/api/users/${u.id}`, { disabled: !u.disabled })
  await reload()
})
const deleteUser = guard(async (u: any) => {
  if (!(await confirmDialog(`Delete user "${u.username}" and all their devices? This cannot be undone.`, { title: 'Delete user', action: 'Delete user', danger: true, check: true }))) return
  await api(`/api/users/${u.id}`, { method: 'DELETE' })
  await reload()
})

// ---- Groups
const editGroup = guard(async (g?: any) => {
  const body = await openDialog<object>(AccessDialog, { catalog: catalog.data.value, group: g, editsGroup: true })
  await post(g ? `/api/groups/${g.id}` : '/api/groups', body)
  toast('Group saved')
  await reload()
})
const removeGroup = guard(async (g: any) => { if (await deleteGroup(g, HELPERS)) { toast('Group deleted'); await reload() } })

// ---- Devices
const renameDevice = guard(async (d: any) => {
  const v = await ask({ title: 'Rename device', action: 'Rename', fields: [{ name: 'device_label', label: 'New device name', value: d.name, required: true, attrs: { maxlength: 64 } }] })
  await post(`/api/devices/${d.id}/rename`, { name: v.device_label.trim() })
  await reload()
})
const revokeDevice = guard(async (d: any) => {
  if (!(await confirmDialog('Revoke this device? It is disconnected and must sign in again.', { title: 'Revoke device', action: 'Revoke', danger: true }))) return
  await post(`/api/devices/${d.id}/revoke`)
  await reload()
})
/** The last connections of a device: the box asks for the code first and records who looked (D263). */
const showReports = guard(async (d: any) => {
  await ensureElevated()
  await openDialog(ReportsDialog, { data: await post(`/api/devices/${d.id}/reports`) }).catch(() => {})
})
const dropDevice = guard(async (d: any) => { if (await removeDevice(d, HELPERS)) await reload() })
</script>

<template>
  <div v-balance class="grid-cards">
    <div v-if="manage" class="card wide" data-section="add">
      <h2>Add a client</h2>
      <p class="muted">Creates a viewer account for a phone, tablet, PC or Mac app, with a generated password and a 6-digit pairing code / QR (valid 10 minutes).</p>
      <PageForm id="add-client" class="row mt-2" :submit="addClient">
        <div class="fld"><label class="small muted" for="ac-name">Client name</label><input id="ac-name" v-model="form.name" class="field" placeholder="e.g. living-room-tv" required data-check="client" aria-describedby="ac-user" autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false"><span id="ac-user" class="muted small empty:hidden" aria-live="polite">{{ userName ? `user name: ${userName}` : '' }}</span></div>
        <div class="fld"><label class="small muted" for="ac-note">Note (optional)</label><input id="ac-note" v-model="form.note" class="field" autocomplete="off"></div>
        <button class="btn btn-primary" type="submit">Add client</button>
      </PageForm>
    </div>
    <div class="card wide" data-section="users">
      <div class="row"><h2 class="!m-0">Users</h2><span class="flex-1" /><button v-if="manage" id="btn-add-user" class="btn btn-sm" type="button" @click="addUser">Add user…</button></div>
      <DataTable id="users-table" fold="wide" :heads="['Username', 'Access', '2FA', 'Note', 'Created', '']" :count="users.data.value?.length ?? 0" :state="users.state.value" :error="users.error.value" empty="No users yet. Use Add user to create one.">
        <tr v-for="u in userPages.rows" :key="u.id">
          <td>{{ u.username }} <span v-if="u.disabled" class="chip err">disabled</span></td>
          <td class="space-x-1"><span v-for="g in u.groups" :key="g" class="chip">{{ groupName(g) }}</span><span v-if="u.direct_perms?.length" class="muted small">+{{ u.direct_perms.length }} extra</span></td>
          <td><span v-if="u.totp_enabled" class="chip ok">TOTP</span><span v-else class="muted">–</span></td><td class="muted">{{ u.note }}</td><td>{{ fmtTime(u.created) }}</td>
          <td class="actions"><button v-if="devicesToo" class="btn btn-sm" type="button" @click="pair(u)">Pairing code</button><template v-if="manage"><button class="btn btn-sm" type="button" @click="resetPassword(u)">Reset password</button><button class="btn btn-sm" type="button" :disabled="!catalog.data.value" @click="editAccess(u)">Access…</button><button class="btn btn-sm" type="button" @click="setDisabled(u)">{{ u.disabled ? 'Enable' : 'Disable' }}</button><button class="btn btn-sm btn-danger" type="button" @click="deleteUser(u)">Delete</button></template></td>
        </tr>
      </DataTable>
      <PageBar id="users-pages" :p="userPages" />
    </div>
    <div class="card wide" data-section="groups">
      <div class="row"><h2 class="!m-0">Permission groups</h2><span class="flex-1" /><button v-if="manage" id="btn-add-group" class="btn btn-sm" type="button" :disabled="!catalog.data.value" @click="editGroup()">New group…</button></div>
      <p class="muted small">Give people a group (Viewer, Operator, Auditor, Administrator or your own) instead of ticking every permission. You cannot change the built-in groups.</p>
      <DataTable id="groups-table" fold="mid" :heads="['Group', 'Permissions', 'Users', '']" :count="groups.length" :state="catalog.state.value" :error="catalog.error.value" empty="No permission groups yet.">
        <tr v-for="g in groups" :key="g.id"><td><b>{{ g.name }}</b> <span v-if="g.builtin" class="muted small">built-in</span><div class="muted small">{{ g.description }}</div></td><td class="small">{{ g.perms.length === everyPerm ? 'all' : g.perms.join(', ') || '–' }}</td><td>{{ g.members || 0 }}</td><td class="actions"><template v-if="manage && !g.builtin"><button class="btn btn-sm" type="button" @click="editGroup(g)">Edit…</button><button class="btn btn-sm btn-danger" type="button" @click="removeGroup(g)">Delete</button></template></td></tr>
      </DataTable>
    </div>
    <div class="card wide" data-section="devices">
      <h2>Devices</h2>
      <p class="muted">Apps that signed in. Revoking a device disconnects it and invalidates its token.</p>
      <DataTable id="devices-table" fold="wide" :heads="['Device', 'Platform', 'User', 'Last seen', 'Last IP', '']" :count="devices.data.value?.length ?? 0" :state="devices.state.value" :error="devices.error.value" empty="No devices yet. Add a client and sign in from the app.">
        <tr v-for="d in devicePages.rows" :key="d.id"><td>{{ d.name }} <span v-if="d.revoked" class="chip err">revoked</span></td><td>{{ d.platform }}</td><td>{{ d.username }}</td><td>{{ fmtTime(d.last_seen) }}</td><td class="mono">{{ d.last_ip }}</td><td class="actions"><button v-if="d.reports" class="btn btn-sm device-reports" type="button" @click="showReports(d)">Diagnostics</button><template v-if="devicesToo"><button class="btn btn-sm" type="button" @click="renameDevice(d)">Rename</button><button v-if="!d.revoked" class="btn btn-sm btn-danger" type="button" @click="revokeDevice(d)">Revoke</button><button class="btn btn-sm" type="button" @click="dropDevice(d)">Remove</button></template></td></tr>
      </DataTable>
      <PageBar id="devices-pages" :p="devicePages" />
    </div>
  </div>
</template>
