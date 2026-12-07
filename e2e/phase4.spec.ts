import { expect, test } from '@playwright/test'
import AxeBuilder from '@axe-core/playwright'
import { installFakeBackend } from './fake-backend'

test.beforeEach(async ({ page }) => {
  await page.addInitScript(installFakeBackend)
  await page.goto('/')
  await page.getByText('Explore the demo').click()
  await expect(page.getByRole('navigation', { name: 'Primary' })).toBeVisible()
})

const nav = (page: import('@playwright/test').Page, name: string) => page.getByRole('navigation', { name: 'Primary' }).getByRole('button', { name })

test('loans: add terms, see the projection, and what an extra payment saves', async ({ page }) => {
  await nav(page, 'Debt and Loans').click()
  await expect(page.getByText(/never moves money|never moves money or posts/)).toBeVisible()
  await page.getByRole('button', { name: 'Add loan terms' }).click()
  const dlg = page.getByRole('dialog', { name: /Loan terms: Card/ })
  const save = dlg.getByRole('button', { name: 'Save terms' })
  await expect(save).toBeDisabled() // nothing entered yet
  await dlg.getByLabel(/Original amount borrowed/).fill('5000')
  await dlg.getByLabel('Annual interest rate (%)').fill('5.5')
  await dlg.getByLabel('Term (months)').fill('60')
  await expect(save).toBeEnabled()
  await dlg.getByLabel('Annual interest rate (%)').fill('5.12345')
  await expect(save).toBeDisabled() // more precision than allowed is refused, not rounded
  await dlg.getByLabel('Annual interest rate (%)').fill('5.5')
  await save.click()
  await expect(dlg).toBeHidden()
  await expect(page.getByText('Regular payment')).toBeVisible()
  await expect(page.getByText(/estimated split/)).toContainText('principal')
  await page.getByLabel('What if I pay extra each month?').fill('100')
  await expect(page.getByRole('status').filter({ hasText: 'sooner' })).toContainText('6 months sooner')
  await expect(page.getByRole('table', { name: 'Remaining payment schedule' })).toBeVisible()
  await page.getByLabel('What if I pay extra each month?').fill('abc')
  await expect(page.getByText('Enter an amount like 100.00.')).toBeVisible()
})

test('calculator shows the payment for a new loan', async ({ page }) => {
  await nav(page, 'Debt and Loans').click()
  await expect(page.getByRole('status').filter({ hasText: 'a month' })).toContainText('Payment')
})

test('payoff planner: asks for what is missing, then compares strategies', async ({ page }) => {
  await nav(page, 'Debt and Loans').click()
  await page.getByRole('tab', { name: 'Payoff planner' }).click()
  await expect(page.getByText('Every included debt needs an interest rate (0 is fine).')).toBeVisible()
  await page.getByLabel('Rate for Card').fill('19.99')
  await expect(page.getByText('Every included debt needs a minimum payment.')).toBeVisible()
  await page.getByLabel('Minimum payment for Card').fill('100')
  await expect(page.getByRole('group', { name: 'Strategy comparison' })).toBeVisible()
  await expect(page.getByRole('group', { name: 'Strategy comparison' })).toContainText('Minimum payments only')
  await expect(page.getByText(/saves .* in interest/)).toBeVisible()
  await page.getByLabel('Total monthly budget').fill('50')
  await expect(page.getByText('The budget is less than the minimum payments combined.')).toBeVisible()
  await page.getByLabel('Total monthly budget').fill('')
  await expect(page.getByRole('table', { name: 'Payoff timeline' })).toBeVisible()
})

test('debt page passes axe (incl. contrast) in both themes, both tabs', async ({ page }) => {
  test.setTimeout(120_000)
  await nav(page, 'Debt and Loans').click()
  const check = async (label: string) => {
    for (const scheme of ['dark', 'light'] as const) {
      await page.emulateMedia({ colorScheme: scheme })
      await page.waitForTimeout(300)
      const r = await new AxeBuilder({ page }).analyze()
      expect(r.violations.flatMap((v) => v.nodes.map((x) => `${label}/${scheme}: ${v.id} ${x.target.join(' ')}`)), `${label} ${scheme}`).toEqual([])
    }
  }
  await check('loans')
  await page.getByRole('tab', { name: 'Payoff planner' }).click()
  await page.getByLabel('Rate for Card').fill('19.99')
  await page.getByLabel('Minimum payment for Card').fill('100')
  await expect(page.getByRole('group', { name: 'Strategy comparison' })).toBeVisible()
  await check('planner')
})

