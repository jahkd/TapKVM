<script setup lang="ts">
import { computed, reactive, shallowRef, watch } from 'vue'
import { useRoute } from 'vue-router'
import { icons } from '@/lib/icons'
import { pages, subsFor } from '@/lib/pages'
import { tabShown } from '@/lib/pure.js'
import { session } from '@/lib/session'
import { status } from '@/lib/status'

const emit = defineEmits<{ password: []; signOut: [] }>()
const route = useRoute()
const current = computed(() => route.path.split('/')[1])
const shown = computed(() => pages.filter((p) => tabShown(p.name, session.perms)).map((p) => ({ ...p, subs: subsFor(p, session.perms) })))
const open = reactive<Record<string, boolean>>({})
watch(current, (name) => { for (const p of pages) open[p.name] = p.name === name }, { immediate: true })

const badge = computed(() => {
  const e = status.value?.events_24h ?? {}
  if (e.error) return { text: `(${e.error}!)`, tone: 'text-red-600' }
  return e.warn ? { text: `(${e.warn})`, tone: 'text-amber-600' } : null
})
const box = computed(() => {
  const s = status.value?.server
  return s ? (s.version ? `${s.name} · v${s.version}` : s.name) : ''
})

const theme = (window as any).tapkvmTheme
const choice = shallowRef<string>(theme?.choice() ?? 'auto')
const themeText = computed(() => `Theme: ${choice.value === 'auto' ? 'automatic' : choice.value}`)
const nextTheme = () => { choice.value = theme.next() }
</script>

<template>
  <aside id="sidebar" class="sidebar">
    <div class="sidebar-brand"><img class="brand-mark" src="/logo.svg" alt="" width="24" height="24"><span>TapKVM</span></div>
    <nav id="tabs" class="tabs" aria-label="Sections">
      <template v-for="p in shown" :key="p.name">
        <!-- A section with sub-pages opens its list. Only a sub-page opens a page (D133). -->
        <a v-if="p.subs.length" :href="`/${p.name}`" class="has-sub" :class="{ active: current === p.name }" :aria-expanded="!!open[p.name]" @click.prevent="open[p.name] = !open[p.name]">
          <!-- eslint-disable-next-line vue/no-v-html -- a drawing from icons.ts -->
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" v-html="icons[p.name]" /><span>{{ p.title }}</span>
        </a>
        <RouterLink v-else :to="`/${p.name}`" active-class="active">
          <!-- eslint-disable-next-line vue/no-v-html -- a drawing from icons.ts -->
          <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" v-html="icons[p.name]" /><span>{{ p.title }}</span>
          <span v-if="p.name === 'logs' && badge" :class="badge.tone">{{ badge.text }}</span>
        </RouterLink>
        <div v-if="p.subs.length" class="subnav" :class="{ open: open[p.name] }">
          <RouterLink v-for="s in p.subs" :key="s.name" :to="`/${p.name}/${s.name}`" active-class="active">{{ s.title }}</RouterLink>
        </div>
      </template>
    </nav>
    <button id="btn-theme" class="sidebar-link" type="button" title="Light, dark, or the same as this device" @click="nextTheme">{{ themeText }}</button>
    <button class="sidebar-link lg:hidden" type="button" @click="emit('password')">Change password</button>
    <button class="sidebar-link lg:hidden" type="button" @click="emit('signOut')">Sign out</button>
    <div class="sidebar-foot">{{ box }}</div>
  </aside>
</template>
