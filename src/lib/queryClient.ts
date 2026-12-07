import { MutationCache, QueryClient } from '@tanstack/react-query'

/**
 * One cache for the whole app. Any successful mutation marks EVERY cached query stale, so a page
 * opened afterwards (a report, the dashboard, the net worth history...) refetches instead of showing
 * numbers from before the change. Pages used to invalidate only the caches they knew about, which
 * left others stale for up to `staleTime`; invalidating everything cannot forget one.
 */
export function createQueryClient(): QueryClient {
  const client: QueryClient = new QueryClient({
    mutationCache: new MutationCache({ onSuccess: () => { void client.invalidateQueries() } }),
    defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false, staleTime: 5_000 } },
  })
  return client
}
