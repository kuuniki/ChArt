import { computed, signal } from '@preact/signals'
import type { ChartController } from '../chart/controller'
import { activeChart } from './app'

const controllers = signal<ReadonlyMap<string, ChartController>>(new Map())

export function addController(chart: string, ctl: ChartController): () => void {
  controllers.value = new Map(controllers.peek()).set(chart, ctl)
  return () => {
    const next = new Map(controllers.peek())
    if (next.get(chart) === ctl) next.delete(chart)
    controllers.value = next
  }
}

export const controllerOf = (chart: string): ChartController | null => controllers.value.get(chart) ?? null

/** Buttons and keys act on the chart that was pressed last. */
export const activeController = computed(() => controllers.value.get(activeChart.value.id) ?? null)
