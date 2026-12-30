import { type RouteRecordRaw, createRouter, createWebHistory } from 'vue-router'
import { fromOldLink, pages } from '@/lib/pages'

const files = import.meta.glob('../pages/**/*.vue')
/** Each page is a file of its own, which loads when it opens: pages/logs.vue, pages/system/jobs.vue. */
export const routes: RouteRecordRaw[] = pages.flatMap((p) => (p.subs?.map((s) => `${p.name}/${s.name}`) ?? [p.name]))
  .flatMap((name) => {
    const component = files[`../pages/${name}.vue`]
    return component ? [{ path: `/${name}`, component }] : []
  })

export const router = createRouter({
  history: createWebHistory(),
  // The shell sends any other address to a page that the account may open.
  routes: [...routes, { path: '/:any(.*)*', component: { render: () => null } }],
})
router.beforeEach((to) => fromOldLink(to.path, to.hash) ?? true)
