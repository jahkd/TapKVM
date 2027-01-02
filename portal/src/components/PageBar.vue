<script setup lang="ts">
import { nextTick, useTemplateRef } from 'vue'
import { guard } from '@/lib/guard'
import type { Pages } from '@/lib/paging'

/** Put it directly after the list: a new page shows from its first row. */
const { p, back = 'Previous', forward = 'Next' } = defineProps<{ p: Pages; back?: string; forward?: string }>()
const bar = useTemplateRef<HTMLElement>('bar')
const go = guard(async (to: () => unknown) => {
  await to()
  await nextTick()
  const list = bar.value?.previousElementSibling
  if (!list) return
  list.scrollTop = 0
  if (list.getBoundingClientRect().top < 0) list.scrollIntoView({ block: 'start' })
})
</script>

<template>
  <nav v-if="p.hasPrevious || p.hasNext" ref="bar" class="row mt-2" aria-label="Pages of the list">
    <span class="muted small" role="status">{{ p.start + 1 }}–{{ p.end }} of {{ p.total }}{{ p.more ? ' or more' : '' }}</span>
    <span class="flex-1" />
    <button class="btn btn-sm page-back" type="button" :disabled="!p.hasPrevious" @click="go(p.previous)">{{ back }}</button>
    <button class="btn btn-sm page-next" type="button" :disabled="!p.hasNext" @click="go(p.next)">{{ forward }}</button>
  </nav>
</template>
