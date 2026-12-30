<script setup lang="ts">
import AccountCard from '@/cards/AccountCard.vue'
import EncryptionCard from '@/cards/EncryptionCard.vue'
import HardwareTrustCard from '@/cards/HardwareTrustCard.vue'
import RisksCard from '@/cards/RisksCard.vue'
import SessionTimesCard from '@/cards/SessionTimesCard.vue'
import SessionsCard from '@/cards/SessionsCard.vue'
import SignInRulesCard from '@/cards/SignInRulesCard.vue'
import { can } from '@/lib/session'
</script>

<template>
  <div v-balance class="grid-forms">
    <AccountCard />
    <template v-if="can('settings.view')"><RisksCard /><HardwareTrustCard /><SignInRulesCard /><SessionTimesCard /><EncryptionCard /></template>
    <SessionsCard />
  </div>
</template>
