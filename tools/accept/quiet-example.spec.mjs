// PLACEHOLDER TEMPLATE — not a product acceptance case and not evidence that any Phoenix feature works.
// Copy this file, replace the mock table/routes/steps with the real batch, and keep only editor-real
// steps that assert real backend data in a separate spec (without `mock`).
export default {
  name: 'quiet template (renderer-mock, placeholder only)',
  backend: 'renderer-mock',
  route: '/',
  timeoutMs: 30000,
  // Explicit renderer-only IPC mock. Functions must be self-contained and cannot capture outer variables.
  mock: {
    'replace_with_actual_ipc_command': (args) => ({ echoedArgs: args ?? null, state: 'placeholder' })
  },
  async run(ctx) {
    const viewport = await ctx.viewport()
    const href = await ctx.href()
    await ctx.snapshot('template-runtime', {
      note: 'Placeholder template output; not a product assertion.',
      href,
      viewport,
      mode: ctx.mode
    })
    await ctx.screenshot('template-initial')
    return { templateOnly: true, href, viewport }
  }
}
