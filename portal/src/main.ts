import './lib/login-code' // before the router reads the address
import { createApp } from 'vue'
import App from './App.vue'
import { vBalance } from './lib/balance'
import { router } from './router'
import './styles/app.css'

createApp(App).directive('balance', vBalance).use(router).mount('#app')
