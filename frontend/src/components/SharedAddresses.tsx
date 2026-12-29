import { useState, type FormEvent } from 'react';
import { Link } from 'react-router';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { mdiDelete, mdiIpNetworkOutline, mdiPencil, mdiPlus } from '@mdi/js';
import { api, ApiError, errorMessage, type SharedAddressDto } from '../api';
import { useAuth } from '../hooks/useAuth';
import { useToast } from '../hooks/useToast';
import { formatRelative } from '../utils';
import { formatDateTime } from './device/deviceInsights';
import { DocsLink } from './DocsLink';
import { MdiIcon } from './MdiIcon';
import { Button, Card, ConfirmModal, EmptyState, IconButton, Input, LoadError, Modal, Notice, SkeletonTable, Textarea } from './ui';
import styles from './SharedAddresses.module.css';

const HOLDERS_SHOWN = 4;
const ADDRESSES_SHOWN = 6;

function useSaved() {
  const queryClient = useQueryClient();
  return () => {
    void queryClient.invalidateQueries({ queryKey: ['shared-addresses'] });
    // Published services are named after them
    void queryClient.invalidateQueries({ queryKey: ['ids', 'services'] });
  };
}

/** Load balancer, failover and cluster addresses, and which host has them at the moment. */
export function SharedAddressesCard() {
  const isAdmin = useAuth().role === 'admin';
  return isAdmin ? <SharedAddressList /> : null;
}

function SharedAddressList() {
  const toast = useToast();
  const saved = useSaved();
  const { data: entries, isLoading, error, refetch } = useQuery({ queryKey: ['shared-addresses'], queryFn: api.getSharedAddresses, refetchInterval: 30_000 });
  const [editing, setEditing] = useState<SharedAddressDto | 'new' | null>(null);
  const [deleting, setDeleting] = useState<SharedAddressDto | null>(null);
  const deleteMut = useMutation({
    mutationFn: (id: string) => api.deleteSharedAddress(id),
    onSuccess: () => {
      saved();
      setDeleting(null);
      toast.success('Shared address deleted');
    },
  });

  return (
    <Card
      title="Shared addresses"
      actions={<>
        <DocsLink page="settings.md#shared-addresses" topic="shared addresses" />
        <Button size="small" onClick={() => setEditing('new')}><MdiIcon path={mdiPlus} size={14} /> Add address</Button>
      </>}
    >
      <p className={styles.description}>
        Addresses that move between hosts on purpose: load balancers, failover pairs, clusters. MikroNet doesn't
        report them as duplicate or spoofed, and doesn't take one for a client's own address.
      </p>
      {isLoading ? <SkeletonTable cols={3} rows={2} /> : error && !entries ? (
        <LoadError what="shared addresses" error={error} onRetry={() => void refetch()} />
      ) : !entries?.length ? (
        <EmptyState compact icon={<MdiIcon path={mdiIpNetworkOutline} size={32} />} title="No shared addresses"
          description="Add one if several of your hosts take turns with an address." />
      ) : (
        <ul className={styles.list}>
          {entries.map(e => (
            <li key={e.id} className={styles.entry}>
              <div className={styles.info}>
                <div className={styles.name}>{e.name}</div>
                <div className={`mono ${styles.addresses}`}>{addressesText(e)}</div>
                <Holders entry={e} />
              </div>
              <div className={styles.actions}>
                <IconButton icon={mdiPencil} label={`Edit ${e.name}`} onClick={() => setEditing(e)} />
                <IconButton icon={mdiDelete} label={`Delete ${e.name}`} danger onClick={() => { deleteMut.reset(); setDeleting(e); }} />
              </div>
            </li>
          ))}
        </ul>
      )}
      {editing !== null && <SharedAddressModal entry={editing === 'new' ? null : editing} onClose={() => setEditing(null)} />}
      <ConfirmModal
        open={deleting !== null}
        title="Delete shared address?"
        confirmLabel="Delete shared address"
        pending={deleteMut.isPending}
        error={deleteMut.isError ? errorMessage(deleteMut.error) : undefined}
        onConfirm={() => deleting && deleteMut.mutate(deleting.id)}
        onClose={() => setDeleting(null)}
      >
        The addresses of &ldquo;{deleting?.name}&rdquo; are watched for conflicts and spoofing again, so they can raise alerts when they move.
      </ConfirmModal>
    </Card>
  );
}

