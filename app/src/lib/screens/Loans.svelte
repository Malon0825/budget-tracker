<script lang="ts">
  // Loans (design/Loans.dc.html). Burden and balances come from Rust (views::loans).
  // The payoff date with extra payments comes from reports::payoff.
  import Screen from '../components/Screen.svelte';
  import Cards from './Cards.svelte';
  import { loansView, addLoan, updateLoan, payInstallment, markLoanPaid, setBorrowed, payoffView, type LoansView, type PayoffView, type LoanInput } from '../ipc';
  import { haptic } from '../haptics';
  import { STATUS_COLOR, pct } from '../status';
  import { take, load } from '../warm';
  import { sharedAxis } from '../motion';

  // Fetched just before this page opened (warm.ts), so it arrives with its content.
  const first = take<LoansView>('loans');
  let v = $state<LoansView | null>(first);
  let fresh = first !== null;
  let view = $state<'loans' | 'cards'>('loans');
  let error = $state('');
  let tick = $state(0);
  // Payoff order with ₱2,000 extra a month; Reports lets the user try other amounts.
  const firstPay = take<PayoffView>('payoff');
  let pay = $state<PayoffView | null>(firstPay);
  let freshPay = firstPay !== null;
  let mode = $state<'Avalanche' | 'Snowball'>('Avalanche');
  let chosen = $derived(pay?.plans.find((p) => p.name === mode) ?? null);
  // One loan open at a time: pay, edit or close it (§10 Loans CRUD).
  let open = $state<number | null>(null);
  let payFrom = $state<number | null>(null);
  let payText = $state('');
  let editing = $state<{ lender: string; purpose: string; installmentText: string; dueDay: number; borrowedText: string } | null>(null);
  let closeArmed = $state(false);
  let adding = $state<LoanInput | null>(null);
  const KINDS: [string, string][] = [['cash', 'Cash loan'], ['product', 'Product loan'], ['bnpl', 'PayLater']];

  function toggle(id: number) {
    open = open === id ? null : id;
    editing = null;
    closeArmed = false;
    payText = '';
    payFrom = v?.payAccounts[0]?.id ?? null;
  }

  async function act(f: () => Promise<unknown>) {
    error = '';
    try {
      await f();
      haptic('success');
      editing = null;
      adding = null;
      closeArmed = false;
      payText = '';
      tick += 1;
    } catch (e) {
      error = String(e).replace(/^invalid input: /, '');
      haptic('error');
    }
  }

  $effect(() => {
    void tick;
    if (fresh) fresh = false;
    else load('loans', loansView).then((r) => (v = r)).catch((e) => (error = String(e)));
    if (freshPay) freshPay = false;
    else load('payoff', () => payoffView('2000')).then((r) => (pay = r)).catch(() => (pay = null));
  });

  // Gauge: a half circle from 0% (left) to 60% (right); zones at 20% and 36% (§5.3).
  const CX = 130, CY = 132, R = 104, MAX = 6000;
  function pt(bp: number): [number, number] {
    const a = Math.PI * (1 - Math.min(bp, MAX) / MAX);
    return [CX + R * Math.cos(a), CY - R * Math.sin(a)];
  }
  function arc(fromBp: number, toBp: number): string {
    const [x1, y1] = pt(fromBp);
    const [x2, y2] = pt(toBp);
    return `M${x1.toFixed(1)} ${y1.toFixed(1)} A${R} ${R} 0 0 1 ${x2.toFixed(1)} ${y2.toFixed(1)}`;
  }
  // Loans ↔ Cards are peers: shared axis X, Cards to the right (§6B.2).
  function setView(next: 'loans' | 'cards') {
    if (next !== view) sharedAxis(next === 'cards', next === 'cards' ? 'cards' : 'none', () => (view = next));
  }
</script>

