import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Pencil, Plus } from 'lucide-react'
import { api } from '@/lib/ipc'
import type { Client, ClientInput } from '@/lib/types'
import { Badge, Button, Card, Dialog, ErrorNote, Field, Input, Select, Spinner, Textarea } from '@/components/ui'
import { useSession } from '@/stores/session'

const blank = (): ClientInput => ({ name: '', email: '', phone: '', address: '', tax_id: '', currency: null, terms_days: null, notes: '' })

export function Clients() {
  const toast = useSession((s) => s.toast)
  const qc = useQueryClient()
  const [showArchived, setShowArchived] = useState(false)
  const [editing, setEditing] = useState<{ id: number | null; input: ClientInput } | null>(null)
  const list = useQuery({ queryKey: ['clients', showArchived], queryFn: () => api.clients(showArchived) })
  const archive = useMutation({
    mutationFn: (c: Client) => api.clientArchive(c.id, !c.archived),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ['clients'] }),
    onError: (e: Error) => toast('error', e.message),
  })
  const rows = list.data ?? []
  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mb-1 flex items-center gap-3"><h1 className="text-xl font-semibold">Clients</h1>
        <Button variant="primary" onClick={() => setEditing({ id: null, input: blank() })}><Plus size={16} /> New client</Button></div>
      <p className="mb-4 max-w-3xl text-sm text-muted">People and companies you invoice. Clients are never deleted because invoices refer to them; archive one to hide it from the invoice form.</p>
      <label className="mb-3 flex items-center gap-2 text-sm"><input type="checkbox" checked={showArchived} onChange={(e) => setShowArchived(e.target.checked)} /> Show archived clients</label>
      {list.isLoading ? <Spinner /> : rows.length === 0 ? <Card className="p-6 text-sm text-muted">No clients yet. Add your first client to start invoicing.</Card> : (
        <Card className="overflow-x-auto">
          <table aria-label="Clients" className="w-full min-w-[40rem] text-sm">
            <thead><tr className="border-b border-border text-left text-xs text-muted"><th className="p-2">Name</th><th>Email</th><th>Payment terms</th><th>Currency</th><th><span className="sr-only">Actions</span></th></tr></thead>
            <tbody>{rows.map((c) => (
              <tr key={c.id} className={`border-b border-border ${c.archived ? 'opacity-60' : ''}`}>
                <td className="p-2 font-medium">{c.name} {c.archived && <Badge tone="neutral">archived</Badge>}</td>
                <td>{c.email || '—'}</td><td>{c.terms_days === null ? 'Business default' : `${c.terms_days} days`}</td><td>{c.currency ?? 'Default'}</td>
                <td className="p-2 text-right whitespace-nowrap">
                  <Button size="icon" variant="ghost" aria-label={`Edit ${c.name}`} onClick={() => setEditing({ id: c.id, input: { name: c.name, email: c.email, phone: c.phone, address: c.address, tax_id: c.tax_id, currency: c.currency, terms_days: c.terms_days, notes: c.notes } })}><Pencil size={14} /></Button>
                  <Button size="sm" variant="ghost" onClick={() => archive.mutate(c)}>{c.archived ? 'Restore' : 'Archive'}</Button>
                </td>
              </tr>))}</tbody>
          </table>
        </Card>
      )}
      {editing && <ClientDialog key={editing.id ?? 'new'} initial={editing} onClose={() => setEditing(null)} onSaved={() => { setEditing(null); void qc.invalidateQueries({ queryKey: ['clients'] }) }} />}
    </div>
  )
}

function ClientDialog({ initial, onClose, onSaved }: { initial: { id: number | null; input: ClientInput }; onClose: () => void; onSaved: () => void }) {
  const [c, setC] = useState<ClientInput>(initial.input)
  const [terms, setTerms] = useState(initial.input.terms_days === null ? '' : String(initial.input.terms_days))
  const currencies = useQuery({ queryKey: ['currencies'], queryFn: api.currencies })
  const set = (k: keyof ClientInput) => (e: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) => setC({ ...c, [k]: e.target.value })
  const termsOk = terms.trim() === '' || (/^\d{1,3}$/.test(terms) && Number(terms) <= 365)
  const save = useMutation({
    mutationFn: async () => {
      const input = { ...c, terms_days: terms.trim() === '' ? null : Number(terms) }
      if (initial.id === null) await api.clientCreate(input)
      else await api.clientUpdate(initial.id, input)
    },
    onSuccess: onSaved,
  })
  return (
    <Dialog open onOpenChange={(o) => { if (!o) onClose() }} wide title={initial.id === null ? 'New client' : 'Edit client'}>
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Name" className="sm:col-span-2"><Input value={c.name} onChange={set('name')} /></Field>
        <Field label="Email"><Input type="email" value={c.email} onChange={set('email')} /></Field>
        <Field label="Phone"><Input value={c.phone} onChange={set('phone')} /></Field>
        <Field label="Address" className="sm:col-span-2"><Textarea rows={3} value={c.address} onChange={set('address')} /></Field>
        <Field label="Tax ID"><Input value={c.tax_id} onChange={set('tax_id')} /></Field>
        <Field label="Payment terms (days)" hint="Empty = your business default" error={termsOk ? null : 'Enter 0 to 365.'}><Input inputMode="numeric" value={terms} onChange={(e) => setTerms(e.target.value)} /></Field>
        <Field label="Invoice currency"><Select value={c.currency ?? ''} onChange={(e) => setC({ ...c, currency: e.target.value || null })}>
          <option value="">Workspace currency</option>{(currencies.data ?? []).map((x) => <option key={x.code} value={x.code}>{x.code}</option>)}</Select></Field>
        <Field label="Notes" className="sm:col-span-2"><Textarea rows={2} value={c.notes} onChange={set('notes')} /></Field>
      </div>
      <ErrorNote error={save.error} />
      <div className="mt-4 flex justify-end gap-2"><Button onClick={onClose}>Cancel</Button><Button variant="primary" disabled={!c.name.trim() || !termsOk || save.isPending} onClick={() => save.mutate()}>Save client</Button></div>
    </Dialog>
  )
}
