<script setup lang="ts">
import { computed, shallowRef } from 'vue'
import { RouterLink } from 'vue-router'
import { api, post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { confirmFirewall } from '@/lib/firewall'
import { guard } from '@/lib/guard'
import { showInfo } from '@/lib/info'
import { useLoad } from '@/lib/load'
import { fromOldLink } from '@/lib/pages'
import { can } from '@/lib/session'

type Status = 'fail' | 'warn' | 'unknown' | 'pass'
const LOOK: Record<Status, { chip: string; word: string; order: number }> = {
  fail: { chip: 'err', word: 'Fix', order: 0 }, warn: { chip: 'warn', word: 'Check', order: 1 }, unknown: { chip: '', word: 'Unknown', order: 2 }, pass: { chip: 'ok', word: 'OK', order: 3 },
}
const look = (s: string) => LOOK[s as Status] ?? LOOK.unknown
/** A fix that changes accounts, passwords or access asks first. */
const CONFIRM: Record<string, [string, string]> = {
  admin_page_off: ['Turn the admin page over the internet off?', 'Pages that are open over the internet close, also this one if you are away from home. The apps keep their remote access.'],
  sudo_nopasswd_off: ['Turn passwordless sudo off?', "sudo will ask for the account's password. Scripts that use sudo -n as these accounts (deploy scripts, for example) stop working until you turn it back on per account. Accounts without a password are left as they are."],
  default_passwords_lock: ['Lock password sign-in?', 'Accounts with a default or empty password can no longer sign in with it. Their SSH keys keep working. Accounts whose password is their only way in, or what their sudo asks for, are left as they are.'],
  hotspot_password_new: ['Set a new hotspot password?', 'A random password replaces the current one and is shown once. Devices that join the setup hotspot need the new one. While the hotspot runs, this Fix changes nothing: choose a password under Settings → Network → Setup hotspot.'],
  ssh_root_keys_only: ['Turn off the SSH password of root?', 'root can then sign in over SSH with a key only. If root has no key and no other account can use sudo, nothing changes.'],
}
const report = useLoad(() => api('/api/compliance'), { perm: 'compliance.view' })
const checks = computed<any[]>(() => [...(report.data.value?.checks ?? [])].sort((a, b) => look(a.status).order - look(b.status).order))
const counts = computed(() => (['fail', 'warn', 'pass', 'unknown'] as const).map((k) => ({ ...LOOK[k], n: Number(report.data.value?.summary[k] ?? 0) })).filter((x) => x.n))
const working = shallowRef('')
const fix = guard(async (id: string) => {
  const question = CONFIRM[id]
  if (question && !(await confirmDialog(question[1], { title: question[0], action: 'Apply', danger: true }))) return
  working.value = id
  try {
    const r = await post('/api/compliance/fix', { id })
    if (r?.secret) void showInfo({ title: 'Setup hotspot password', text: r.message || '', secret: r.secret })
    else if (r?.message) toast(r.message)
    else if (r?.pending_secs) toast((await confirmFirewall()) ? 'Firewall is on' : 'This page lost the device. The firewall change is undone within a minute.')
    else toast(r?.started ? 'Started. This can take a few minutes. Refresh to see the result.' : 'Done')
  } finally {
    working.value = ''
    void report.load()
  }
})
</script>

<template>
  <div class="card" data-section="checks">
    <div class="row mb-2">
      <h2 class="m-0">Security checks</h2><span class="flex-1" />
      <span id="cp-summary" class="flex flex-wrap gap-1"><span v-for="c in counts" :key="c.word" class="chip" :class="c.chip">{{ c.n }} {{ c.word.toLowerCase() }}</span></span>
      <button id="cp-refresh" class="btn btn-sm" type="button" @click="report.load">Refresh</button>
    </div>
    <p id="cp-note" class="muted small">{{ report.data.value?.note }}</p>
    <div id="cp-list" class="cp-list">
      <p v-if="!checks.length" class="muted">{{ { loading: 'Loading…', locked: 'This list is locked. Refresh, then confirm with your code or password.', ready: 'No checks to show.', denied: "Your account's permissions do not include this list.", failed: `Could not load this list: ${report.error.value}` }[report.state.value] }}</p>
      <div v-for="c in checks" :key="c.id ?? c.title" class="cp-item">
        <span class="chip cp-status" :class="look(c.status).chip">{{ look(c.status).word }}</span>
        <div class="min-w-0 flex-1">
          <div class="font-medium">{{ c.title }} <span class="muted small">SOC 2 {{ c.criteria }}</span></div>
          <div class="small">{{ c.detail }}</div>
          <div v-if="c.status !== 'pass' && c.advice" class="muted small">{{ c.advice }}</div>
        </div>
        <div class="shrink-0">
          <button v-if="c.fix && can('compliance.fix')" class="btn btn-sm btn-primary" type="button" :disabled="!!working" @click="fix(c.fix)">{{ c.fix === 'lynis_scan' ? 'Run scan' : 'Fix' }}</button>
          <RouterLink v-if="c.link && !c.fix" class="btn btn-sm" :to="fromOldLink('/', `#${c.link}`) ?? '/'">Open</RouterLink>
        </div>
      </div>
    </div>
    <p class="muted small mt-3">Fixes ask for your authenticator code or password once (elevated mode). Each one is recorded in the audit trail.</p>
  </div>
</template>
