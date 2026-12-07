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

async function prepare(page: import('@playwright/test').Page) {
  await nav(page, 'Import statements').click()
  await page.getByRole('button', { name: 'Choose file…' }).click()
  await expect(page.getByRole('heading', { name: '2. Check how the file is read' })).toBeVisible()
  await expect(page.getByText(/4 usable lines/)).toBeVisible()
  await page.getByRole('button', { name: 'Prepare for review' }).click()
  await expect(page.getByRole('heading', { name: '3. Review and confirm' })).toBeVisible()
}

test('import: review shows safe defaults, then confirm posts and a re-import finds only duplicates', async ({ page }) => {
  await prepare(page)
  const table = page.getByRole('table', { name: 'Statement lines' })
  // two coffees with different ids are both "new"; the near-match defaults to linking, not dropping
  await expect(table.getByText('New', { exact: true })).toHaveCount(2)
  await expect(page.getByLabel('Action for line 3')).toHaveValue('match')
  await expect(page.getByLabel('Action for line 4')).toHaveValue('import')
  await expect(page.getByText(/Confirming will add 3 new transactions/)).toBeVisible()
  await page.getByLabel('Action for line 4').selectOption('transfer')
  await expect(page.getByText(/convert 1 to transfers/)).toBeVisible()
  await page.getByRole('button', { name: 'Confirm import' }).click()
  const done = page.getByRole('status').filter({ hasText: 'Import complete' })
  await expect(done).toContainText('2 transactions added to Checking')
  await expect(done).toContainText('1 linked to existing entries')
  await expect(done).toContainText('1 converted to transfers')

  // scenario E in the UI: same file again => nothing to import, and confirm is disabled
  await done.getByRole('button', { name: 'Import another file' }).click()
  await page.getByRole('button', { name: 'Choose file…' }).click()
  await page.getByRole('button', { name: 'Prepare for review' }).click()
  const t2 = page.getByRole('table', { name: 'Statement lines' })
  await expect(t2.getByText('Duplicate', { exact: true })).toHaveCount(4)
  await expect(page.getByLabel('Action for line 1').locator('option')).toHaveCount(1) // only "Skip": an id already in the ledger cannot be forced in
  await expect(page.getByRole('button', { name: 'Confirm import' })).toBeDisabled()
})

test('import history: rolling back needs a reason', async ({ page }) => {
  await prepare(page)
  await page.getByRole('button', { name: 'Confirm import' }).click()
  await expect(page.getByText('Import complete')).toBeVisible()
  await page.getByRole('tab', { name: 'Import history' }).click()
  await page.getByRole('button', { name: 'Roll back' }).click()
  const dlg = page.getByRole('dialog', { name: /Roll back stmt.ofx/ })
  const go = dlg.getByRole('button', { name: 'Roll back import' })
  await expect(go).toBeDisabled()
  await dlg.getByLabel(/Reason/).fill('imported into the wrong account')
  await go.click()
  await expect(dlg).toBeHidden()
  await expect(page.getByRole('table', { name: 'Import history' }).getByText('rolled back')).toBeVisible()
})

test('rules: create, list and try a rule', async ({ page }) => {
  await nav(page, 'Rules').click()
  await expect(page.getByText(/No rules yet/)).toBeVisible()
  await page.getByRole('button', { name: 'New rule' }).click()
  const dlg = page.getByRole('dialog', { name: 'New rule' })
  await dlg.getByLabel('Name', { exact: true }).fill('Coffee')
  await dlg.getByLabel('Value 1').fill('coffee')
  await dlg.getByLabel('Set category').selectOption({ label: 'Groceries' })
  await dlg.getByRole('button', { name: 'Save rule' }).click()
  await expect(dlg).toBeHidden()
  await expect(page.getByRole('table', { name: 'Rules' }).getByRole('cell', { name: 'Coffee', exact: true })).toBeVisible()
  await expect(page.getByRole('table', { name: 'Rules' })).toContainText('category Groceries')
  await page.getByLabel('Payee', { exact: true }).fill('big coffee')
  await page.getByRole('button', { name: 'Test', exact: true }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Would set' })).toContainText('category Groceries')
})

test('navigation lists import and rules as built features; report XLSX export is offered', async ({ page }) => {
  for (const n of ['Import statements', 'Rules']) await expect(nav(page, n)).toBeVisible()
  await nav(page, 'Reports').click()
  await expect(page.getByRole('button', { name: 'Export XLSX' })).toBeEnabled()
})

test('import and rules pages pass axe (incl. contrast) in both themes', async ({ page }) => {
  test.setTimeout(120_000)
  await prepare(page)
  for (const scheme of ['dark', 'light'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    await page.waitForTimeout(300)
    const r = await new AxeBuilder({ page }).analyze()
    expect(r.violations.flatMap((v) => v.nodes.map((x) => `import/${scheme}: ${v.id} ${x.target.join(' ')}`)), `import ${scheme}`).toEqual([])
  }
  await nav(page, 'Rules').click()
  await page.getByRole('button', { name: 'New rule' }).click()
  for (const scheme of ['dark', 'light'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    await page.waitForTimeout(300)
    const r = await new AxeBuilder({ page }).analyze()
    expect(r.violations.flatMap((v) => v.nodes.map((x) => `rules/${scheme}: ${v.id} ${x.target.join(' ')}`)), `rules ${scheme}`).toEqual([])
  }
})
