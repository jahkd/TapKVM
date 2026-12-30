<script setup lang="ts">
import { onScopeDispose, reactive, watch } from 'vue'
import DataTable from '@/components/DataTable.vue'
import HaLoginDialog from '@/components/HaLoginDialog.vue'
import HintText from '@/components/HintText.vue'
import PageForm from '@/components/PageForm.vue'
import SavedPassword from '@/components/SavedPassword.vue'
import { BACKGROUND, api, post } from '@/lib/api'
import { openDialog } from '@/lib/ask'
import { ask } from '@/lib/ask-fields'
import { confirmDialog, toast } from '@/lib/dialogs'
import { NUMBER, PLAIN } from '@/lib/field'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { portClash } from '@/lib/ports'
import { POLL_EVERY_MS, haPollNeeded } from '@/lib/pure.js'
import { can } from '@/lib/session'

const manage = can('security.manage')
let since = Date.now()
let fill = true
const ha = useLoad((poll) => { if (!poll) { since = Date.now(); fill = true } return api('/api/ha', poll ? BACKGROUND : {}) }, { perm: 'settings.view', every: (r: any) => (haPollNeeded(r, Date.now() - since) ? POLL_EVERY_MS : null) })
const r = ha.data
const camera = reactive({ rtsp_enabled: false, rtsp_port: '' as number | '', rtsp_allow_public: false })
const mqtt = reactive({ mqtt_enabled: false, mqtt_host: '', mqtt_port: '' as number | '', mqtt_user: '', mqtt_prefix: '', allow_control: false })
const secret = reactive({ password: '', clear: false })
watch(r, (v) => {
  if (!fill) return
  fill = false
  for (const form of [camera, mqtt] as Record<string, unknown>[]) for (const k of Object.keys(form)) if (v[k] !== undefined) form[k] = v[k]
  Object.assign(secret, { password: '', clear: false })
})
let timer = 0
onScopeDispose(() => clearTimeout(timer))
const loadSoon = (ms: number) => { clearTimeout(timer); timer = window.setTimeout(() => { void ha.load() }, ms) }
// The API takes the ports as text, as the fields of a form send them.
async function saveCamera(form: HTMLFormElement) {
  if (camera.rtsp_enabled && await portClash(form, 'rtsp_port', 'camera', Number(camera.rtsp_port))) return
  await post('/api/ha', { ...camera, rtsp_port: String(camera.rtsp_port) })
  toast('Camera settings saved')
  loadSoon(800)
}
async function saveMqtt() {
  await post('/api/ha', { ...mqtt, mqtt_port: String(mqtt.mqtt_port), ...(secret.password ? { mqtt_password: secret.password } : {}), ...(secret.clear ? { clear_mqtt_password: true } : {}) })
  toast('Status card settings saved')
  loadSoon(1500)
}
const add = guard(async () => {
  const v = await ask({ title: 'Add a Home Assistant login', text: 'A stream-only login. You see its password only once.', action: 'Create', fields: [{ name: 'login_label', label: 'Name', value: 'Home Assistant', required: true, attrs: { maxlength: 64 } }] })
  const login = await post('/api/ha/logins', { label: v.login_label.trim() })
  void ha.load()
  await openDialog(HaLoginDialog, { login }).catch(() => {})
})
const revoke = guard(async (l: any) => {
  if (!(await confirmDialog(`Revoke "${l.label}"? Home Assistant loses the camera until you add a new login.`, { title: 'Revoke Home Assistant login', action: 'Revoke', danger: true }))) return
  const x = await api(`/api/ha/logins/${l.id}`, { method: 'DELETE' })
  toast(x.streams_ended ? 'Revoked. Its stream was ended.' : 'Revoked')
  await ha.load()
})
</script>

