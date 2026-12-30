<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, shallowRef, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { elevate, withRisk } from '@/lib/actions'
import { api, post } from '@/lib/api'
import { closeDialogs, openDialog } from '@/lib/ask'
import { toast } from '@/lib/dialogs'
import { guard } from '@/lib/guard'
import { loadNotices, scheduleNotices, stopNotices, unread } from '@/lib/notices'
import { pageOf, resolvePage } from '@/lib/pages'
import { bellCount, elevationView, passwordRules } from '@/lib/pure.js'
import { useSections } from '@/lib/sections'
import { endSession, session } from '@/lib/session'
import { clock, offline, refreshStatus, startStatus, status, stopStatus } from '@/lib/status'
import BellDialog from './BellDialog.vue'
import PasswordDialog from './PasswordDialog.vue'
import RestartNote from './RestartNote.vue'
import SideMenu from './SideMenu.vue'

const route = useRoute()
const router = useRouter()
const openSection = useSections()
const menuOpen = shallowRef(false)

const here = computed(() => {
  const [name = '', sub] = route.path.split('/').filter(Boolean)
  const page = pageOf(name)
  return { page, sub: page?.subs?.find((s) => s.name === sub) }
})
watch(here, ({ page, sub }) => { document.title = `${sub?.title ?? page?.title ?? 'TapKVM'} · TapKVM` }, { immediate: true })

// The status brings the permissions: an address this account may not open leads to one it may.
// Before the first page file is here, the router has no address yet.
const routed = shallowRef(false)
void router.isReady().catch(() => {}).then(() => { routed.value = true })
watch(() => [route.path, session.perms, routed.value] as const, ([path, perms]) => {
  if (!status.value || !routed.value) return
  const to = resolvePage(path, perms)
  if (to !== path) void router.replace({ path: to, hash: route.hash })
})
watch(() => route.path, () => {
  menuOpen.value = false
  void refreshStatus()
})
// `scrolled`: the address followed the person, so the page must not move.
watch(() => [route.path, route.hash] as const, ([path, hash], old) => {
  if (old && path === old[0] && history.state?.scrolled) return
  void openSection(hash)
}, { immediate: true, flush: 'post' })

const elevation = computed(() => elevationView((session.elevatedUntil - clock.value) / 1000))
const silent = computed(() => offline(clock.value))
const bell = computed(() => bellCount(unread.value))

const lock = guard(async () => { await post('/api/elevate/drop'); session.elevatedUntil = 0 })
const unlock = guard(elevate)
const signOut = guard(async () => { await post('/api/logout'); endSession() })
const changePassword = guard(async () => {
  const rule = passwordRules((await api('/api/session')).password_rules)
  await withRisk('/api/me/password', await openDialog(PasswordDialog, { rule }))
  toast('Password changed')
})
const openBell = guard(async () => { await loadNotices(); await openDialog(BellDialog) })
const escape = (e: KeyboardEvent) => { if (e.key === 'Escape') menuOpen.value = false }

onMounted(() => {
  startStatus()
  void loadNotices().then(scheduleNotices)
  addEventListener('keydown', escape)
})
onBeforeUnmount(() => {
  stopStatus()
  stopNotices()
  closeDialogs()
  removeEventListener('keydown', escape)
})
</script>

<template>
  <section id="app-view" class="shell" :class="{ 'nav-open': menuOpen }">
    <SideMenu @password="changePassword" @sign-out="signOut" />
    <div class="scrim" @click="menuOpen = false" />
    <div class="shell-main">
      <header class="topbar">
        <button id="nav-toggle" class="btn btn-sm nav-toggle" type="button" aria-label="Menu" aria-controls="sidebar" :aria-expanded="menuOpen" @click="menuOpen = !menuOpen">
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true" width="18" height="18"><path d="M4 7h16M4 12h16M4 17h16" /></svg>
        </button>
        <h1 class="page-title"><span v-if="here.sub" class="max-sm:hidden">{{ here.page?.title }} · </span>{{ here.sub?.title ?? here.page?.title ?? 'TapKVM' }}</h1>
        <div class="topbar-actions">
          <span v-if="elevation.badge" class="badge-elev" title="Elevated: serious actions are unlocked for now"><span class="max-sm:hidden">elevated </span>{{ elevation.badge.replace('elevated ', '') }}</span>
          <button v-if="elevation.lock" id="btn-elev-drop" class="btn btn-sm" type="button" title="Lock serious actions again now" @click="lock">Lock</button>
          <button v-if="elevation.elevate" id="btn-elev" class="btn btn-sm" type="button" title="Unlock serious actions for a few minutes" @click="unlock">Elevate</button>
          <span id="who" class="muted max-w-40 truncate text-[13px] max-lg:hidden">{{ session.user }}</span>
          <button id="btn-pw" class="btn btn-sm max-lg:hidden" type="button" @click="changePassword">Password</button>
          <button id="btn-logout" class="btn btn-sm max-lg:hidden" type="button" @click="signOut">Sign out</button>
          <button id="btn-bell" class="btn btn-sm relative" type="button" :aria-label="bell ? `Tasks and alerts, ${unread} unread` : 'Tasks and alerts'" aria-haspopup="dialog" title="Tasks and alerts" @click="openBell">
            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" width="16" height="16"><path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9" /><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0" /></svg>
            <span v-if="bell" class="badge-elev" aria-live="polite">{{ bell }}</span>
          </button>
        </div>
      </header>
      <div v-if="silent" id="offline" class="banner err m-3" role="alert">The box does not answer. Trying again…</div>
      <RestartNote />
      <div v-if="status?.me?.build?.dev" class="border-b border-amber-300 bg-amber-50 px-5 py-1.5 text-[13px] text-amber-900 dark:border-amber-800 dark:bg-amber-950 dark:text-amber-100">
        <b>Development build:</b> it has test switches. Do not use this build in production.
      </div>
      <main class="page">
        <div v-if="here.sub" class="section-head"><h1>{{ here.sub.title }}</h1><p>{{ here.sub.about }}</p></div>
        <p v-if="here.page?.name === 'system'" class="muted mb-3">These actions run as <b>root</b> on the device. They need elevation (your authenticator code, or password if TOTP is off) and are recorded in the audit trail.</p>
        <RouterView v-if="status" v-slot="{ Component }">
          <Transition name="page" mode="out-in"><div :key="route.path"><component :is="Component" /></div></Transition>
        </RouterView>
      </main>
    </div>
  </section>
</template>
