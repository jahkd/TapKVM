import pluginVitest from '@vitest/eslint-plugin'
import { defineConfigWithVueTs, vueTsConfigs } from '@vue/eslint-config-typescript'
import { globalIgnores } from 'eslint/config'
import pluginVue from 'eslint-plugin-vue'

export default defineConfigWithVueTs(
  { name: 'portal/files', files: ['**/*.{vue,ts}'] },
  globalIgnores(['dist/**', 'coverage/**']),
  ...pluginVue.configs['flat/recommended-error'],
  vueTsConfigs.recommended,
  {
    name: 'portal/rules',
    rules: {
      // Text from the box is never read as HTML.
      'vue/no-v-html': 'error',
      'no-shadow': 'off',
      '@typescript-eslint/no-shadow': 'error',
      '@typescript-eslint/no-use-before-define': ['error', { functions: false }],
      'vue/max-attributes-per-line': 'off',
      'vue/singleline-html-element-content-newline': 'off',
      'vue/html-self-closing': 'off',
      // A page has the name of its address: system/jobs.vue.
      'vue/multi-word-component-names': 'off',
      // TypeScript says which property may be absent.
      'vue/require-default-prop': 'off',
      // The answers of the box have no types here: the pages read them as they are.
      '@typescript-eslint/no-explicit-any': 'off',
    },
  },
  { ...pluginVitest.configs.recommended, files: ['src/**/*.test.ts'] },
  // A check in a loop names what it looks at.
  { name: 'portal/tests', files: ['src/**/*.test.ts'], rules: { 'vitest/valid-expect': ['error', { maxArgs: 2 }] } },
)
