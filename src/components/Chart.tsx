import { useEffect, useRef, useState } from 'react'
import type { EChartsCoreOption } from 'echarts/core'
import { Spinner } from '@/components/ui'

/** ECharts is loaded on demand (only the modules we use) so it never slows initial startup. */
export function Chart({ option, label, height = 260 }: { option: EChartsCoreOption; label: string; height?: number }) {
  const ref = useRef<HTMLDivElement>(null)
  const inst = useRef<import('echarts/core').ECharts | null>(null)
  const [ready, setReady] = useState(false)
  const latest = useRef(option)
  latest.current = option

  useEffect(() => {
    let disposed = false
    let ro: ResizeObserver | undefined
    void (async () => {
      const [core, charts, comps, renderers] = await Promise.all([
        import('echarts/core'), import('echarts/charts'), import('echarts/components'), import('echarts/renderers'),
      ])
      if (disposed || !ref.current) return
      core.use([charts.BarChart, charts.LineChart, charts.PieChart, comps.GridComponent, comps.TooltipComponent, comps.LegendComponent, renderers.CanvasRenderer])
      inst.current = core.init(ref.current)
      inst.current.setOption(latest.current)
      ro = new ResizeObserver(() => inst.current?.resize())
      ro.observe(ref.current)
      setReady(true)
    })()
    return () => { disposed = true; ro?.disconnect(); inst.current?.dispose(); inst.current = null }
  }, [])

  useEffect(() => { inst.current?.setOption(option, true) }, [option, ready])

  return (
    <div className="relative" style={{ height }}>
      {!ready && <div className="absolute inset-0 flex items-center justify-center"><Spinner /></div>}
      <div ref={ref} role="img" aria-label={label} className="h-full w-full" />
    </div>
  )
}

/** Theme-aware colours for charts (read from CSS variables so light/dark both work). */
export function chartColors() {
  const s = getComputedStyle(document.documentElement)
  const v = (n: string) => s.getPropertyValue(n).trim()
  return { fg: v('--fg-muted'), border: v('--border'), accent: v('--accent'), info: v('--info'), danger: v('--danger'), warn: v('--warn') }
}
