<script setup lang="ts">
import { computed, onScopeDispose, reactive, shallowRef, useTemplateRef, watch } from 'vue'
import PicoFirmwareCard from '@/cards/PicoFirmwareCard.vue'
import HintText from '@/components/HintText.vue'
import KeyValues from '@/components/KeyValues.vue'
import PageForm from '@/components/PageForm.vue'
import { RISK, download, ensureElevated, withRisk } from '@/lib/actions'
import { api, post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { upload } from '@/lib/files'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { showInfo } from '@/lib/info'
import { useLoad } from '@/lib/load'
import { fmtBytes, ghButtons, packageRecord, riskRetry } from '@/lib/pure.js'
import { can } from '@/lib/session'
import { refreshStatus, status } from '@/lib/status'

const manage = can('system.manage')
const security = can('security.manage')
type Rows = [string, unknown][]

// ---- TLS certificate
const server = computed<any>(() => status.value?.server ?? {})
const tls = reactive({ cert_pem: '', key_pem: '' })
async function installCertificate() {
  const r = await post('/api/system/tls', { ...tls })
  Object.assign(tls, { cert_pem: '', key_pem: '' })
  void showInfo({ title: 'Certificate installed', text: 'New fingerprint:', secret: r.fingerprint, after: `${r.restarting ? 'The server restarts now. Reload this page in a few seconds.' : 'Restart the service to use it.'} Apps must trust the server again.` })
}
const selfSigned = guard(async () => {
  if (!(await confirmDialog('TapKVM removes your certificate and restarts with its own. Each app must then trust this device again.', { title: 'Back to the self-signed certificate', action: 'Remove certificate', danger: true }))) return
  const r = await post('/api/system/tls/self-signed')
  await showInfo({ title: 'Back to the self-signed certificate', secret: r.fingerprint, after: r.restarting ? 'Restarting…' : 'Restart the service to use it.' })
})

// ---- Monitoring
const builds = useLoad(() => api('/api/client/builds'), { perm: 'settings.view' })
const newToken = guard(async () => {
  const r = await post('/api/metrics/token')
  void refreshStatus()
  await showInfo({ title: 'Metrics token', text: 'Shown once. Use it as "Authorization: Bearer …" for /metrics. A new token replaces the old one.', secret: r.token })
})
const dropToken = guard(async () => { await post('/api/metrics/token', { disable: true }); toast('Metrics token disabled'); await refreshStatus() })

// ---- Update
const STATE: Record<string, string> = {
  'applying': 'installing…', 'rolling-back': 'going back…', 'done': 'installed', 'failed-rolled-back': 'failed: the previous version is back', 'rolled-back': 'went back to the previous version',
  'rollback-failed': 'failed: going back did not work, see the log', 'interrupted': 'stopped before its end',
}
const update = useLoad(() => api('/api/update'), { perm: 'settings.view|system.manage' })
const u = update.data
const gh = computed<any>(() => u.value?.github ?? {})
const release = (x: any) => (x ? `${x.name} (TapKVM ${x.version || '?'}${x.commit ? `, ${x.commit}` : ''})` : 'none')
const change = (i: any) => `${i.version}${i.from ? ` from ${i.from}` : ''}, ${i.how} (${fmtTime(i.at)})`
const installs = computed<any[]>(() => u.value?.installs ?? [])
const rows = computed<Rows>(() => {
  const r = u.value
  if (!r) return []
  const st = r.state
  return [
    ['Running version', r.running_version],
    ['Installed by', ({ deb: 'a .deb package', rpm: 'an .rpm package', installer: 'the TapKVM installer' } as any)[r.channel] || '–'],
    ['Package record', r.package ? packageRecord(r.package, r.running_version) : null],
    ['Installed release', release(r.current)], ['Previous release', release(r.previous)],
    ['Last update', st ? `${STATE[st.status] || st.status}${st.message ? `: ${st.message}` : ''} (${fmtTime(st.started)})` : 'none from this page'],
    ['Last version change', installs.value[0] ? change(installs.value[0]) : 'none recorded yet'],
    ['Signing keys trusted', (r.keys ?? []).join(', ') || 'none: updates cannot be installed'],
  ]
})
const log = computed(() => [(u.value?.log ?? []).join('\n'), installs.value.length ? `Version changes on this device:\n${installs.value.map((i) => `  ${change(i)}`).join('\n')}` : ''].filter(Boolean).join('\n\n') || 'No update has run on this device yet.')
const ghRows = computed<Rows>(() => {
  const g = gh.value, l = g.last
  if (!u.value) return []
  if (!g.repo) return [['GitHub', g.setting === 'off' ? 'off' : 'off: no repository set']]
  return [
    ['Repository', g.setting ? g.repo : `${g.repo} (built in)`],
    ['Newest release', l?.latest ? `${l.latest}${l.newer ? ' (newer)' : ' (installed or older)'}` : 'not checked yet'],
    ['Package for this device', l ? (l.package ? `${l.package.name} (${fmtBytes(l.package.size)})` : 'none in that release') : '–'],
    ['Last checked', l?.checked ? fmtTime(l.checked) : 'never'],
  ]
})
const buttons = computed(() => ghButtons(gh.value.last, u.value?.busy))
const source = reactive({ repo: '', auto: false })
const edited = shallowRef(false)
watch(gh, (g) => { if (!edited.value) Object.assign(source, { repo: g.setting ?? '', auto: !!g.auto }) })

let following = false
let gone = false
onScopeDispose(() => { gone = true })
/** TapKVM restarts during an update, so the page loses the box for a time. It asks until the job says how it ended. */
async function follow() {
  if (following) return
  following = true
  const until = Date.now() + 600_000
  try {
    while (Date.now() < until && !gone) {
      await new Promise((r) => setTimeout(r, 4000))
      let r: any
      try { r = await api('/api/update') } catch { continue }
      if (gone) return
      update.show(r)
      if (r.busy) continue
      const s = r.state?.status
      toast(`Update: ${STATE[s] || s}`, !['done', 'rolled-back'].includes(s))
      return
    }
  } finally { following = false }
}
const started = (r: any, what = 'Installing') => { toast(`Package checked. ${what} ${r?.release || ''}`); void follow() }
const RESTARTS = 'TapKVM restarts during the update, and viewers connect again by themselves. If the new version does not answer within two minutes, the previous one comes back.'
const input = useTemplateRef<HTMLInputElement>('input')
const progress = shallowRef<number | null>(null)
const install = guard(async () => {
  const f = input.value?.files?.[0]
  if (!f) throw new Error('Choose a .tapkvmpkg update package first')
  if (!/\.tapkvmpkg$/i.test(f.name)) throw new Error('That is not an update package (.tapkvmpkg)')
  if (!(await confirmDialog(`Install "${f.name}" (${fmtBytes(f.size)})? ${RESTARTS}`, { title: 'Update TapKVM', action: 'Check and install' }))) return
  await ensureElevated() // before the bytes go out
  try {
    started(await riskRetry((extra: any) => {
      progress.value = 0
      return upload(`/api/update${extra.risk_ack ? `?risk_ack=${encodeURIComponent(extra.risk_ack)}` : ''}`, f, (p) => { progress.value = p })
    }, RISK))
    input.value!.value = ''
  } finally { progress.value = null }
})
const fetching = shallowRef(false)
async function fromGitHub(body: { reinstall?: true }) {
  await ensureElevated()
  toast('Downloading and checking the package…')
  // The download takes minutes on a small board.
  fetching.value = true
  try { started(await withRisk('/api/update/github', body), body.reinstall ? 'Reinstalling' : 'Installing') } finally { fetching.value = false }
}
const ghInstall = guard(async () => {
  if (await confirmDialog(`Download and install TapKVM ${gh.value.last?.latest ?? ''} from GitHub? ${RESTARTS}`, { title: 'Update TapKVM', action: 'Download and install' })) await fromGitHub({})
})
const ghReinstall = guard(async () => {
  if (await confirmDialog(`Download TapKVM ${gh.value.last?.latest ?? ''} from GitHub and install it again? This replaces the program files with the release's own and keeps your settings. TapKVM restarts, and viewers connect again by themselves. If it does not answer within two minutes, the copy running now comes back.`, { title: 'Reinstall TapKVM', action: 'Download and reinstall' })) await fromGitHub({ reinstall: true })
})
const ghCheck = guard(async () => {
  toast('Asking GitHub…')
  const o = await api('/api/update/github')
  toast(o.newer ? `TapKVM ${o.latest} is available` : `Up to date (newest release ${o.latest || '?'})`)
  await update.load()
})
async function saveSource() {
  await ensureElevated()
  await post('/api/update/github/settings', { repo: source.repo.trim(), auto: source.auto })
  edited.value = false
  toast('Update source saved')
  await update.load()
}
const goBack = guard(async () => {
  if (!(await confirmDialog('Go back to the previous version? The database goes back to how it was when TapKVM left that version: users, settings and logs changed since then are lost.', { title: 'Go back to the previous version', action: 'Go back', danger: true, check: true }))) return
  await post('/api/update/rollback')
  toast('Going back. TapKVM restarts in a moment.')
  void follow()
})

// ---- Diagnostics and power
const diagnostics = guard(async () => { await ensureElevated(); download('/api/system/diagnostics') })
const restart = guard(async () => {
  if (!(await confirmDialog('Restart the TapKVM service? Viewers reconnect automatically.', { title: 'Restart TapKVM', action: 'Restart' }))) return
  await withRisk('/api/system/restart', {})
  toast('Restarting…')
})
const reboot = guard(async () => {
  if (!(await confirmDialog('Reboot the device now?', { title: 'Reboot the device', action: 'Reboot', danger: true, check: true }))) return
  await withRisk('/api/system/reboot', {})
  toast('Rebooting…')
})
</script>

<template>
  <div v-balance class="grid-forms">
    <div class="card" data-section="certificate">
      <h2>TLS certificate</h2>
      <KeyValues id="tls-kv" :rows="[['Certificate', server.custom_tls ? 'custom (uploaded)' : 'self-signed'], ['Fingerprint', server.fingerprint]]" />
      <p class="muted small mt-1">Optional: use a certificate from your own CA or <code>tailscale cert</code>. Apps that pinned the old fingerprint must trust the server again afterwards.</p>
      <PageForm v-if="security" id="tls-form" :submit="installCertificate">
        <label class="label" for="tls-cert">Certificate chain (PEM)</label><textarea id="tls-cert" v-model="tls.cert_pem" class="field w-full font-mono text-xs" name="cert" rows="3" placeholder="-----BEGIN CERTIFICATE-----" autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false" />
        <label class="label" for="tls-key">Private key (PEM)</label><textarea id="tls-key" v-model="tls.key_pem" class="field w-full font-mono text-xs" name="key" rows="3" placeholder="-----BEGIN PRIVATE KEY-----" autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false" />
        <div class="row mt-2"><button class="btn btn-danger" type="submit">Install &amp; restart</button><button v-if="server.custom_tls" id="tls-revert" class="btn" type="button" @click="selfSigned">Back to self-signed</button></div>
      </PageForm>
    </div>
    <div class="card" data-section="monitoring">
      <h2>Monitoring &amp; client updates</h2>
      <KeyValues id="mon-kv" :rows="[['Metrics token', status?.metrics_token ? 'set' : 'none (admin session only)']]" />
      <div v-if="security" class="row mt-2"><button id="mon-token" class="btn" type="button" @click="newToken">New metrics token…</button><button id="mon-off" class="btn" type="button" @click="dropToken">Disable token</button></div>
      <p class="muted small mt-1">Prometheus: <code>GET /metrics</code> with <code>Authorization: Bearer &lt;token&gt;</code>.</p>
      <h3>Published client builds</h3>
      <div id="cb-list" class="small">
        <div v-for="b in builds.data.value?.builds" :key="b.platform"><span class="font-mono">{{ b.platform }}</span> · v{{ b.version }} · {{ fmtBytes(b.size) }}</div>
        <span v-if="!builds.data.value?.builds?.length" class="muted">{{ builds.state.value === 'loading' ? 'Loading…' : builds.state.value === 'failed' ? `Could not load this list: ${builds.error.value}` : 'No app downloads published.' }}</span>
      </div>
      <HintText>Clients offer them in Help → Check for a newer version.<template #more>Publish builds by uploading them in Files to <code>{{ builds.data.value?.dir }}/&lt;platform&gt;/tapkvm-client</code> (e.g. <code>linux-x86_64</code>, <code>linux-aarch64</code>, <code>windows-x86_64</code>, <code>macos-aarch64</code>) with an optional <code>VERSION</code> file.</template></HintText>
    </div>
    <div id="upd-card" class="card" data-section="update">
      <h2>Update TapKVM</h2>
      <HintText>Upload a signed update package (<code>.tapkvmpkg</code>) for this device.<template #more>It is checked first (signature, every file, CPU type), then installed with its own installer. If TapKVM does not answer within two minutes, the previous version and its database come back by themselves.</template></HintText>
      <KeyValues id="upd-kv" class="mt-2" :rows="rows" />
      <div v-if="manage" class="row mt-2"><input id="upd-file" ref="input" type="file" accept=".tapkvmpkg" class="text-sm" aria-label="Update package (.tapkvmpkg)"><button id="upd-go" class="btn btn-primary" type="button" :disabled="u?.busy || progress !== null" @click="install">Check and install</button></div>
      <progress v-if="progress !== null" class="mt-2 w-full" max="100" :value="progress" aria-label="Upload progress" />
      <div v-if="manage && u?.previous && !u.busy" class="row mt-2"><button id="upd-back" class="btn btn-sm btn-danger" type="button" @click="goBack">Go back to the previous version…</button></div>
      <h3 class="mt-3">From GitHub releases</h3>
      <HintText>Look for a newer release in the project's GitHub repository and install its package for this device.<template #more>The checks are those of an upload. The job "Look for updates on GitHub" checks on its schedule, daily by default. It installs only between 03:00 and 05:00, while nobody controls, records or watches. After an update of a .deb or .rpm install, the package manager gets the new version too. Leave the repository empty for the one of this build, or type <code>off</code>.</template></HintText>
      <PageForm id="upd-gh-form" class="row mt-2" :submit="saveSource" @input="edited = true">
        <div class="fld"><label class="small muted" for="upd-gh-repo">Repository</label><input id="upd-gh-repo" v-model="source.repo" class="field" name="repo" :placeholder="gh.built_in ? `${gh.built_in} (built in)` : 'owner/name'" :disabled="!u" autocomplete="off" spellcheck="false" pattern="off|(?!\.\.?/)[A-Za-z0-9._\-]{1,100}/(?!\.\.?$)[A-Za-z0-9._\-]{1,100}" data-rule="owner/name (letters, digits, . _ -), or off" autocapitalize="none" autocorrect="off"></div>
        <label class="check"><input id="upd-gh-auto" v-model="source.auto" type="checkbox" :disabled="!u"> install by itself at night</label>
        <button v-if="manage" id="upd-gh-save" class="btn" type="submit" :disabled="!u">Save</button>
      </PageForm>
      <KeyValues id="upd-gh-kv" class="mt-2" :rows="ghRows" />
      <div class="row mt-2">
        <button id="upd-gh-check" class="btn" type="button" :disabled="fetching" @click="ghCheck">Check now</button>
        <template v-if="manage"><button v-if="buttons.install" id="upd-gh-go" class="btn btn-primary" type="button" :disabled="fetching" @click="ghInstall">Download and install</button><button v-if="buttons.reinstall" id="upd-gh-re" class="btn" type="button" :disabled="fetching" @click="ghReinstall">Reinstall this version</button></template>
      </div>
      <details class="mt-3"><summary class="small">Installer log of the last update</summary><div id="upd-log" class="upd-log">{{ log }}</div></details>
    </div>
    <PicoFirmwareCard :github="gh" @looked="update.load()" />
    <div class="card" data-section="power">
      <h2>Diagnostics &amp; power</h2>
      <div class="row"><button id="diag-download" class="btn" type="button" @click="diagnostics">Download diagnostics</button></div>
      <div v-if="manage" class="row mt-3"><button id="s-restart" class="btn" type="button" @click="restart">Restart service</button><button id="s-reboot" class="btn btn-danger" type="button" @click="reboot">Reboot device</button></div>
    </div>
  </div>
</template>
