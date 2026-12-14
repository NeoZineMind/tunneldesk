import { mount } from '@vue/test-utils'
import { createPinia, setActivePinia } from 'pinia'
import { afterEach, expect, it, vi } from 'vitest'
import LogsPage from '@/features/logs/LogsPage.vue'
import { api } from '@/shared/api/tauri'

afterEach(() => {
  vi.useRealTimers()
  vi.restoreAllMocks()
})

it('polls by revision, retains unchanged rows and stops reading while hidden or unmounted', async () => {
  setActivePinia(createPinia())
  vi.useFakeTimers()
  const hidden = vi.spyOn(document, 'hidden', 'get').mockReturnValue(false)
  const read = vi.spyOn(api, 'readLogs').mockResolvedValue(null).mockResolvedValueOnce({
    revision: 'first',
    entries: [{ id: 'a:0', timestamp: '', level: 'INFO', target: 'app', message: '测试内容', raw: '测试内容' }],
  })
  const wrapper = mount(LogsPage)
  await vi.advanceTimersByTimeAsync(0)
  const list = wrapper.get('.log-list').element
  list.scrollTop = 42
  await vi.advanceTimersByTimeAsync(1500)
  expect(read).toHaveBeenLastCalledWith(800, 'first')
  expect(wrapper.get('.log-row').text()).toContain('测试内容')
  expect(list.scrollTop).toBe(42)
  hidden.mockReturnValue(true)
  await vi.advanceTimersByTimeAsync(3000)
  expect(read).toHaveBeenCalledTimes(2)
  hidden.mockReturnValue(false)
  await vi.advanceTimersByTimeAsync(1500)
  expect(read).toHaveBeenCalledTimes(3)
  wrapper.unmount()
  await vi.advanceTimersByTimeAsync(3000)
  expect(read).toHaveBeenCalledTimes(3)
})
