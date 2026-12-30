<script setup lang="ts">
import { computed, reactive } from 'vue'
import AskDialog from './AskDialog.vue'

/** The groups and permissions of a user, or the name and permissions of a group. */
const { catalog, user, group, editsGroup = false } = defineProps<{ catalog: any; user?: any; group?: any; editsGroup?: boolean }>()
const emit = defineEmits<{ done: [body: { groups?: number[]; name?: string; description?: string; perms: string[] }]; close: [] }>()
const form = reactive({ name: group?.name ?? '', description: group?.description ?? '', groups: [...(user?.groups ?? [])] as number[], perms: [...(user?.direct_perms ?? group?.perms ?? [])] as string[] })
const categories = computed(() => [...new Set<string>(catalog.perms.map((p: any) => p.category))].map((name) => ({ name, perms: catalog.perms.filter((p: any) => p.category === name) })))
const done = () => emit('done', editsGroup ? { name: form.name.trim(), description: form.description.trim(), perms: form.perms } : { groups: form.groups, perms: form.perms })
</script>

<template>
  <AskDialog action="Save" @done="done" @close="emit('close')">
    <template v-if="editsGroup">
      <h2>{{ group ? 'Edit group' : 'New group' }}</h2>
      <label class="label" for="dgr-name">Name</label><input id="dgr-name" v-model="form.name" class="field w-full" name="group_name" maxlength="40" required autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false">
      <label class="label" for="dgr-desc">Description</label><input id="dgr-desc" v-model="form.description" class="field w-full" name="group_description" maxlength="200" autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false">
    </template>
    <template v-else>
      <h2>Access for {{ user.username }}</h2>
      <p class="muted small">Pick groups. Add single permissions only for exceptions. Changes apply at once, also to open sessions and streams.</p>
      <h3>Groups</h3>
      <label v-for="g in catalog.groups" :key="g.id" class="check my-1"><input v-model="form.groups" type="checkbox" :value="g.id"> <span><b>{{ g.name }}</b> <span class="muted small">{{ g.description || g.perms.join(', ') }}</span></span></label>
    </template>
    <component :is="editsGroup ? 'div' : 'details'" class="mt-3">
      <summary v-if="!editsGroup" class="cursor-pointer">Extra permissions</summary>
      <template v-for="c in categories" :key="c.name">
        <h3>{{ c.name }}</h3>
        <label v-for="p in c.perms" :key="p.key" class="check my-0.5"><input v-model="form.perms" type="checkbox" :value="p.key"> <span>{{ p.label }} <span class="muted small mono">{{ p.key }}</span> <span v-if="p.elevation" class="badge-elev">serious</span></span></label>
      </template>
    </component>
  </AskDialog>
</template>
