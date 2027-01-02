<script setup lang="ts">
import { computed, onMounted, reactive, shallowRef, watch } from 'vue'
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import HintText from '@/components/HintText.vue'
import PageForm from '@/components/PageForm.vue'
import ToolButton from '@/components/ToolButton.vue'
import { BACKGROUND, api, post } from '@/lib/api'
import { ask } from '@/lib/ask-fields'
import { confirmDialog, toast } from '@/lib/dialogs'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { runJob } from '@/lib/jobs'
import { useLoad } from '@/lib/load'
import { usePaging } from '@/lib/paging'
import { PKG_RE } from '@/lib/pure.js'
import { can } from '@/lib/session'
import { openTerminal } from '@/lib/terminal'
import { notInstalled, tool, useTools, toolsError } from '@/lib/tools'

// ---- Web terminal
const packages = useLoad(() => api('/api/system/packages'), { perm: 'settings.view' })
const terminal = useLoad(() => api('/api/terminal'), { perm: 'settings.view' })
const t = terminal.data
const form = reactive({ enabled: false, users: [] as string[] })
const openAs = shallowRef('')
const active = computed<string[]>(() => t.value?.users ?? [])
// A saved account stays in the list also when it no longer qualifies, so a person can clear it.
const accounts = computed<string[]>(() => [...new Set<string>([...(t.value?.accounts ?? []), ...active.value])])
const allowed = computed(() => !!t.value?.policy?.allowed)
const policy = computed(() => {
  const users = t.value?.policy?.users ?? []
  if (!t.value) return ''
  if (!allowed.value) return 'Not allowed on this device: root decides. To allow it, run on the device: sudo tapkvm-server admin terminal allow (add --user NAME to allow only that account, which cannot be root).'
  return users.length ? `Allowed by root as: ${users.join(', ')}.` : 'Allowed by root as any normal login account (not root).'
})
watch(t, (v) => {
  if (!v) return
  Object.assign(form, { enabled: v.enabled, users: [...(v.users ?? [])] })
  if (!active.value.includes(openAs.value)) openAs.value = active.value[0] ?? ''
})
async function saveTerminal() {
  if (form.enabled && !form.users.length) throw new Error('Tick at least one Linux account.')
  if (form.enabled && !(await confirmDialog(`Turn on the web terminal as ${form.users.join(', ')}? Anyone with the terminal permission can then run commands on the device from this page.`, { title: 'Turn on the web terminal', action: 'Turn on', danger: true }))) return
  await post('/api/terminal', { enabled: form.enabled, users: form.users })
  toast('Web terminal settings saved')
  await terminal.load()
  await packages.load()
}
const open = guard(() => openTerminal('terminal', { as: active.value.length > 1 ? openAs.value : '' }))
const pam = computed(() => tool('libpam-tmpdir'))
const pamText = computed(() => (pam.value.installed ? (pam.value.active ? 'private /tmp: on' : 'installed, not active') : notInstalled() === 'installing…' ? 'installing…' : 'private /tmp: off'))

// ---- Packages
const pk = packages.data
const checking = shallowRef(false)
const updates = computed<any[]>(() => pk.value?.updates ?? [])
const updatePages = usePaging(() => updates.value, { size: 100 })
const packageChip = computed<[string, string]>(() => {
  const r = pk.value
  if (!r) return ['…', '']
  if (r.running || checking.value) return ['checking…', '']
  if (!r.pm) return ['no package manager', r.checked ? 'ok' : '']
  if (!r.checked) return ['not checked yet', '']
  const n = updates.value.length
  return [`${r.pm}: ${n} update${n === 1 ? '' : 's'}`, n ? 'warn' : 'ok']
})
const canInstall = computed(() => !!(pk.value?.terminal && pk.value?.upgrade_cmd))
const checkPackages = guard(async () => {
  checking.value = true
  try {
    const j = await runJob('packages')
    if (!j.ok) throw new Error(j.result || 'the check failed')
  } finally { checking.value = false }
  await packages.load()
})
const upgrade = guard(() => openTerminal('terminal', { run: pk.value.upgrade_cmd }))
const names = (v: string) => v.trim().split(/\s+/)
const install = guard(async () => {
  const v = await ask({
    title: 'Install packages', text: 'Names separated by spaces, e.g. htop tmux.', action: 'Open terminal',
    fields: [{ name: 'package_names', label: 'Package names', required: true, mono: true }],
    check: (x) => { const bad = names(x.package_names).find((n) => !PKG_RE.test(n)); return bad ? { name: 'package_names', message: `"${bad}" is not a package name` } : null },
  })
  await openTerminal('terminal', { run: `${pk.value.install_cmd} ${names(v.package_names).join(' ')}` })
})

