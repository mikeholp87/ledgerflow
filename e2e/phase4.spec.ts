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