test('net worth: history table alternative, recording a value shows its effect, voiding needs a reason', async ({ page }) => {
  await nav(page, 'Net Worth and Assets').click()
  await expect(page.getByRole('img', { name: /Net worth by month/ })).toBeVisible()
  await page.getByText('View as table').click()
  await expect(page.getByRole('table', { name: 'Net worth history' })).toBeVisible()
  const assets = page.getByRole('table', { name: 'Assets' })
  await expect(assets.getByText('never valued')).toBeVisible()
  await assets.getByRole('button', { name: 'Record value' }).click()
  const dlg = page.getByRole('dialog', { name: /Record value: House/ })
  await expect(dlg.getByRole('button', { name: 'Record value' })).toBeDisabled()
  await dlg.getByLabel(/Value/).fill('abc')
  await expect(dlg.getByText('Enter an amount like 325000.00.')).toBeVisible()
  await dlg.getByLabel(/Value/).fill('320000')
  await expect(dlg.getByRole('status')).toContainText('+$20,000.00')
  await dlg.getByRole('button', { name: 'Record value' }).click()
  await expect(dlg).toBeHidden()
  await expect(assets.getByRole('row', { name: /House/ })).toContainText('$320,000.00')
  await assets.getByRole('button', { name: 'History' }).click()
  const hist = page.getByRole('dialog', { name: /Valuation history: House/ })
  const void_ = hist.getByRole('button', { name: 'Void latest' })
  await expect(void_).toBeDisabled()
  await hist.getByLabel(/Reason/).fill('typo')
  await void_.click()
  await expect(hist.getByRole('table', { name: 'Valuations' }).getByText('voided')).toBeVisible()
})

test('net worth warns about missing exchange rates instead of guessing', async ({ page }) => {
  await nav(page, 'Net Worth and Assets').click()
  await page.getByLabel('History length').selectOption('24')
  await expect(page.getByRole('alert').filter({ hasText: 'EUR->USD' })).toContainText('left out of the totals')
})

test('net worth page passes axe in both themes', async ({ page }) => {
  test.setTimeout(120_000)
  await nav(page, 'Net Worth and Assets').click()
  await page.getByText('View as table').click()
  for (const scheme of ['dark', 'light'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    await page.waitForTimeout(400)
    const r = await new AxeBuilder({ page }).analyze()
    expect(r.violations.flatMap((v) => v.nodes.map((x) => `networth/${scheme}: ${v.id} ${x.target.join(' ')}`)), scheme).toEqual([])
  }
})

test('forecast: shows the projection, warns about a shortfall, and explains its assumptions', async ({ page }) => {
  await nav(page, 'Cash Flow Forecast').click()
  await expect(page.getByText(/not a prediction/)).toBeVisible()
  await expect(page.getByRole('img', { name: /Projected cash/ })).toBeVisible()
  await expect(page.getByRole('table', { name: 'Forecast by month' })).toBeVisible()
  await expect(page.getByRole('table', { name: 'Forecast items' }).getByText('Payroll')).toBeVisible()
  await expect(page.getByRole('alert').filter({ hasText: 'Shortfall' })).toHaveCount(0)
  // a big one-off purchase creates a visible shortfall
  await page.getByLabel('What', { exact: true }).fill('New laptop')
  await page.getByLabel(/Amount \(negative/).fill('-1400.00')
  await page.getByRole('button', { name: 'Add' }).click()
  await expect(page.getByRole('alert').filter({ hasText: 'Shortfall' })).toContainText('2027-01-12')
  await expect(page.getByRole('table', { name: 'Forecast items' }).getByText('New laptop')).toBeVisible()
  await page.getByRole('button', { name: 'Remove New laptop' }).click()
  await expect(page.getByRole('alert').filter({ hasText: 'Shortfall' })).toHaveCount(0)
  await page.getByText('How this is calculated').click()
  await expect(page.getByText(/Income is only counted when it is scheduled/)).toBeVisible()
})

test('forecast: invalid inputs are explained instead of silently ignored', async ({ page }) => {
  await nav(page, 'Cash Flow Forecast').click()
  await page.getByLabel('Everyday spending').selectOption('fixed')
  await expect(page.getByText('Enter the monthly amount, like 1500.00.')).toBeVisible()
  await page.getByLabel(/Per month/).fill('1500')
  await expect(page.getByText('Enter the monthly amount, like 1500.00.')).toHaveCount(0)
  await page.getByLabel('Warn me below').fill('abc')
  await expect(page.getByText('Minimum balance must be an amount like 500.00.')).toBeVisible()
  await page.getByLabel('Warn me below').fill('')
  await page.getByLabel('Everyday spending').selectOption('none')
  await expect(page.getByRole('note').filter({ hasText: 'only reflects the baseline' })).toBeVisible()
})

test('forecast page passes axe in both themes', async ({ page }) => {
  test.setTimeout(120_000)
  await nav(page, 'Cash Flow Forecast').click()
  await expect(page.getByRole('table', { name: 'Forecast items' })).toBeVisible()
  for (const scheme of ['dark', 'light'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    await page.waitForTimeout(400)
    const r = await new AxeBuilder({ page }).analyze()
    expect(r.violations.flatMap((v) => v.nodes.map((x) => `forecast/${scheme}: ${v.id} ${x.target.join(' ')}`)), scheme).toEqual([])
  }
})