<template>
  <div id="ha-card" class="card" data-section="home-assistant">
    <div class="row"><h2 class="!m-0">Home Assistant</h2><span class="flex-1" /><span v-if="r" id="ha-status" class="small space-x-1"><span v-if="r.rtsp_enabled" class="chip" :class="r.rtsp_status.listening ? 'ok' : 'err'">{{ r.rtsp_status.listening ? `camera on :${r.rtsp_status.listening}` : `camera: ${r.rtsp_status.error || 'starting'}` }}</span><span v-if="r.mqtt_enabled" class="chip" :class="r.mqtt_status.connected ? 'ok' : 'err'">{{ r.mqtt_status.connected ? 'MQTT connected' : `MQTT: ${r.mqtt_status.error || 'connecting'}` }}</span><span v-if="!r.rtsp_enabled && !r.mqtt_enabled" class="muted">off</span></span></div>
    <HintText>Show the HDMI picture as a camera in Home Assistant (RTSP) and add a TapKVM status card (MQTT).<template #more>Both are off until you turn them on. Home Assistant shows its cameras to <b>every</b> Home Assistant account in your house.</template></HintText>
    <h3>Camera (RTSP)</h3>
    <PageForm id="ha-rtsp-form" class="grid gap-x-4 @md:grid-cols-2" :submit="saveCamera">
      <label class="check"><input v-model="camera.rtsp_enabled" type="checkbox" name="rtsp_enabled"> Offer the camera stream</label>
      <div><label for="ha-rtsp_port" class="label">Port</label><input id="ha-rtsp_port" v-model="camera.rtsp_port" class="field w-full" name="rtsp_port" min="1024" max="65535" data-setting="ha.rtsp_port" v-bind="NUMBER"></div>
      <label class="check @md:col-span-2"><input v-model="camera.rtsp_allow_public" type="checkbox" name="rtsp_allow_public"> <span>Also allow public internet addresses <span class="muted small">(off: home network and VPN only, recommended)</span></span></label>
      <div class="@md:col-span-2"><label for="ha-url" class="label">Stream address</label><input id="ha-url" class="field w-full font-mono" readonly autocomplete="off" :value="r?.rtsp_url"></div>
      <div v-if="manage" class="row mt-2 @md:col-span-2"><button id="ha-rtsp-save" class="btn btn-primary" type="submit" :disabled="!r">Save</button></div>
    </PageForm>
    <div class="row mt-3"><h3 class="!m-0">Home Assistant logins</h3><span class="flex-1" /><button v-if="manage" id="ha-add" class="btn btn-sm" type="button" @click="add">Add Home Assistant login</button></div>
    <p class="muted small">Stream-only: a login can watch the camera and nothing else (no admin page, no settings). Revoking ends its stream at once.</p>
    <DataTable id="ha-logins" fold="wide" :heads="['Name', 'Login', 'Created', 'Last used', 'From', '']" :count="r?.logins.length ?? 0" :state="ha.state.value" :error="ha.error.value" empty="No Home Assistant logins yet.">
      <tr v-for="l in r?.logins" :key="l.id"><td>{{ l.label }} <span v-if="l.streaming" class="chip ok">watching</span></td><td class="font-mono">{{ l.username }}</td><td>{{ fmtTime(l.created) }}</td><td>{{ fmtTime(l.last_used) }}</td><td class="font-mono">{{ l.last_ip }}</td><td class="actions"><button v-if="manage" class="btn btn-sm btn-danger" type="button" @click="revoke(l)">Revoke</button></td></tr>
    </DataTable>
    <h3>Status card (MQTT)</h3>
    <PageForm id="ha-mqtt-form" class="grid gap-x-4 @md:grid-cols-2" :submit="saveMqtt">
      <label class="check @md:col-span-2"><input v-model="mqtt.mqtt_enabled" type="checkbox" name="mqtt_enabled"> Send status to Home Assistant</label>
      <div><label for="ha-mqtt_host" class="label">MQTT broker (Home Assistant's Mosquitto add-on)</label><input id="ha-mqtt_host" v-model="mqtt.mqtt_host" class="field w-full" name="mqtt_host" placeholder="homeassistant.local" v-bind="PLAIN"></div>
      <div><label for="ha-mqtt_port" class="label">Port</label><input id="ha-mqtt_port" v-model="mqtt.mqtt_port" class="field w-full" name="mqtt_port" min="1" max="65535" data-setting="ha.mqtt_port" v-bind="NUMBER"></div>
      <div><label for="ha-mqtt_login" class="label">MQTT user</label><input id="ha-mqtt_login" v-model="mqtt.mqtt_user" class="field w-full" name="mqtt_login" v-bind="PLAIN"></div>
      <SavedPassword id="ha-mqtt_password" v-model="secret.password" v-model:clear="secret.clear" name="mqtt_password" label="MQTT password" :saved="!!r?.mqtt_password_set" />
      <div><label for="ha-mqtt_prefix" class="label">Discovery prefix</label><input id="ha-mqtt_prefix" v-model="mqtt.mqtt_prefix" class="field w-full" name="mqtt_prefix" placeholder="homeassistant" v-bind="PLAIN"></div>
      <label class="check @md:col-span-2"><input v-model="mqtt.allow_control" type="checkbox" name="allow_control"> <span>Allow control from Home Assistant <span class="muted small">(recording, HDMI rescan, wake and power button, logged in the audit trail)</span></span></label>
      <div v-if="manage" class="row mt-2 @md:col-span-2"><button id="ha-mqtt-save" class="btn btn-primary" type="submit" :disabled="!r">Save</button></div>
    </PageForm>
  </div>
</template>
