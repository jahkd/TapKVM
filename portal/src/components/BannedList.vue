<script setup lang="ts">
import { usePaging } from '@/lib/paging'
import PageBar from './PageBar.vue'

/** The banned addresses of one jail. A busy jail has hundreds. */
const { banned = [], manage } = defineProps<{ banned?: string[]; manage: boolean }>()
const emit = defineEmits<{ unban: [ip: string] }>()
const pages = usePaging(() => banned, { size: 20 })
</script>

<template>
  <div>
    <div v-for="ip in pages.rows" :key="ip"><span class="font-mono">{{ ip }}</span> <button v-if="manage" class="btn btn-sm" type="button" @click="emit('unban', ip)">Unban</button></div>
    <template v-if="!banned.length">–</template>
  </div>
  <PageBar :p="pages" />
</template>
