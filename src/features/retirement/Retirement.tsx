import { useMemo, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { api } from '@/lib/ipc'
import { formatMoney, parseAmount, toNumber } from '@/lib/money'
import { today } from '@/lib/dates'
import type { RetirementScenario } from '@/lib/types'
import { Badge, Button, Card, ErrorNote, Field, Input, Select, Spinner } from '@/components/ui'
import { Chart, chartColors } from '@/components/Chart'
import { useSession } from '@/stores/session'

const PCT_RE = /^-?\d{1,2}(\.\d{1,4})?$/
interface Form {
  currentAge: string; retirementAge: string; planToAge: string; savings: string; contribution: string; contributionGrowth: string
  returnBefore: string; returnAfter: string; inflation: string; spending: string; otherIncome: string; otherStart: string
}
const DEFAULTS: Form = {
  currentAge: '40', retirementAge: '65', planToAge: '90', savings: '', contribution: '', contributionGrowth: '0', returnBefore: '6', returnAfter: '4',
  inflation: '2.5', spending: '', otherIncome: '0', otherStart: '67',
}

function int(s: string, lo: number, hi: number): number | null {
  return /^\d{1,3}$/.test(s.trim()) && Number(s) >= lo && Number(s) <= hi ? Number(s) : null
}

function toScenario(f: Form, cur: string): { scenario: RetirementScenario | null; problem: string | null } {
  const a = int(f.currentAge, 18, 110), r = int(f.retirementAge, 19, 110), p = int(f.planToAge, 19, 110), os = int(f.otherStart, 0, 110)
  const m = (x: string) => (x.trim() === '' ? { currency: cur, minor: '0' } : parseAmount(x, cur))
  const sav = m(f.savings), con = m(f.contribution), spend = m(f.spending), oth = m(f.otherIncome)
  const pcts: [string, string][] = [[f.contributionGrowth, 'Savings growth'], [f.returnBefore, 'Return before retirement'], [f.returnAfter, 'Return after retirement'], [f.inflation, 'Inflation']]
  let problem: string | null = null
  if (a === null) problem = 'Current age must be 18–110.'
  else if (r === null || r <= a) problem = 'Retirement age must be after your current age.'
  else if (p === null || p < r) problem = 'Plan to an age on or after retirement.'
  else if (os === null) problem = 'Other income start age must be 0–110.'
  else if (!sav || !con || !spend || !oth) problem = 'Amounts must be like 25000.00 (not negative).'
  else if ([sav, con, spend, oth].some((x) => x.minor.startsWith('-'))) problem = 'Amounts cannot be negative.'
  else { for (const [v, label] of pcts) if (!PCT_RE.test(v.trim())) { problem = `${label} must be a percentage like 6 or 2.5.`; break } }
  if (problem || a === null || r === null || p === null || os === null || !sav || !con || !spend || !oth) return { scenario: null, problem }
  return { problem: null, scenario: { current_age: a, retirement_age: r, plan_to_age: p, current_savings: sav, annual_contribution: con, contribution_growth_pct: f.contributionGrowth.trim(), return_before_pct: f.returnBefore.trim(), return_after_pct: f.returnAfter.trim(), inflation_pct: f.inflation.trim(), spending_today: spend, other_income_today: oth, other_income_start_age: os } }
}

export function Retirement() {
  const toast = useSession((s) => s.toast)
  const workspace = useSession((s) => s.workspace)
  const qc = useQueryClient()
  const cur = workspace?.reporting_currency ?? 'USD'
  const [f, setF] = useState<Form>(DEFAULTS)
  const [name, setName] = useState('')
  const set = (k: keyof Form) => (e: React.ChangeEvent<HTMLInputElement>) => setF({ ...f, [k]: e.target.value })
  const { scenario, problem } = useMemo(() => toScenario(f, cur), [f, cur])
  const defaults = useQuery({ queryKey: ['retirement-defaults'], queryFn: () => api.retirementDefaults(today()) })
  const saved = useQuery({ queryKey: ['retirement-saved'], queryFn: api.retirementSaved })
  const run = useQuery({ queryKey: ['retirement', JSON.stringify(scenario)], queryFn: () => api.retirementRun(scenario as RetirementScenario), enabled: scenario !== null })
  const save = useMutation({
    mutationFn: () => api.retirementSave(name.trim(), scenario as RetirementScenario),
    onSuccess: () => { toast('success', `Saved “${name.trim()}”`); setName(''); void qc.invalidateQueries({ queryKey: ['retirement-saved'] }) },
    onError: (e: Error) => toast('error', e.message),
  })
  const del = useMutation({ mutationFn: (id: number) => api.retirementDelete(id), onSuccess: () => void qc.invalidateQueries({ queryKey: ['retirement-saved'] }), onError: (e: Error) => toast('error', e.message) })
  const load = (s: RetirementScenario) => {
    const d = (m: { minor: string; currency: string }) => formatMoney(m, { code: false }).replace(/[^0-9.]/g, '')
    setF({ currentAge: String(s.current_age), retirementAge: String(s.retirement_age), planToAge: String(s.plan_to_age), savings: d(s.current_savings), contribution: d(s.annual_contribution), contributionGrowth: s.contribution_growth_pct, returnBefore: s.return_before_pct, returnAfter: s.return_after_pct, inflation: s.inflation_pct, spending: d(s.spending_today), otherIncome: d(s.other_income_today), otherStart: String(s.other_income_start_age) })
  }
  const a = run.data
  const p = a?.projection
  const option = useMemo(() => {
    if (!p) return {}
    const c = chartColors()
    return {
      grid: { left: 70, right: 16, top: 36, bottom: 28 }, tooltip: { trigger: 'axis' }, legend: { top: 0, textStyle: { color: c.fg } },
      xAxis: { type: 'category', data: p.rows.map((r) => r.age), name: 'Age', axisLabel: { color: c.fg } },
      yAxis: { type: 'value', axisLabel: { color: c.fg }, splitLine: { lineStyle: { color: c.border } } },
      series: [
        { name: 'In today’s money', type: 'line', showSymbol: false, data: p.rows.map((r) => toNumber(r.end_balance_real)), lineStyle: { color: c.accent, width: 2 } },
        { name: 'Nominal', type: 'line', showSymbol: false, data: p.rows.map((r) => toNumber(r.end_balance)), lineStyle: { color: c.info, width: 2, type: 'dashed' } },
      ],
    }
  }, [p])
  const monthly = a?.additional_annual_contribution_needed ? (BigInt(a.additional_annual_contribution_needed.minor) + 11n) / 12n : null

  return (
    <div className="h-full overflow-y-auto p-6">
      <h1 className="mb-1 text-xl font-semibold">Retirement</h1>
      <p className="mb-4 max-w-3xl text-sm text-muted">
        “What if” arithmetic on the numbers you enter: the same inputs always give the same answer. It is not a forecast of markets and ignores taxes, fees and bad-luck sequences. Saved plans stay in your vault.
      </p>
      <Card className="mb-4 p-4">
        <div className="grid gap-3 sm:grid-cols-3 lg:grid-cols-4">
          <Field label="Your age now"><Input inputMode="numeric" value={f.currentAge} onChange={set('currentAge')} /></Field>
          <Field label="Retire at age"><Input inputMode="numeric" value={f.retirementAge} onChange={set('retirementAge')} /></Field>
          <Field label="Money should last through age" hint="Spending through that year is funded"><Input inputMode="numeric" value={f.planToAge} onChange={set('planToAge')} /></Field>
          <Field label={`Saved so far (${cur})`}><Input inputMode="decimal" value={f.savings} onChange={set('savings')} /></Field>
          <Field label="Saved per year until retirement"><Input inputMode="decimal" value={f.contribution} onChange={set('contribution')} /></Field>
          <Field label="Yearly savings grow by (%)"><Input inputMode="decimal" value={f.contributionGrowth} onChange={set('contributionGrowth')} /></Field>
          <Field label="Return before retirement (% a year)"><Input inputMode="decimal" value={f.returnBefore} onChange={set('returnBefore')} /></Field>
          <Field label="Return after retirement (% a year)"><Input inputMode="decimal" value={f.returnAfter} onChange={set('returnAfter')} /></Field>
          <Field label="Inflation (% a year)"><Input inputMode="decimal" value={f.inflation} onChange={set('inflation')} /></Field>
          <Field label="Spending per year in retirement" hint="In today’s money"><Input inputMode="decimal" value={f.spending} onChange={set('spending')} /></Field>
          <Field label="Pension or other income per year" hint="In today’s money"><Input inputMode="decimal" value={f.otherIncome} onChange={set('otherIncome')} /></Field>
          <Field label="…starting at age"><Input inputMode="numeric" value={f.otherStart} onChange={set('otherStart')} /></Field>
        </div>
        <div className="mt-3 flex flex-wrap items-center gap-2">
          {defaults.data && BigInt(defaults.data.suggested_savings.minor) > 0n && (
            <Button onClick={() => setF({ ...f, savings: formatMoney(defaults.data.suggested_savings, { code: false }).replace(/[^0-9.]/g, '') })}>Use my investment accounts ({formatMoney(defaults.data.suggested_savings)})</Button>
          )}
          {defaults.data && defaults.data.missing_rates.length > 0 && <span className="text-xs text-warn">No exchange rate for {defaults.data.missing_rates.join(', ')}; those accounts are not included.</span>}
          <span className="flex-1" />
          {(saved.data ?? []).length > 0 && (
            <Select aria-label="Saved plans" className="w-48" value="" onChange={(e) => { const s = saved.data?.find((x) => x.id === Number(e.target.value)); if (s) load(s.scenario) }}>
              <option value="">Open a saved plan…</option>{saved.data?.map((s) => <option key={s.id} value={s.id}>{s.name}</option>)}
            </Select>
          )}
          <Input aria-label="Plan name" className="w-40" placeholder="Name this plan" value={name} onChange={(e) => setName(e.target.value)} />
          <Button disabled={!scenario || !name.trim() || save.isPending} onClick={() => save.mutate()}>Save plan</Button>
        </div>
        {(saved.data ?? []).length > 0 && <ul aria-label="Saved plan list" className="mt-2 flex flex-wrap gap-2 text-xs">{saved.data?.map((s) => <li key={s.id}><Badge tone="neutral">{s.name}</Badge> <button className="underline" aria-label={`Delete plan ${s.name}`} onClick={() => del.mutate(s.id)}>delete</button></li>)}</ul>}
        {problem && <p role="alert" className="mt-2 text-xs text-danger">{problem}</p>}
      </Card>

      {run.isFetching && !a && <Spinner />}
      <ErrorNote error={run.error} />
      {a && p && scenario && (
        <div className="space-y-4">
          <Card className={`p-4 ${p.success ? 'border-accent' : 'border-danger'}`}>
            <p className="text-lg font-semibold" role="status">
              {p.success ? `With these numbers your money lasts through age ${scenario.plan_to_age}.` : `With these numbers your money runs out at age ${p.depleted_age}, ${(p.depleted_age ?? 0) < scenario.plan_to_age ? `${scenario.plan_to_age - (p.depleted_age ?? 0) + 1} years before` : 'at'} your plan to age ${scenario.plan_to_age}.`}
            </p>
            <p className="mt-1 text-sm text-muted">
              {p.success ? `You would have ${formatMoney(p.final_balance_real)} left in today’s money.` : a.additional_annual_contribution_needed ? `Saving about ${formatMoney(a.additional_annual_contribution_needed)} more a year (${monthly ? formatMoney({ currency: cur, minor: monthly.toString() }) : ''} a month) would make it last.` : 'No amount of extra saving within reason makes this last; consider lower spending or a later retirement.'}
            </p>
          </Card>
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
            <Tile label="Savings at retirement" value={formatMoney(p.balance_at_retirement)} sub={`${formatMoney(p.balance_at_retirement_real)} in today’s money`} />
            <Tile label="First-year withdrawal" value={formatMoney(p.first_year_need)} sub="after pension and other income" />
            <Tile label="Most you could spend a year" value={formatMoney(a.sustainable_spending_today)} sub="in today’s money, to last the plan" />
            <Tile label={`Left at age ${scenario.plan_to_age}`} value={formatMoney(p.final_balance_real)} sub="in today’s money" />
          </div>
          <Card className="p-4">
            <h2 className="mb-2 font-medium">Savings by age</h2>
            <Chart option={option} label="Projected savings by age, nominal and in today’s money" height={280} />
            <details className="mt-2 text-sm"><summary className="cursor-pointer text-muted">View as table</summary>
              <div className="overflow-x-auto"><table aria-label="Projection by age" className="mt-2 w-full min-w-[44rem] text-sm">
                <thead className="text-left text-xs text-muted"><tr><th className="py-1">Age</th><th className="text-right">Start</th><th className="text-right">Saved</th><th className="text-right">Withdrawn</th><th className="text-right">Growth</th><th className="text-right">End</th><th className="text-right">End (today’s money)</th></tr></thead>
                <tbody>{p.rows.map((r) => <tr key={r.age} className="border-t border-border"><td className="py-1">{r.age}{r.retired ? '' : ' ·'}</td><td className="num text-right">{formatMoney(r.start_balance)}</td><td className="num text-right">{formatMoney(r.contribution)}</td><td className="num text-right">{formatMoney(r.withdrawal)}{r.need.minor !== r.withdrawal.minor && <span className="text-danger"> (short {formatMoney({ currency: cur, minor: (BigInt(r.need.minor) - BigInt(r.withdrawal.minor)).toString() })})</span>}</td><td className="num text-right">{formatMoney(r.growth)}</td><td className="num text-right">{formatMoney(r.end_balance)}</td><td className="num text-right">{formatMoney(r.end_balance_real)}</td></tr>)}</tbody></table></div></details>
          </Card>
          <Card className="overflow-x-auto p-4">
            <h2 className="mb-2 font-medium">What if returns are different?</h2>
            <table aria-label="Return sensitivity" className="w-full min-w-[32rem] text-sm">
              <thead className="text-left text-xs text-muted"><tr><th className="py-1">Scenario</th><th>Result</th><th className="text-right">Left at plan age (today’s money)</th></tr></thead>
              <tbody>{a.sensitivity.map((s) => <tr key={s.label} className="border-t border-border"><td className="py-1">{s.label}</td><td>{s.success ? <Badge tone="good">lasts</Badge> : <Badge tone="bad">runs out at {s.depleted_age}</Badge>}</td><td className="num text-right">{formatMoney(s.final_balance_real)}</td></tr>)}</tbody></table>
          </Card>
          <details className="text-sm"><summary className="cursor-pointer text-muted">How this is calculated</summary>
            <ul className="mt-2 list-disc space-y-1 pl-5 text-muted">
              <li>One step per year of age. Savings are added at the end of each working year; each retirement year’s withdrawal is taken at the start, then the rest grows.</li>
              <li>Spending and other income are in today’s money and rise with inflation from today. Other income is assumed to keep pace with inflation.</li>
              <li>Every year’s figures are rounded to the cent (half-even). No taxes, fees, or year-to-year ups and downs are included.</li>
              <li>“Most you could spend” and “extra saving needed” are found by re-running this same arithmetic until the money just lasts.</li>
            </ul></details>
        </div>
      )}
    </div>
  )
}

function Tile({ label, value, sub }: { label: string; value: string; sub?: string }) {
  return <Card className="p-3"><div className="text-xs text-muted">{label}</div><div className="num text-lg font-semibold">{value}</div>{sub && <div className="text-xs text-muted">{sub}</div>}</Card>
}