/** The first few; the edit dialog has them all. */
function addressesText({ addresses }: SharedAddressDto): string {
  const more = addresses.length - ADDRESSES_SHOWN;
  return addresses.slice(0, ADDRESSES_SHOWN).join(', ') + (more > 0 ? ` +${more} more` : '');
}

function Holders({ entry }: { entry: SharedAddressDto }) {
  const [all, setAll] = useState(false);
  const { holders } = entry;
  const unlisted = entry.holderCount - holders.length;
  if (holders.length === 0) return <div className={styles.holder}>No known host. One appears here once a router sees the address in use.</div>;
  return (
    <>
      <ul className={styles.list} aria-label={`Hosts of ${entry.name}`}>
        {holders.slice(0, all ? undefined : HOLDERS_SHOWN).map(h => {
          const name = h.clientName ?? <span className="mono">{h.mac}</span>;
          return (
            <li key={h.ip} className={styles.holder}>
              <span className="mono">{h.ip}</span> {h.isCurrent ? 'is on' : 'was on'}{' '}
              {h.clientId !== null ? <Link to={`/clients?client=${h.clientId}`}>{name}</Link> : name}
              {!h.isCurrent && <span title={formatDateTime(h.lastSeenAt)}>, {formatRelative(h.lastSeenAt)}</span>}
            </li>
          );
        })}
      </ul>
      {all && unlisted > 0 && <div className={styles.holder}>and {unlisted} more not listed</div>}
      {holders.length > HOLDERS_SHOWN && (
        <button type="button" className={styles.more} aria-expanded={all} onClick={() => setAll(!all)}>
          {all ? 'Show fewer' : `Show ${unlisted > 0 ? `${holders.length} of ${entry.holderCount}` : `all ${holders.length}`} addresses`}
        </button>
      )}
    </>
  );
}

function SharedAddressModal({ entry, onClose }: { entry: SharedAddressDto | null; onClose: () => void }) {
  const toast = useToast();
  const saved = useSaved();
  const [name, setName] = useState(entry?.name ?? '');
  const [addresses, setAddresses] = useState(entry?.addresses.join('\n') ?? '');
  // Not at spaces: a range can be written with some around its dash
  const list = addresses.split(/[\n,]+/).map(a => a.trim()).filter(Boolean);
  const mut = useMutation({
    mutationFn: () => {
      const dto = { name: name.trim(), addresses: list };
      return entry ? api.updateSharedAddress(entry.id, dto) : api.createSharedAddress(dto);
    },
    onSuccess: () => {
      saved();
      toast.success(entry ? 'Shared address saved' : 'Shared address added');
      onClose();
    },
  });
  const fieldError = (field: string) => mut.error instanceof ApiError && mut.error.field === field ? mut.error.message : undefined;
  const otherError = mut.error && !fieldError('name') && !fieldError('addresses') ? errorMessage(mut.error) : null;
  const canSave = !!name.trim() && list.length > 0 && !mut.isPending;

  function submit(e: FormEvent) {
    e.preventDefault();
    if (canSave) mut.mutate();
  }

  return (
    <Modal
      open
      onClose={onClose}
      title={entry ? 'Edit shared address' : 'Add shared address'}
      footer={<>
        <Button variant="secondary" onClick={onClose}>Cancel</Button>
        <Button type="submit" form="shared-address" disabled={!canSave}>{mut.isPending ? 'Saving…' : entry ? 'Save' : 'Add address'}</Button>
      </>}
    >
      <form id="shared-address" className={styles.form} onSubmit={submit} noValidate>
        <Input label="Name" value={name} maxLength={100} placeholder="Kubernetes ingress" error={fieldError('name')}
          onChange={e => { setName(e.target.value); mut.reset(); }} />
        <Textarea label="Addresses" value={addresses} rows={4} placeholder={'10.0.0.192/27\n2001:db8::10'} error={fieldError('addresses')}
          hint="IPv4 or IPv6: single addresses, networks (10.0.0.192/27) or ranges (10.0.0.50-10.0.0.69), one per line."
          spellCheck={false} autoCapitalize="none"
          onChange={e => { setAddresses(e.target.value); mut.reset(); }} />
        {otherError && <Notice tone="error">{otherError}</Notice>}
      </form>
    </Modal>
  );
}
