<script setup lang="ts">
import { useTemplateRef } from 'vue'
import { toast } from '@/lib/dialogs'

/** A text with a Copy button. Where the browser blocks the clipboard, the text is selected for Ctrl+C. */
const { text } = defineProps<{ text: string }>()
const el = useTemplateRef<HTMLElement>('el')
async function copy() {
  try { await navigator.clipboard.writeText(text); toast('Copied') } catch {
    getSelection()?.selectAllChildren(el.value!)
    toast('Copy is blocked here: the link is selected. Press Ctrl+C')
  }
}
</script>

<template>
  <div class="row"><code ref="el" class="secret select-all break-all font-mono flex-1">{{ text }}</code><button class="btn btn-sm" type="button" @click="copy">Copy</button></div>
</template>