// ---- Critical bugs in the updates (apt-listbugs)
const bugsTool = computed(() => tool('apt-listbugs'))
const bugs = useLoad((poll) => api('/api/listbugs', poll ? BACKGROUND : {}), { perm: 'settings.view', now: false, every: (r: any) => (r.running ? 5000 : null) })
const bugList = computed<any[]>(() => bugs.data.value?.last?.bugs ?? [])
const bugPages = usePaging(() => bugList.value)
const bugChip = computed<[string, string]>(() => {
  const r = bugs.data.value
  if (!bugsTool.value.installed) return [notInstalled(), 'warn']
  if (!r) return ['…', '']
  if (r.running) return ['checking…', '']
  if (!r.last) return ['not checked yet', '']
  const n = bugList.value.length
  return n ? [`${n} bug${n === 1 ? '' : 's'}`, 'err'] : ['none reported', 'ok']
})
const loadBugs = async () => { if (bugsTool.value.installed) await bugs.load() }
const loadToolsHere = useTools(loadBugs)
onMounted(guard(loadToolsHere))
const checkBugs = guard(async () => { await post('/api/listbugs'); await bugs.load() })

// ---- Kernel modules
const modules = useLoad(() => api('/api/system/modules'), { perm: 'settings.view' })
const filter = shallowRef('')
const loaded = computed<any[]>(() => modules.data.value?.loaded ?? [])
const atBoot = computed(() => new Set<string>(modules.data.value?.boot ?? []))
const shownModules = computed(() => loaded.value.filter((m) => m.name.includes(filter.value.trim())))
const modulePages = usePaging(() => shownModules.value, { key: () => filter.value })
const unload = guard(async (name: string) => {
  const v = await ask({ title: `Unload ${name}?`, text: 'Whatever uses this module stops working until the module is loaded again.', action: 'Unload', fields: [{ name: 'persist', label: 'Also do not load it at boot (only if it was added here)', kind: 'check' }] })
  await post('/api/system/modules', { name, load: false, persist: v.persist })
  toast(`${name} unloaded`)
  await modules.load()
})
const loadModule = guard(async () => {
  const v = await ask({
    title: 'Load a kernel module', action: 'Load',
    fields: [
      { name: 'module_name', label: 'Module name', required: true, mono: true, attrs: { 'placeholder': 'e.g. i2c_dev', 'pattern': '[A-Za-z0-9_\\-]{1,64}', 'data-rule': 'Up to 64 letters, digits, _ and -' } },
      { name: 'persist', label: 'Load it at every boot', kind: 'check' },
    ],
  })
  const name = v.module_name.trim()
  await post('/api/system/modules', { name, load: true, persist: v.persist })
  toast(`${name} loaded`)
  await modules.load()
})
</script>

