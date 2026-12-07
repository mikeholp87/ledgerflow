import { expect, test } from '@playwright/test'
import AxeBuilder from '@axe-core/playwright'
import { installFakeBackend } from './fake-backend'

test.beforeEach(async ({ page }) => {
  await page.addInitScript(installFakeBackend)
  await page.goto('/')
  await page.getByText('Explore the demo').click()
  await expect(page.getByRole('navigation', { name: 'Primary' })).toBeVisible()
})

const nav = (page: import('@playwright/test').Page, name: string) => page.getByRole('navigation', { name: 'Primary' }).getByRole('button', { name, exact: true })

test('navigation shows only built features, grouped', async ({ page }) => {
  for (const n of ['Budget Planner', 'Bills and Income', 'Savings Goals', 'Reconciliation', 'Reports']) await expect(nav(page, n)).toBeVisible()
  for (const n of ['Payroll', 'Bank connections', 'Inventory', 'Time tracking']) await expect(nav(page, n)).toHaveCount(0)
})

test('budget planner: edit a planned amount and see remaining and status update', async ({ page }) => {
  await nav(page, 'Budget Planner').click()
  const table = page.getByRole('table', { name: /Budget planner/ })
  await expect(table.getByText('Housing')).toBeVisible()
  await expect(table.getByText('Near limit')).toBeVisible() // 85.0% used
  const input = page.getByLabel('Planned for Housing')
  await input.fill('800.00') // 850.00 is spent, so this plan is now exceeded
  await input.press('Enter')
  await expect(table.getByText('▲ Over')).toBeVisible()
  await expect(table.getByRole('row', { name: /Housing/ }).getByText('−$50.00')).toBeVisible()
})

test('bills: overdue item is flagged and recording the payment is explicit', async ({ page }) => {
  await nav(page, 'Bills and Income').click()
  await expect(page.getByText(/never moves money/)).toBeVisible()
  await expect(page.getByRole('region', { name: 'Overdue' }).getByText('Rent')).toBeVisible()
  await page.getByRole('button', { name: 'Paid' }).click()
  const dlg = page.getByRole('dialog', { name: /Record payment: Rent/ })
  await expect(dlg.getByText(/Nothing is sent to your bank/)).toBeVisible()
  await dlg.getByRole('button', { name: 'Record transaction' }).click()
  await expect(dlg).toBeHidden()
  await expect(page.getByRole('region', { name: 'Overdue' })).toHaveCount(0)
})

test('reconciliation: completion requires an exact zero difference', async ({ page }) => {
  await nav(page, 'Reconciliation').click()
  await page.getByLabel(/Closing balance/).fill('800.00')
  await page.getByRole('button', { name: 'Start', exact: true }).click()
  const complete = page.getByRole('button', { name: 'Complete reconciliation' })
  await expect(complete).toBeDisabled()
  await expect(page.getByText('800.00').first()).toBeVisible()
  await page.getByRole('button', { name: 'Select all' }).click()
  await expect(page.getByText('✓ $0.00')).toBeVisible()
  await expect(complete).toBeEnabled()
})

test('reports: run, see metadata and known gaps, drill down, export controls present', async ({ page }) => {
  await nav(page, 'Reports').click()
  await page.getByRole('button', { name: 'Run report' }).click()
  const art = page.getByRole('article', { name: 'Income and expenses' })
  await expect(art.getByText(/not a statutory financial statement/)).toBeVisible()
  await expect(art.getByText(/No exchange rate for THB->USD/)).toBeVisible()
  await art.getByRole('row', { name: /Salary/ }).click()
  await expect(page.getByRole('region', { name: 'Transactions for Salary' }).getByText('Payroll')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Export CSV' })).toBeEnabled()
  await expect(page.getByRole('button', { name: 'Export HTML' })).toBeEnabled()
})

test('every new page passes axe (incl. colour contrast) in both themes', async ({ page }) => {
  test.setTimeout(120_000) // 12 full axe passes; slow when the machine is busy
  for (const scheme of ['dark', 'light'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    for (const n of ['Dashboard', 'Budget Planner', 'Bills and Income', 'Savings Goals', 'Reconciliation', 'Reports']) {
      await nav(page, n).click()
      await page.waitForTimeout(300)
      const r = await new AxeBuilder({ page }).analyze()
      expect(r.violations.flatMap((v) => v.nodes.map((x) => `${n}/${scheme}: ${v.id} ${x.target.join(' ')}`)), `${n} ${scheme}`).toEqual([])
    }
  }
})
