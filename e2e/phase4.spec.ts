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

test('investments: buy, see gains and a stale-value note, update values, sell, void', async ({ page }) => {
  test.setTimeout(90_000)
  await nav(page, 'Investments').click()
  await expect(page.getByText(/not counted as income|are not counted as income/)).toBeVisible()
  await expect(page.getByText('No holdings yet.')).toBeVisible()
  await page.getByRole('button', { name: 'Record a buy' }).click()
  const dlg = page.getByRole('dialog', { name: 'Record a buy' })
  const save = dlg.getByRole('button', { name: 'Record buy' })
  await expect(save).toBeDisabled()
  await dlg.getByLabel('Quantity').fill('1e3')
  await expect(dlg.getByText(/Quantity must be a positive number/)).toBeVisible()
  await dlg.getByLabel('Quantity').fill('10')
  await dlg.getByLabel('Price per unit').fill('150.00')
  await expect(save).toBeEnabled()
  await save.click()
  await expect(dlg).toBeHidden()
  const holdings = page.getByRole('table', { name: 'Holdings' })
  await expect(holdings.getByRole('row', { name: /AAPL/ })).toContainText('13.3%')
  await expect(page.getByRole('note').filter({ hasText: 'older value' })).toBeVisible()
  await page.getByRole('button', { name: 'Update values to latest prices' }).click()
  await expect(page.getByRole('note').filter({ hasText: 'older value' })).toHaveCount(0)
  await expect(page.getByRole('table', { name: 'Allocation' })).toContainText('100.0%')
  // accessibility with real data on screen (holdings, allocation, totals), both themes
  for (const scheme of ['dark', 'light'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    await page.waitForTimeout(300)
    const r = await new AxeBuilder({ page }).analyze()
    expect(r.violations.flatMap((v) => v.nodes.map((x) => `holdings/${scheme}: ${v.id} ${x.target.join(' ')}`)), scheme).toEqual([])
  }
  // selling more than you hold is refused with the reason shown
  await holdings.getByRole('button', { name: 'Sell' }).click()
  const sell = page.getByRole('dialog', { name: 'Record a sale' })
  await expect(sell.getByText('You hold 10')).toBeVisible()
  await sell.getByLabel('Quantity').fill('50')
  await sell.getByLabel('Price per unit').fill('170')
  await sell.getByRole('button', { name: 'Record sale' }).click()
  await expect(sell.getByRole('alert')).toContainText('you hold 10 AAPL')
  await sell.getByLabel('Quantity').fill('4')
  await sell.getByRole('button', { name: 'Record sale' }).click()
  await expect(sell).toBeHidden()
  await page.getByRole('tab', { name: 'Trades' }).click()
  const trades = page.getByRole('table', { name: 'Trades' })
  await expect(trades.getByRole('row', { name: /Sell AAPL/ })).toContainText('+$25.00')
  await trades.getByRole('button', { name: 'Void' }).click()
  const v = page.getByRole('dialog', { name: 'Void this trade' })
  await expect(v.getByRole('button', { name: 'Void trade' })).toBeDisabled()
  await v.getByLabel(/Reason/).fill('entered twice')
  await v.getByRole('button', { name: 'Void trade' }).click()
  await expect(trades.getByText('voided')).toBeVisible()
})

test('securities: adding a duplicate symbol is rejected visibly', async ({ page }) => {
  await nav(page, 'Investments').click()
  await page.getByRole('tab', { name: 'Securities and prices' }).click()
  await page.getByLabel('Symbol').fill('aapl')
  await page.getByRole('button', { name: 'Add security' }).click()
  await expect(page.getByText('AAPL already exists')).toBeVisible()
  await page.getByLabel('Symbol').fill('msft')
  await page.getByRole('button', { name: 'Add security' }).click()
  await expect(page.getByRole('list', { name: 'Securities' })).toContainText('MSFT')
  await page.getByLabel(/Price \(USD\)/).fill('-3')
  await expect(page.getByText('A positive number, up to 8 decimals.')).toBeVisible()
})

test('investments pages pass axe in both themes', async ({ page }) => {
  test.setTimeout(150_000)
  await nav(page, 'Investments').click()
  const check = async (label: string) => {
    for (const scheme of ['dark', 'light'] as const) {
      await page.emulateMedia({ colorScheme: scheme })
      await page.waitForTimeout(300)
      const r = await new AxeBuilder({ page }).analyze()
      expect(r.violations.flatMap((v) => v.nodes.map((x) => `${label}/${scheme}: ${v.id} ${x.target.join(' ')}`)), `${label} ${scheme}`).toEqual([])
    }
  }
  await check('portfolio-empty')
  await page.getByRole('tab', { name: 'Securities and prices' }).click()
  await check('securities')
  await page.getByRole('tab', { name: 'Trades' }).click()
  await check('trades-empty')
})

test('retirement: explains problems, gives a headline answer, and saves plans', async ({ page }) => {
  await nav(page, 'Retirement').click()
  await expect(page.getByText(/not a forecast of markets/)).toBeVisible()
  await expect(page.getByRole('status').filter({ hasText: 'your money lasts through age 90' })).toBeVisible()
  await page.getByLabel('Retire at age').fill('30')
  await expect(page.getByRole('alert').filter({ hasText: 'Retirement age must be after your current age.' })).toBeVisible()
  await page.getByLabel('Retire at age').fill('65')
  await page.getByLabel('Return before retirement (% a year)').fill('abc')
  await expect(page.getByRole('alert').filter({ hasText: 'Return before retirement must be a percentage' })).toBeVisible()
  await page.getByLabel('Return before retirement (% a year)').fill('6')
  await page.getByLabel('Spending per year in retirement').fill('60000')
  await expect(page.getByRole('status').filter({ hasText: 'runs out at age 78' })).toBeVisible()
  await expect(page.getByText(/more a year/)).toBeVisible()
  await expect(page.getByRole('table', { name: 'Return sensitivity' })).toContainText('Returns 2 points lower')
  await page.getByRole('button', { name: /Use my investment accounts/ }).click()
  await expect(page.getByLabel(/Saved so far/)).toHaveValue('250000.00')
  await page.getByLabel('Plan name').fill('Plan B')
  await page.getByRole('button', { name: 'Save plan' }).click()
  await expect(page.getByRole('list', { name: 'Saved plan list' })).toContainText('Plan B')
  await page.getByText('View as table').click()
  await expect(page.getByRole('table', { name: 'Projection by age' })).toBeVisible()
})

test('retirement page passes axe in both themes', async ({ page }) => {
  test.setTimeout(120_000)
  await nav(page, 'Retirement').click()
  await page.getByText('View as table').click()
  for (const scheme of ['dark', 'light'] as const) {
    await page.emulateMedia({ colorScheme: scheme })
    await page.waitForTimeout(400)
    const r = await new AxeBuilder({ page }).analyze()
    expect(r.violations.flatMap((v) => v.nodes.map((x) => `retirement/${scheme}: ${v.id} ${x.target.join(' ')}`)), scheme).toEqual([])
  }
})
