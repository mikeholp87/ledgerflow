import React from 'react'
import ReactDOM from 'react-dom/client'
import { QueryClientProvider } from '@tanstack/react-query'
import { createQueryClient } from './lib/queryClient'
import { App } from './App'
import { applyUi } from './stores/ui'
import './styles/index.css'

export const queryClient = createQueryClient()
applyUi()
window.matchMedia?.('(prefers-color-scheme: dark)').addEventListener('change', applyUi)

ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(
  <React.StrictMode>
    <QueryClientProvider client={queryClient}>
      <App />
    </QueryClientProvider>
  </React.StrictMode>,
)