<Screen label="Loans">
  <header class="head">
    <h1>Loans</h1>
    <div class="glass seg" role="tablist" aria-label="Loans or cards">
      <button role="tab" aria-selected={view === 'loans'} class:on={view === 'loans'} onclick={() => setView('loans')}>Loans</button>
      <button role="tab" aria-selected={view === 'cards'} class:on={view === 'cards'} onclick={() => setView('cards')}>Cards</button>
    </div>
  </header>

  {#if view === 'cards'}
    <Cards />
  {:else if error}
    <section class="glass card"><p class="muted">Couldn't load: {error}</p></section>
  {:else if v}
    <section class="glass card">
      <div class="row">
        <div><div class="t">Loan burden</div><div class="muted s">Monthly payments ÷ take-home</div></div>
        <span class="badge" style="background:{STATUS_COLOR[v.burdenStatus.key]}29;color:{STATUS_COLOR[v.burdenStatus.key]}">{v.burdenStatus.icon} {v.burdenStatus.word}</span>
      </div>
      <div class="gauge">
        <svg width="260" height="150" viewBox="0 0 260 150" role="img" aria-label="Loan burden {v.burdenText}, {v.burdenStatus.word}">
          <path d={arc(0, MAX)} fill="none" stroke="rgba(255,255,255,.08)" stroke-width="18" stroke-linecap="round"></path>
          <path d={arc(0, 2000)} fill="none" stroke="#34D399" stroke-opacity=".35" stroke-width="4"></path>
          <path d={arc(2000, 3600)} fill="none" stroke="#FFC046" stroke-opacity=".35" stroke-width="4"></path>
          <path d={arc(3600, MAX)} fill="none" stroke="#FF5C5C" stroke-opacity=".35" stroke-width="4"></path>
          {#if v.burdenBp > 0}
            <path class="gd" d={arc(0, Math.max(60, v.burdenBp))} fill="none" stroke={STATUS_COLOR[v.burdenStatus.key]} stroke-width="18" stroke-linecap="round"></path>
            <circle cx={pt(v.burdenBp)[0]} cy={pt(v.burdenBp)[1]} r="4.5" fill="#F4F4F6"></circle>
          {/if}
        </svg>
        <div class="gauge-text">
          <div class="num big">{v.hasLoans ? v.burdenText : '—'}</div>
          <div class="muted s">{v.paymentsLine}</div>
          <div class="muted xs">{v.splitLine}</div>
        </div>
      </div>
      <div class="legend">
        <span><i style="background:#34D399"></i>≤20% healthy</span>
        <span><i style="background:#FFC046"></i>20–36% watch</span>
        <span><i style="background:#FF5C5C"></i>&gt;36% over</span>
      </div>
    </section>

    {#if v.hasLoans}
      <section class="free">
        <div aria-hidden="true" class="free-shine"></div>
        <div class="rel free-top">
          <p class="lbl">★ Debt-free by</p>
          {#if chosen}
            <div class="modes" role="radiogroup" aria-label="Payoff order">
              {#each ['Avalanche', 'Snowball'] as const as m (m)}
                <button role="radio" aria-checked={mode === m} class:on={mode === m} onclick={() => (mode = m)}>{m}</button>
              {/each}
            </div>
          {/if}
        </div>
        {#if chosen}
          <div class="num rel free-date">{chosen.when ?? 'Not at this pace'}</div>
          <div class="rel free-sub">With ₱2,000 extra a month{chosen.savesText ? ` · ${chosen.savesText}` : ''}</div>
          <div class="rel free-alt">{mode === 'Avalanche' ? 'Dearest debt first' : 'Smallest debt first'}. Without extra, installments end {v.debtFreeText}.</div>
        {:else}
          <div class="num rel free-date">{v.debtFreeText}</div>
          <div class="rel free-sub">{v.debtFreeSub}</div>
        {/if}
      </section>

      <h2>Active loans</h2>
      {#each v.loans as l (l.id)}
        <div class="glass loan">
          <button class="loan-btn" aria-expanded={open === l.id} onclick={() => toggle(l.id)}>
            <div class="loan-row">
              <div class="mono">{l.mono}</div>
              <div class="grow min0"><div class="name">{l.name}</div><div class="muted s">{l.sub}</div></div>
              <div class="right"><div class="num amt">{l.left}</div><div class="muted xs">left</div></div>
            </div>
            <div class="track"><div class="gw glide lq fill" style="width:{pct(l.paidBp)}"></div></div>
            <div class="foot"><span>{l.paid}</span><span>{l.ends}</span></div>
          </button>
          {#if open === l.id}
            <div class="actions">
              {#if editing}
                <div class="grid3">
                  <label>From<input bind:value={editing.lender} /></label>
                  <label>For<input bind:value={editing.purpose} /></label>
                  <label>Due day<input type="number" min="1" max="31" bind:value={editing.dueDay} /></label>
                  <label>Installment ₱<input inputmode="decimal" bind:value={editing.installmentText} /></label>
                  <label class="span2">Amount borrowed ₱<input inputmode="decimal" placeholder="for the real rate" bind:value={editing.borrowedText} /></label>
                </div>
                <div class="btns">
                  <button class="press ghost" onclick={() => (editing = null)}>Cancel</button>
                  <button class="press cta" onclick={() => { const e = editing; if (e) act(async () => { await updateLoan(l.id, e.lender, e.purpose, e.installmentText, e.dueDay); if (e.borrowedText.trim()) await setBorrowed(l.id, e.borrowedText); }); }}>Save</button>
                </div>
              {:else}
                {#if l.rateText}<div class="muted s">Effective cost: {l.rateText}</div>{/if}
                <div class="chips" role="radiogroup" aria-label="Paid from">
                  {#each v.payAccounts as a (a.id)}
                    <button role="radio" aria-checked={payFrom === a.id} class="press chip" class:sel={payFrom === a.id} onclick={() => (payFrom = a.id)}>{a.label}</button>
                  {/each}
                </div>
                <div class="payrow">
                  <input inputmode="decimal" aria-label="Amount paid" placeholder={l.installment} bind:value={payText} />
                  <button class="press cta" disabled={payFrom === null} onclick={() => { if (payFrom !== null) { const from = payFrom; act(() => payInstallment(l.id, from, payText)); } }}>Paid {payText.trim() ? '' : l.installment}</button>
                </div>
                <div class="btns">
                  <button class="press ghost" onclick={() => (editing = { lender: l.lender, purpose: l.purpose, installmentText: l.installment, dueDay: l.dueDay, borrowedText: '' })}>Edit</button>
                  <button class="press ghost" class:armed={closeArmed} onclick={() => { if (closeArmed) act(() => markLoanPaid(l.id)); else { closeArmed = true; haptic('arm'); } }}>{closeArmed ? 'Tap again: paid off' : 'Mark paid off'}</button>
                </div>
              {/if}
            </div>
          {/if}
        </div>
      {/each}
    {:else}
      <section class="glass card"><p class="muted">No loans yet. Add one to see what's left and when it ends.</p></section>
    {/if}
    {#if error}<p class="err" role="alert">{error}</p>{/if}
    {#if adding}
      <section class="glass loan addform">
        <input class="namein" aria-label="Lender" placeholder="From (e.g. Home Credit)" bind:value={adding.lender} />
        <div class="chips" role="radiogroup" aria-label="Loan type">
          {#each KINDS as [k, lab] (k)}<button role="radio" aria-checked={adding.kind === k} class="press chip" class:sel={adding.kind === k} onclick={() => adding && (adding.kind = k)}>{lab}</button>{/each}
        </div>
        <div class="grid3">
          <label>For<input placeholder="Laptop" bind:value={adding.purpose} /></label>
          <label>Installment ₱<input inputmode="decimal" bind:value={adding.installmentText} /></label>
          <label>Due day<input type="number" min="1" max="31" bind:value={adding.dueDay} /></label>
          <label>Payments total<input type="number" min="1" bind:value={adding.term} /></label>
          <label>Still to pay<input type="number" min="1" bind:value={adding.left} /></label>
          <label class="check"><input type="checkbox" checked={adding.frequency === 'semi_monthly'} onchange={(e) => adding && (adding.frequency = e.currentTarget.checked ? 'semi_monthly' : 'monthly')} /> Every cutoff</label>
        </div>
        {#if adding.kind === 'product' && v.cards.length}
          <div class="chips" role="radiogroup" aria-label="On a card">
            <button role="radio" aria-checked={!adding.cardAccountId} class="press chip" class:sel={!adding.cardAccountId} onclick={() => adding && (adding.cardAccountId = null)}>Not on a card</button>
            {#each v.cards as k (k.id)}<button role="radio" aria-checked={adding.cardAccountId === k.id} class="press chip" class:sel={adding.cardAccountId === k.id} onclick={() => adding && (adding.cardAccountId = k.id)}>On {k.label}</button>{/each}
          </div>
        {/if}
        <div class="btns">
          <button class="press ghost" onclick={() => (adding = null)}>Cancel</button>
          <button class="press cta" onclick={() => { const a = adding; if (a) act(() => addLoan(a)); }}>Add loan</button>
        </div>
      </section>
    {:else}
      <button class="press addbtn" onclick={() => (adding = { kind: 'cash', lender: '', purpose: '', installmentText: '', frequency: 'monthly', dueDay: 15, term: 12, left: 12 })}>+ Add a loan</button>
    {/if}
  {/if}
</Screen>

<style>
  .head { display: flex; align-items: center; justify-content: space-between; }
  h1 { margin: 0; font-size: 28px; font-weight: 800; letter-spacing: -0.035em; }
  h2 { margin: 4px 0 0; font-size: 18px; font-weight: 700; letter-spacing: -0.02em; }
  .seg { display: flex; gap: 4px; padding: 4px; border-radius: 999px; }
  .seg button { height: 36px; padding: 0 14px; border: 0; border-radius: 999px; font-size: 13px; font-weight: 700; background: transparent; color: rgba(244,244,246,.7); }
  .seg button.on { background: var(--ink); color: #101014; font-weight: 800; }
  .card { border-radius: 28px; padding: 18px 18px 16px; }
  .row { display: flex; justify-content: space-between; align-items: center; }
  .t { font-size: 16px; font-weight: 700; }
  .s { font-size: 12px; }
  .xs { font-size: 11px; }
  .muted { color: var(--ink-3); }
  .badge { font-size: 11.5px; font-weight: 800; padding: 6px 10px; border-radius: 999px; }
  .gauge { position: relative; width: 260px; height: 150px; margin: 12px auto 0; }
  .gauge-text { position: absolute; left: 0; right: 0; top: 62px; text-align: center; }
  .big { font-size: 40px; font-weight: 800; line-height: 1; margin-bottom: 4px; }
  .legend { display: flex; justify-content: center; gap: 16px; font-size: 12px; color: rgba(244,244,246,.8); margin-top: 2px; }
  .legend span { display: flex; align-items: center; gap: 5px; }
  .legend i { width: 10px; height: 4px; border-radius: 2px; }
  .free { border-radius: 26px; padding: 16px; background: linear-gradient(140deg, #0A7F58, #0B6476 60%, #22408F); position: relative; overflow: hidden; color: #fff; }
  .free-shine { position: absolute; inset: 0; background: radial-gradient(90% 70% at 100% 0%, rgba(255,255,255,.25), transparent 60%); }
  .rel { position: relative; }
  .free .lbl { margin: 0; }
  .free-top { display: flex; justify-content: space-between; align-items: center; gap: 8px; min-height: 38px; }
  .free-alt { font-size: 12px; margin-top: 4px; color: rgba(255,255,255,.88); }
  .modes { display: flex; gap: 4px; padding: 4px; border-radius: 999px; background: rgba(0,0,0,.22); }
  .modes button { height: 34px; padding: 0 12px; border: 0; border-radius: 999px; background: transparent; color: #fff; font: inherit; font-size: 12px; font-weight: 700; cursor: pointer; }
  .modes button.on { background: #fff; color: #06372A; }
  .free-date { font-size: 34px; font-weight: 800; margin-top: 8px; }
  .free-sub { font-size: 13px; font-weight: 600; margin-top: 2px; }
  .loan { border-radius: 22px; padding: 14px 16px; }
  .loan-row { display: flex; align-items: center; gap: 12px; }
  .mono { width: 42px; height: 42px; border-radius: 14px; display: grid; place-items: center; font-size: 15px; font-weight: 800; background: rgba(255,255,255,.08); flex: none; }
  .grow { flex: 1; }
  .min0 { min-width: 0; }
  .name { font-size: 14.5px; font-weight: 700; display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; overflow-wrap: anywhere; }
  .right { text-align: right; }
  .amt { font-size: 15px; font-weight: 800; }
  .track { height: 8px; border-radius: 999px; background: rgba(255,255,255,.08); margin-top: 12px; overflow: hidden; }
  .fill { height: 100%; border-radius: 999px; background: var(--win); }
  .loan-btn { display: block; width: 100%; border: 0; background: none; color: inherit; font: inherit; text-align: left; padding: 0; cursor: pointer; }
  .actions { margin-top: 12px; padding-top: 12px; border-top: 1px solid rgba(255,255,255,.07); display: flex; flex-direction: column; gap: 9px; }
  .chips { display: flex; gap: 6px; flex-wrap: wrap; }
  .chip { height: 30px; padding: 0 10px; border: 0; border-radius: 999px; font-size: 12px; font-weight: 700; cursor: pointer; background: rgba(255,255,255,.07); color: var(--ink); }
  .chip.sel { background: var(--ink); color: #101014; }
  .payrow { display: flex; gap: 8px; }
  .payrow input { flex: 1; }
  .btns { display: flex; gap: 8px; justify-content: flex-end; }
  .grid3 { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; align-items: end; }
  .span2 { grid-column: span 2; }
  label { display: flex; flex-direction: column; gap: 4px; font-size: 11px; font-weight: 700; color: var(--ink-2); }
  label.check { flex-direction: row; align-items: center; gap: 6px; height: 40px; }
  input { height: 40px; border: 0; border-radius: 12px; padding: 0 10px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 14px; font-weight: 700; min-width: 0; }
  input[type='checkbox'] { width: 18px; height: 18px; accent-color: var(--ok); }
  .namein { font-size: 15px; font-weight: 800; }
  .addform { display: flex; flex-direction: column; gap: 9px; }
  .ghost { height: 38px; padding: 0 12px; border: 0; border-radius: 12px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 12.5px; font-weight: 800; cursor: pointer; }
  .ghost.armed { background: rgba(200,242,125,.16); color: var(--win); }
  .cta { height: 40px; padding: 0 16px; border: 0; border-radius: 12px; background: var(--action); color: #fff; font: inherit; font-size: 13px; font-weight: 800; cursor: pointer; white-space: nowrap; }
  .cta:disabled { opacity: .5; }
  .addbtn { height: 46px; border: 1.5px dashed rgba(255,255,255,.18); border-radius: 18px; background: none; color: var(--ink); font: inherit; font-size: 13px; font-weight: 800; cursor: pointer; }
  .err { margin: 0; font-size: 12.5px; color: var(--over); }
  .foot { display: flex; justify-content: space-between; font-size: 11.5px; color: rgba(244,244,246,.7); margin-top: 7px; }
</style>
