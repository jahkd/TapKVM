import { flushPromises } from '@vue/test-utils'
import { expect, it } from 'vitest'
import { effectScope } from 'vue'
import { fakeBox } from '@/test/box'
import { useLoad } from './load'
import { endSession } from './session'

it('drops an answer that comes after the sign-out', async () => {
  fakeBox({}, [])
  let answer: (v: string) => void = () => {}
  const scope = effectScope()
  const list = scope.run(() => useLoad(() => new Promise<string>((resolve) => { answer = resolve })))!
  endSession()
  answer('of the account before')
  await flushPromises()
  expect(list.data.value).toBeUndefined()
  scope.stop()
})
