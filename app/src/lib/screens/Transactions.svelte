<script lang="ts">
  // Transactions (§6 screen 4): newest first, grouped by day, filter by group, delete.
  import { transactionsView, deleteTransaction, codDelivered, codCancelled, updateExpense, quickAddView, refundOrder, type TransactionsView, type TxRow, type Choice, type QuickAddView } from '../ipc';
  import { haptic } from '../haptics';
  import { take, load } from '../warm';
  import { nearEnd } from '../nearEnd';

  interface Props {
    onback: () => void;
    onchanged: () => void;
  }
  let { onback, onchanged }: Props = $props();

  const FILTERS: [string | null, string][] = [
    [null, 'All'], ['needs', 'Needs'], ['wants', 'Wants'], ['motorcycle', 'Motorcycle'],
    ['cash_loans', 'Cash loans'], ['product_loans', 'Product loans'], ['subscriptions', 'Subscriptions'],
  ];
  let filter = $state<string | null>(null);
  let accountFilter = $state<number | null>(null);
  let period = $state<number | null>(null);
  const PERIODS: [number | null, string][] = [[null, 'All time'], [1, 'Today'], [7, '7 days'], [30, '30 days']];
  // Inline editor for a plain expense.
  let editing = $state<{ id: number; amountText: string; categoryId: number; accountId: number; note: string } | null>(null);
  const quick = take<QuickAddView>('quick');
  let cats = $state<Choice[]>(quick?.categories ?? []);
  if (!quick) load('quick', quickAddView).then((q) => (cats = q.categories)).catch(() => {});

  let refunding = $state<{ orderId: number; amountText: string } | null>(null);
  async function doRefund() {
    const r = refunding;
    if (!r) return;
    try {
      await refundOrder(r.orderId, r.amountText);
      haptic('success');
      refunding = null;
      tick += 1;
      onchanged();
    } catch (err) {
      error = String(err).replace(/^invalid input: /, '');
      haptic('error');
    }
  }

  function startEdit(r: TxRow) {
    if (!r.editable || r.categoryId === null) return;
    armed = null;
    editing = { id: r.id, amountText: r.amountText, categoryId: r.categoryId, accountId: r.accountId, note: r.note };
    if (!cats.some((k) => k.id === r.categoryId)) cats = [{ id: r.categoryId, label: r.name.split(' · ')[0] }, ...cats];
  }

  async function saveEdit() {
    const e = editing;
    if (!e) return;
    try {
      await updateExpense(e.id, e.amountText, e.categoryId, e.accountId, e.note || null);
      haptic('success');
      editing = null;
      tick += 1;
      onchanged();
    } catch (err) {
      error = String(err).replace(/^invalid input: /, '');
      haptic('error');
    }
  }
  // Fetched just before this page opened (warm.ts), so it arrives with its content.
  const first = take<TransactionsView>('transactions');
  let v = $state<TransactionsView | null>(first);
  let fresh = first !== null;
  let armed = $state<number | null>(null);
  let tick = $state(0);
  // Days built so far.
  let shown = $state(8);
  let error = $state('');

  $effect(() => {
    void tick;
    const [f, a, p] = [filter, accountFilter, period];
    if (fresh) { fresh = false; return; }
    (f === null && a === null && p === null ? load('transactions', () => transactionsView(null, null, null)) : transactionsView(f, a, p))
      .then((r) => (v = r))
      .catch((e) => (error = String(e)));
  });

  async function cod(id: number, delivered: boolean) {
    try {
      await (delivered ? codDelivered(id) : codCancelled(id));
      haptic(delivered ? 'success' : 'remove');
      tick += 1;
      onchanged();
    } catch (e) {
      error = String(e);
      haptic('error');
    }
  }

  async function del(id: number) {
    if (armed !== id) {
      armed = id;
      haptic('arm');
      return;
    }
    try {
      await deleteTransaction(id);
      haptic('remove');
      armed = null;
      tick += 1;
      onchanged();
    } catch (e) {
      error = String(e);
      haptic('error');
    }
  }
</script>

