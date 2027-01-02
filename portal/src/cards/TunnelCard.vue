<script setup lang="ts">
import { computed, reactive, shallowRef, watch } from 'vue'
import HintText from '@/components/HintText.vue'
import PageForm from '@/components/PageForm.vue'
import { ensureElevated } from '@/lib/actions'
import { BACKGROUND, api, post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { PLAIN } from '@/lib/field'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { followTask } from '@/lib/notices'
import { pageSwitch, tunnelForm, tunnelState } from '@/lib/pure.js'
import { can } from '@/lib/session'

const manage = can('security.manage')
/** The tunnel, and the switch of the admin page over the internet (D185). While another page turns the tunnel on, it looks again. */
const tunnel = useLoad(async (poll) => {
  const r = await api('/api/tunnel', poll ? BACKGROUND : {})
  return { ...r, page: r.enabled && manage ? await api('/api/admin-page', poll ? BACKGROUND : {}) : null }
}, { perm: 'settings.view|security.manage', every: (r: any) => (r.task && !r.enabled ? 5000 : null) })
const r = tunnel.data
const state = computed(() => (r.value ? tunnelState(r.value) : { cls: '', text: tunnel.state.value === 'failed' ? tunnel.error.value : 'checking', off: false }))
const look = computed(() => tunnelForm(r.value))
const page = computed(() => pageSwitch(r.value?.page, r.value?.enabled, manage))
const foreign = computed<string[]>(() => (r.value?.enabled ? r.value.helper?.foreign_routes ?? [] : []))
const log = computed(() => (r.value?.enabled ? (r.value.helper?.log ?? []).join('\n') : ''))
const form = reactive({ host: '', token: '' })
watch(r, (v, old) => { if (v?.host && (!old || v.enabled)) form.host = v.host })
const step = shallowRef('')
async function turnOn() {
  await ensureElevated()
  const replacing = !!r.value?.enabled
  const started = await post('/api/tunnel', { enabled: true, host: form.host.trim(), token: form.token.trim() })
  form.token = ''
  // The download of cloudflared can take minutes. The button and the bell follow the task.
  toast(`${replacing ? 'Replacing the token' : 'Turning remote access on'}. The bell shows each step.`)
  try {
    const n = await followTask(started.task, replacing ? 'Replacing' : 'Turning on', (t) => { step.value = t })
    const ok = n.state === 'ok'
    toast(`${ok ? 'Remote access' : replacing ? 'The token could not be replaced' : 'Remote access could not be turned on'}: ${n.result}`, !ok)
  } finally { step.value = '' }
  await tunnel.load()
}
const turnOff = guard(async () => {
  if (!(await confirmDialog("Turn remote access off? The apps can then reach this device only on the local network, and the tunnel's token is deleted from it.", { title: 'Turn off remote access', action: 'Turn off', danger: true }))) return
  await ensureElevated()
  await post('/api/tunnel', { enabled: false })
  toast('Remote access is off')
  await tunnel.load()
})
const update = guard(async () => {
  await ensureElevated()
  toast((await post('/api/tunnel/update', {})).message || 'Done')
  await tunnel.load()
})
const setPage = guard(async () => {
  const on = !r.value!.page!.remote
  if (!(await (on
    ? confirmDialog('Administrators can then open the full admin page from the internet with their signed-in TapKVM apps, also the terminal and the files. The app asks for the authenticator code, or for the password of an account without an authenticator. Use an authenticator on each administrator account.', { title: 'Admin page over the internet', action: 'Turn on', danger: true })
    : confirmDialog('Each admin page that is open over the internet closes now.', { title: 'Admin page over the internet', action: 'Turn off' })))) return
  await ensureElevated()
  await post('/api/admin-page', { on })
  toast(`The admin page over the internet is ${on ? 'on' : 'off'}`)
  await tunnel.load()
})
defineExpose({ load: tunnel.load })
</script>

<template>
  <div v-if="tunnel.state.value !== 'denied'" id="rt-card" class="card wide" data-section="remote-access">
    <div class="row"><h2 class="!m-0">Remote access</h2><span class="flex-1" /><span id="rt-state" class="small"><span class="chip" :class="state.cls">{{ state.text }}</span> <span v-if="state.cls === 'ok'" class="muted">cloudflared {{ r?.helper?.version }}</span></span></div>
    <HintText>The TapKVM apps can reach this device from the internet through your Cloudflare tunnel, encrypted end to end.<template #more>Cloudflare carries only data it cannot read: the apps' encryption ends on this device. This admin page stays on the local network. To open it from the internet too, use the switch below. cloudflared can reach nothing on your network. TapKVM warns you about each route that is not its own. Each device needs its own tunnel and token. How to set them up: REMOTE-ACCESS.md in the documentation.</template></HintText>
    <PageForm v-if="manage && look.show" id="rt-form" class="row mt-3" :submit="turnOn">
      <input id="rt-host" v-model="form.host" class="field flex-1 min-w-40 font-mono" name="host" required placeholder="Hostname, e.g. kvm.example.com" aria-label="The tunnel's hostname" maxlength="253" v-bind="PLAIN">
      <input id="rt-token" v-model="form.token" class="field flex-1 min-w-40 font-mono" name="token" type="password" required :placeholder="look.token" aria-label="The tunnel's token" maxlength="4096" autocomplete="one-time-code">
      <button id="rt-on" class="btn btn-primary" type="submit" :disabled="!!step">{{ step || look.button }}</button>
    </PageForm>
    <div class="row mt-3"><template v-if="manage"><button v-if="state.off" id="rt-off" class="btn" type="button" @click="turnOff">Turn remote access off</button><button v-if="r?.enabled" id="rt-update" class="btn" type="button" @click="update">Update cloudflared now</button></template><span v-if="r?.enabled" id="rt-hint" class="muted small">The apps use {{ r.host }} when they cannot reach this device on the local network.</span></div>
    <p v-if="foreign.length" id="rt-foreign" class="small mt-3">Cloudflare gave this tunnel a route that is not from TapKVM: <span class="mono">{{ foreign.join(', ') }}</span>. This device blocks it. Look at the routes of the tunnel in your Cloudflare account. If you did not add it, change the password of that account and make a new token.</p>
    <pre v-if="log" id="rt-log" class="upd-log">{{ log }}</pre>
    <div v-if="page.show" id="rt-page" class="mt-3"><h3>Admin page over the internet</h3><p class="muted small mt-1">{{ page.text }}</p><div v-if="page.button" class="row mt-2"><button id="rt-page-set" class="btn" type="button" @click="setPage">{{ page.button }}</button></div></div>
  </div>
</template>