<template>
  <div v-balance class="grid-forms">
    <div class="card wide" data-section="terminal">
      <div class="row"><h2 class="!m-0">Web terminal</h2><span class="flex-1" /><span id="term-chip" class="chip" :class="{ warn: t?.enabled }">{{ !t ? '…' : t.enabled ? `on, as ${active.join(', ')}` : 'off' }}</span></div>
      <HintText>A shell on the device, in this page.<template #more>Runs as the Linux account below (an account with <code>sudo</code> can become root). Needs the terminal permission and your authenticator code. It ends when you sign out, after 15 minutes without typing, or at your session limit. Opening and closing are audited, but what you type is not recorded.</template></HintText>
      <p id="term-policy" class="small mt-1" :class="{ muted: allowed }">{{ policy }}</p>
      <div v-if="pam.supported" id="pt-row" class="row small mt-2 flex-wrap"><span id="pt-chip" class="chip" :class="pam.installed && pam.active ? 'ok' : 'warn'">{{ pamText }}</span><span class="muted flex-1">Private temporary folder per login (libpam-tmpdir, Lynis DEB-0280).</span><ToolButton id="pt-toggle" name="libpam-tmpdir" /></div>
      <PageForm v-if="t" id="term-form" class="row mt-2 flex-wrap" :submit="saveTerminal">
        <label class="flex items-center gap-2"><input id="term-on" v-model="form.enabled" type="checkbox" :disabled="!allowed && !t.enabled"> Enabled</label>
        <span class="muted">Linux accounts</span>
        <span id="term-users" class="flex flex-wrap items-center gap-x-4 gap-y-1">
          <label v-for="n in accounts" :key="n" class="flex items-center gap-1.5"><input v-model="form.users" type="checkbox" :value="n"> <span class="font-mono">{{ n }}</span></label>
          <span v-if="!accounts.length" class="muted">no login accounts found</span>
        </span>
        <button v-if="can('security.manage')" class="btn btn-sm" type="submit">Save</button>
        <span class="flex-1" />
        <label v-if="t.enabled && active.length > 1" class="flex items-center gap-2">Open as <select id="term-as" v-model="openAs" class="field"><option v-for="n in active" :key="n">{{ n }}</option></select></label>
        <button v-if="can('terminal.use')" id="term-open" class="btn btn-sm btn-primary" type="button" :disabled="!t.enabled || !allowed" @click="open">Open terminal</button>
      </PageForm>
    </div>
    <div class="card wide" data-section="packages">
      <div class="row"><h2 class="!m-0">Packages</h2><span class="flex-1" /><span id="pkg-chip" class="chip" :class="packageChip[1]">{{ packageChip[0] }}</span></div>
      <div id="pkg-list" class="small mt-2 max-h-40 overflow-y-auto">
        <span v-if="packages.state.value !== 'ready'" class="muted">{{ packages.state.value === 'loading' ? 'Loading…' : `Could not load this list: ${packages.error.value}` }}</span>
        <span v-else-if="!pk.checked" class="muted">No check yet. The daily job runs soon after start, or you can press Check again.</span>
        <template v-else-if="updates.length"><div v-for="u in updatePages.rows" :key="u.name"><span class="font-mono">{{ u.name }}</span> <span class="muted">{{ u.version }}</span></div><PageBar id="pkg-pages" :p="updatePages" /></template>
        <template v-else>Everything is up to date (checked {{ fmtTime(pk.checked) }}).</template>
      </div>
      <p v-if="pk" id="pkg-note" class="muted small mt-2">{{ pk.checked ? `Lists refreshed and checked ${fmtTime(pk.checked)}. ` : '' }}{{ pk.terminal ? 'Update and install run in the web terminal so you see the output.' : 'Turn on the web terminal (above) to install and upgrade from here.' }}</p>
      <p v-if="toolsError" id="tools-failed" class="muted small mt-3">Could not load the login folder and critical bugs tools: {{ toolsError }}</p>
      <div v-if="bugsTool.supported" id="lb-box" class="mt-3 border-t border-neutral-200 pt-3 dark:border-neutral-800">
        <div class="row flex-wrap"><h3 class="!m-0 text-sm font-semibold">Critical bugs in pending updates</h3><span id="lb-chip" class="chip" :class="bugChip[1]">{{ bugChip[0] }}</span><span class="flex-1" /><button v-if="bugsTool.installed && can('system.manage')" id="lb-check" class="btn btn-sm" type="button" :disabled="bugs.data.value?.running" @click="checkBugs">Check bugs</button><ToolButton id="lb-toggle" name="apt-listbugs" :after="loadBugs" /></div>
        <HintText>apt-listbugs warns about known serious bugs in the updates above before you install them.<template #more>It asks Debian's bug tracker (Lynis DEB-0810). Updates in the web terminal show its warnings too.</template></HintText>
        <div v-if="bugsTool.installed && bugs.data.value" id="lb-list" class="small mt-2 max-h-48 overflow-y-auto">
          <p v-if="bugs.data.value.outcome?.ok === false && !bugs.data.value.running" class="text-red-600">The last check failed: {{ bugs.data.value.outcome.error }}</p>
          <div v-for="b in bugPages.rows" :key="b.id" class="mb-1"><span class="chip" :class="b.severity === 'critical' ? 'err' : 'warn'">{{ b.severity }}</span> <span class="font-mono">{{ b.package }}</span> <a :href="`https://bugs.debian.org/${Number(b.id)}`" target="_blank" rel="noopener noreferrer">#{{ b.id }}</a> {{ b.title }}</div>
          <PageBar id="lb-pages" :p="bugPages" />
          <template v-if="bugs.data.value.last">
            <p v-if="!bugList.length">No critical, grave or serious bugs reported for the {{ bugs.data.value.last.packages || 0 }} pending update(s).</p>
            <p class="muted mt-1">Checked {{ fmtTime(bugs.data.value.last.at) }}.</p>
          </template>
        </div>
      </div>
      <div class="row mt-2">
        <button v-if="can('settings.manage')" id="pkg-refresh" class="btn btn-sm" type="button" :disabled="checking" @click="checkPackages">Check again</button>
        <template v-if="can('terminal.use')"><button id="pkg-upgrade" class="btn btn-sm btn-primary" type="button" :disabled="!canInstall" @click="upgrade">Update all…</button><button id="pkg-install" class="btn btn-sm" type="button" :disabled="!canInstall" @click="install">Install…</button></template>
      </div>
    </div>
    <div class="card wide" data-section="modules">
      <div class="row"><h2 class="!m-0">Kernel modules</h2><span id="mod-count" class="muted small"><template v-if="modules.data.value">{{ loaded.length }} loaded{{ atBoot.size ? `, ${atBoot.size} at boot from here` : '' }}</template></span><span class="flex-1" /><label class="small muted" for="mod-filter">Filter</label><input id="mod-filter" v-model="filter" class="field w-40 py-1" autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false"><button v-if="can('system.manage')" id="mod-load" class="btn btn-sm" type="button" @click="loadModule">Load…</button></div>
      <p class="muted small mt-1">You cannot unload the modules that HDMI capture, the encoder, the USB keyboard/mouse, Wi-Fi and audio need from here. Changes need elevation and are audited.</p>
      <DataTable id="mod-table" class="mt-2 max-h-80 overflow-y-auto" :heads="['Module', 'Size', 'Used by', '']" :count="shownModules.length" :state="modules.state.value" :error="modules.error.value" empty="No modules match.">
        <tr v-for="m in modulePages.rows" :key="m.name"><td class="font-mono">{{ m.name }} <span v-if="atBoot.has(m.name)" class="chip">at boot</span></td><td>{{ Math.round(m.size / 1024) }} KB</td><td>{{ m.used_by }}</td><td class="actions"><span v-if="m.protected" class="muted small">needed by TapKVM</span><button v-else-if="can('system.manage')" class="btn btn-sm" type="button" @click="unload(m.name)">Unload</button></td></tr>
      </DataTable>
      <PageBar id="mod-pages" :p="modulePages" />
    </div>
  </div>
</template>
