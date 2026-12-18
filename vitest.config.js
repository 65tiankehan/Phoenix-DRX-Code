import { defineConfig } from 'vitest/config'
import { sveltekit } from '@sveltejs/kit/vite'

// 验收工具里的 *.spec.mjs 是独立脚本，不是 Vitest 测试。
export default defineConfig({
  plugins: [sveltekit()],
  test: {
    include: ['tests/**/*.test.ts'],
  },
})
