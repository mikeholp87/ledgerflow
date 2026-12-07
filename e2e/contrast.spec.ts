import { expect, test } from '@playwright/test'
import AxeBuilder from '@axe-core/playwright'
import { installFakeBackend } from './fake-backend'

for (const scheme of ['dark', 'light'] as const) {
  test(`colour contrast meets WCAG AA (${scheme})`, async ({ page }) => {
    await page.addInitScript(installFakeBackend)
    await page.emulateMedia({ colorScheme: scheme })
    await page.goto('/')
    await page.getByText('Explore the demo').click()
    for (const name of ['Dashboard', 'Accounts', 'Transactions', 'Settings', 'Roadmap']) {
      await page.getByRole('button', { name, exact: true }).click()
      await page.waitForTimeout(250)
      const r = await new AxeBuilder({ page }).withRules(['color-contrast']).analyze()
      expect(r.violations.flatMap((v) => v.nodes.map((n) => `${name}: ${n.target.join(' ')} ${n.any[0]?.message ?? ''}`)), `${scheme} ${name}`).toEqual([])
    }
  })
}
