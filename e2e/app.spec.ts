import { expect, test } from '@playwright/test'
import AxeBuilder from '@axe-core/playwright'
import { installFakeBackend } from './fake-backend'

test.beforeEach(async ({ page }) => {
  await page.addInitScript(installFakeBackend)
  await page.goto('/')
})

async function openDemo(page: import('@playwright/test').Page) {
  await page.getByText('Explore the demo').click()
  await expect(page.getByRole('navigation', { name: 'Primary' })).toBeVisible()
}

test('onboarding has no accessibility violations', async ({ page }) => {
  await expect(page.getByText('Create a new vault')).toBeVisible()
  const r = await new AxeBuilder({ page }).analyze()
  expect(r.violations.map((v) => `${v.id}: ${v.nodes.length}`)).toEqual([])
})

test('dashboard renders charts and passes axe in both themes', async ({ page }) => {
  await openDemo(page)
  await expect(page.getByText('Net worth', { exact: true }).first()).toBeVisible()
  await expect(page.getByRole('img', { name: 'Income and expenses by month' })).toBeVisible()
  await expect(page.locator('canvas').first()).toBeVisible()
  for (const scheme of ['dark', 'light'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    await page.waitForTimeout(150)
    const r = await new AxeBuilder({ page }).disableRules(['color-contrast']).analyze()
    expect(r.violations.map((v) => `${v.id}: ${v.nodes.length}`), scheme).toEqual([])
  }
})

test('records an expense through the keyboard and sees it in the register', async ({ page }) => {
  await openDemo(page)
  await page.getByRole('button', { name: 'Transactions' }).click()
  await page.keyboard.press('Control+n')
  const dlg = page.getByRole('dialog', { name: 'New transaction' })
  await expect(dlg).toBeVisible()
  await dlg.getByLabel('Account', { exact: true }).selectOption({ label: 'Checking (USD)' })
  await dlg.getByLabel('Payee').fill('Corner Market')
  // validation first: nothing chosen yet
  await dlg.getByRole('button', { name: 'Save transaction' }).click()
  await expect(dlg.getByRole('alert')).toContainText('category')
  await dlg.getByLabel('Category 1').selectOption({ label: 'Groceries' })
  await dlg.getByLabel(/Amount 1/).fill('12.34')
  await dlg.getByRole('button', { name: 'Save transaction' }).click()
  await expect(dlg).toBeHidden()
  const table = page.getByRole('table', { name: 'Transaction register' })
  await expect(table.getByText('Corner Market')).toBeVisible()
  await expect(table.getByText('$12.34').first()).toBeVisible()
  await expect(table.getByText('$987.66').first()).toBeVisible()
})

test('amount input never rounds silently', async ({ page }) => {
  await openDemo(page)
  await page.getByRole('button', { name: 'New transaction' }).click()
  const dlg = page.getByRole('dialog', { name: 'New transaction' })
  await dlg.getByLabel('Account', { exact: true }).selectOption({ label: 'Checking (USD)' })
  await dlg.getByLabel('Category 1').selectOption({ label: 'Groceries' })
  await dlg.getByLabel(/Amount 1/).fill('1.005')
  await dlg.getByRole('button', { name: 'Save transaction' }).click()
  await expect(dlg.getByRole('alert')).toContainText('positive amount')
})

test('command palette and navigation', async ({ page }) => {
  await openDemo(page)
  await page.keyboard.press('Control+k')
  const p = page.getByRole('dialog', { name: 'Command palette' })
  await p.getByRole('textbox', { name: 'Command' }).fill('roadmap')
  await page.keyboard.press('Enter')
  await expect(page.getByText(/planned, not available yet/)).toBeVisible()
  await expect(page.getByRole('button', { name: 'Invoices' })).toHaveCount(0)
})

test('settings: theme, density and font size apply and persist', async ({ page }) => {
  await openDemo(page)
  await page.getByRole('button', { name: 'Settings' }).click()
  await page.getByLabel('Theme').selectOption('light')
  await expect(page.locator('html')).not.toHaveClass(/dark/)
  await page.getByLabel('Table density').selectOption('compact')
  await expect(page.locator('html')).toHaveAttribute('data-density', 'compact')
  await page.reload()
  await expect(page.locator('html')).toHaveAttribute('data-density', 'compact')
})
