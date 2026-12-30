import { readFileSync } from 'node:fs'
import { fileURLToPath, URL } from 'node:url'
import tailwindcss from '@tailwindcss/vite'
import vue from '@vitejs/plugin-vue'
import { defineConfig, type Plugin } from 'vite'

/** The licence texts of what the built page contains: `/licenses.txt` on the box. */
const licences: Plugin = {
  name: 'tapkvm-licences',
  apply: 'build',
  generateBundle() {
    const read = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8').trim()
    const parts = ['vue', 'vue-router', '@xterm/xterm', '@xterm/addon-fit', 'tailwindcss'].map((name) => {
      const { version } = JSON.parse(read(`./node_modules/${name}/package.json`)) as { version: string }
      return `${name} ${version}\n\n${read(`./node_modules/${name}/LICENSE`)}`
    })
    parts.push(`Inter typeface\n\n${read('./src/assets/Inter-LICENSE.txt')}`)
    this.emitFile({ type: 'asset', fileName: 'licenses.txt', source: `${parts.join(`\n\n${'-'.repeat(72)}\n\n`)}\n` })
  },
}

// The built page is embedded in the server program: no Node on the box.
const box = process.env.TAPKVM_BOX
export default defineConfig({
  // `TAPKVM_BOX=http://127.0.0.1:8081 npm run dev`: this page with the API of a development server.
  server: { host: '127.0.0.1', proxy: box ? { '/api': { target: box, ws: true, changeOrigin: true } } : undefined },
  plugins: [vue(), tailwindcss(), licences],
  resolve: { alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) } },
  build: {
    outDir: process.env.TAPKVM_PORTAL_OUT ?? 'dist',
    // Two pages: the admin page, and the Wi-Fi setup page of the setup hotspot.
    rollupOptions: { input: ['index.html', 'setup.html'] },
    emptyOutDir: true,
    // The content security policy has no data: fonts or scripts.
    assetsInlineLimit: 0,
    modulePreload: { polyfill: false },
    sourcemap: false,
  },
})
