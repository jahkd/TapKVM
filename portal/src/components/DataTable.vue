<script setup lang="ts">
import { computed, onMounted, onUpdated, useTemplateRef } from 'vue'
import type { LoadState } from '@/lib/load'

const { heads, count, state = 'ready', empty = 'Nothing here.', error = '', fold = '' } = defineProps<{ heads: string[]; count: number; state?: LoadState; empty?: string; error?: string; fold?: '' | 'mid' | 'wide' | 'small' | 'scroll' }>()
const table = useTemplateRef<HTMLTableElement>('table')
const note = computed(() => ({
  loading: 'Loading…',
  failed: `Could not load this list${error ? `: ${error}` : '.'}`,
  denied: "Your account's permissions do not include this list. An admin can add them on the Clients & users page.",
  locked: 'This list is locked. Refresh, then confirm with your code or password.',
  ready: empty,
})[state])

/** On a phone, each row is a small card and each cell shows the name of its column. */
function label() {
  for (const row of table.value?.rows ?? []) {
    let i = 0
    for (const cell of row.cells) {
      if (cell.tagName === 'TD') cell.dataset.label = cell.colSpan > 1 ? '' : (heads[i] ?? '')
      i += cell.colSpan
    }
  }
}
onMounted(label)
onUpdated(label)
</script>

<template>
  <div class="overflow-x-auto">
    <table ref="table" class="tbl" :class="fold && `tbl-${fold}`">
      <template v-if="count">
        <thead><tr><th v-for="(name, i) in heads" :key="i">{{ name }}</th></tr></thead>
        <tbody><slot /></tbody>
      </template>
      <tbody v-else><tr><td class="empty muted" :class="{ loading: state === 'loading' }">{{ note }}</td></tr></tbody>
    </table>
  </div>
</template>