<main class="page-push" aria-label="Transactions">
  <div class="scroll">
    <header class="head">
      <button class="glass press round" aria-label="Back" onclick={onback}>
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M15 5l-7 7 7 7"></path></svg>
      </button>
      <h1>Transactions</h1>
      <span class="round"></span>
    </header>
    <div class="chips" role="radiogroup" aria-label="Filter">
      {#each FILTERS as [k, label] (label)}
        <button role="radio" aria-checked={filter === k} class="press chip" class:sel={filter === k} onclick={() => (filter = k)}>{label}</button>
      {/each}
    </div>
    <div class="chips" role="radiogroup" aria-label="Period">
      {#each PERIODS as [k, label] (label)}
        <button role="radio" aria-checked={period === k} class="press chip sm" class:sel={period === k} onclick={() => (period = k)}>{label}</button>
      {/each}
      <span class="sep" aria-hidden="true"></span>
      <button role="radio" aria-checked={accountFilter === null} class="press chip sm" class:sel={accountFilter === null} onclick={() => (accountFilter = null)}>All accounts</button>
      {#each v?.accounts ?? [] as a (a.id)}
        <button role="radio" aria-checked={accountFilter === a.id} class="press chip sm" class:sel={accountFilter === a.id} onclick={() => (accountFilter = a.id)}>{a.label}</button>
      {/each}
    </div>
    {#if error}<p class="muted">{error}</p>{/if}
    {#if v && v.pendingCod.length > 0}
      <section class="day">
        <div class="dayhead"><span>Waiting for delivery (COD)</span></div>
        {#each v.pendingCod as o (o.id)}
          <div class="glass row">
            <div class="grow min0"><div class="name">{o.label}</div><div class="muted s">Counted when it arrives · held back from safe to spend</div></div>
            <div class="num amt">{o.amount}</div>
          </div>
          <div class="codbtns">
            <button class="press cbtn ok" onclick={() => cod(o.id, true)}>Delivered and paid</button>
            <button class="press cbtn" onclick={() => cod(o.id, false)}>Cancelled</button>
          </div>
        {/each}
      </section>
    {/if}
    {#if v}
      {#each v.days.slice(0, shown) as d, n (n)}
        <section class="day">
          <div class="dayhead"><span>{d.label}</span><span class="muted">{d.total}</span></div>
          {#each d.rows as r (r.id)}
            {#if editing?.id === r.id}
              <section class="glass editor">
                <div class="erow">
                  <input inputmode="decimal" aria-label="Amount" bind:value={editing.amountText} />
                  <input aria-label="Note" placeholder="Note" bind:value={editing.note} />
                </div>
                <div class="chips wrap" role="radiogroup" aria-label="Category">
                  {#each cats as k (k.id)}<button role="radio" aria-checked={editing.categoryId === k.id} class="press chip sm" class:sel={editing.categoryId === k.id} onclick={() => editing && (editing.categoryId = k.id)}>{k.label}</button>{/each}
                </div>
                <div class="chips wrap" role="radiogroup" aria-label="Account">
                  {#each v.accounts as a (a.id)}<button role="radio" aria-checked={editing.accountId === a.id} class="press chip sm" class:sel={editing.accountId === a.id} onclick={() => editing && (editing.accountId = a.id)}>{a.label}</button>{/each}
                </div>
                <div class="ebtns">
                  <button class="press cbtn" onclick={() => (editing = null)}>Cancel</button>
                  <button class="press cbtn save" onclick={saveEdit}>Save</button>
                </div>
              </section>
            {:else}
            <div class="glass row">
              <div class="time">{r.time}</div>
              <button class="grow min0 rowbtn" disabled={!r.editable} aria-label="Edit {r.name}" onclick={() => startEdit(r)}><div class="name">{r.name}</div><div class="muted s">{r.sub}</div></button>
              <div class="num amt" class:in={r.flow === 'in'}>{r.amount}</div>
              <button class="press del" class:armed={armed === r.id} aria-label={armed === r.id ? 'Tap again to delete' : 'Delete'} onclick={() => del(r.id)}>
                {armed === r.id ? 'Delete?' : '×'}
              </button>
            </div>
            {#if r.refundOrderId !== null}
              {#if refunding?.orderId === r.refundOrderId}
                <div class="codbtns">
                  <input class="refin" inputmode="decimal" aria-label="Refund amount" placeholder="All of it" bind:value={refunding.amountText} />
                  <button class="press cbtn" onclick={() => (refunding = null)}>Cancel</button>
                  <button class="press cbtn ok" onclick={doRefund}>Refunded</button>
                </div>
              {:else}
                <button class="press refund" onclick={() => (refunding = { orderId: r.refundOrderId ?? 0, amountText: '' })}>Refund or return…</button>
              {/if}
            {/if}
            {/if}
          {/each}
        </section>
      {:else}
        <p class="muted">Nothing here yet.</p>
      {/each}
      {#if shown < v.days.length}{#key shown}<div {@attach nearEnd(() => (shown += 8))}></div>{/key}{/if}
    {/if}
  </div>
</main>

<style>
  main { position: absolute; inset: 0; z-index: 6; background: var(--bg); }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding: calc(var(--sat) + 16px) calc(var(--sar) + var(--gut)) calc(var(--sab) + 130px) calc(var(--sal) + var(--gut)); display: flex; flex-direction: column; gap: 14px; }
  .head { display: flex; align-items: center; justify-content: space-between; }
  h1 { margin: 0; font-size: 20px; font-weight: 800; letter-spacing: -.03em; }
  .round { width: 44px; height: 44px; border-radius: 50%; border: 0; display: grid; place-items: center; cursor: pointer; }
  .chips { display: flex; gap: 6px; overflow-x: auto; scrollbar-width: none; margin: 0 -18px; padding: 0 18px; }
  .chips::-webkit-scrollbar { display: none; }
  .chip { flex-shrink: 0; height: 34px; padding: 0 12px; border: 0; border-radius: 999px; font-size: 12px; font-weight: 700; background: rgba(255,255,255,.07); color: var(--ink); cursor: pointer; }
  .chip.sel { background: var(--ink); color: #101014; }
  .day { display: flex; flex-direction: column; gap: 8px; }
  .dayhead { display: flex; justify-content: space-between; font-size: 13px; font-weight: 800; padding: 0 4px; }
  .row { border-radius: 18px; padding: 12px 10px 12px 14px; display: flex; align-items: center; gap: 10px; }
  .time { width: 58px; font-size: 11.5px; font-weight: 700; color: var(--ink-2); }
  .grow { flex: 1; }
  .min0 { min-width: 0; }
  .name { font-size: 14px; font-weight: 700; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; overflow-wrap: anywhere; }
  .muted { color: var(--ink-3); }
  .s { font-size: 11.5px; }
  .amt { font-size: 14.5px; font-weight: 800; }
  .amt.in { color: var(--win); }
  .del { min-width: 36px; height: 32px; border: 0; border-radius: 999px; background: rgba(255,255,255,.06); color: var(--ink-2); font-size: 14px; font-weight: 800; cursor: pointer; }
  .chip.sm { height: 30px; font-size: 11.5px; }
  .sep { flex-shrink: 0; width: 1px; height: 20px; align-self: center; background: rgba(255,255,255,.14); }
  .chips.wrap { flex-wrap: wrap; margin: 0; padding: 0; overflow: visible; }
  .rowbtn { border: 0; background: none; color: inherit; font: inherit; text-align: left; padding: 0; cursor: pointer; }
  .rowbtn:disabled { cursor: default; opacity: 1; }
  .editor { border-radius: 18px; padding: 12px; display: flex; flex-direction: column; gap: 9px; }
  .erow { display: grid; grid-template-columns: 1fr 1.4fr; gap: 8px; }
  .erow input { height: 40px; border: 0; border-radius: 12px; padding: 0 10px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 14px; font-weight: 700; min-width: 0; }
  .ebtns { display: flex; gap: 8px; justify-content: flex-end; }
  .cbtn.save { flex: none; padding: 0 18px; background: var(--action); color: #fff; }
  .refund { align-self: flex-end; height: 28px; padding: 0 10px; margin-top: -4px; border: 0; border-radius: 999px; background: none; color: var(--ink-2); font: inherit; font-size: 11.5px; font-weight: 700; cursor: pointer; }
  .refin { flex: 1.3; min-width: 0; height: 36px; border: 0; border-radius: 12px; padding: 0 10px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 13px; font-weight: 700; }
  .codbtns { display: flex; gap: 8px; margin-top: -2px; }
  .cbtn { flex: 1; height: 36px; border: 0; border-radius: 12px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 12.5px; font-weight: 800; cursor: pointer; }
  .cbtn.ok { background: rgba(52,211,153,.16); color: var(--ok); }
  .del.armed { background: rgba(255,255,255,.16); color: var(--ink); font-size: 11.5px; padding: 0 10px; }
</style>
