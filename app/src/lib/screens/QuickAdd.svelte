<script lang="ts">
  // Quick add (design/QuickAdd.dc.html). The keypad builds the typed text; Rust parses it,
  // formats it and judges where it lands (preview_spend). Nothing is saved until Save.
  import { onMount } from 'svelte';
  import { quickAddView, previewSpend, addExpense, addTransfer, addSideIncome, parseQuickText, type QuickAddView, type SpendPreview, type ShareChoice } from '../ipc';
  import { haptic } from '../haptics';
  import { STATUS_COLOR, STATUS_INK, pct } from '../status';
  import { logEvent } from '../diag';
  import { take, load } from '../warm';

  interface Props {
    onclose: () => void;
    /// `planEvent`: a side income was logged; Home shows its plan.
    onsaved: (planEvent?: number) => void;
    /** A phrase typed in the assistant chat, read into the form on open. */
    initialPhrase?: string | null;
    /** A category tile tapped on Today. */
    initialCategory?: number | null;
    /** Goals' payday button: a transfer to the goal's account, for the user to check and save. */
    initialTransfer?: { to: number; amountText: string } | null;
    /** Opens the receipt screen instead. */
    onreceipt?: () => void;
  }
  let { onclose, onsaved, initialPhrase = null, initialCategory = null, initialTransfer = null, onreceipt }: Props = $props();

  // A category picked from outside (a Today tile, a typed phrase) may sit off the right edge
  // of the chip row: bring it into view.
  let catRow = $state<HTMLElement | null>(null);
  $effect(() => {
    if (cat === null || !catRow) return;
    const el = catRow.querySelector<HTMLElement>('.chip.sel');
    el?.scrollIntoView({ inline: 'nearest', block: 'nearest' });
  });

  let view = $state<QuickAddView | null>(null);
  let typed = $state('');
  let cat = $state<number | null>(null);
  let account = $state<number | null>(null);
  let share = $state<ShareChoice>('mine');
  let tagOn = $state(false);
  let preview = $state<SpendPreview | null>(null);
  let saving = $state(false);
  let error = $state('');
  // Transfer mode: money moved between my accounts, e.g. paying a card (§4B.1). Not spending.
  let mode = $state<'expense' | 'transfer' | 'income'>('expense');
  let transfer = $derived(mode === 'transfer');
  let income = $derived(mode === 'income');
  const NEXT_MODE = { expense: 'transfer', transfer: 'income', income: 'expense' } as const;
  const MODE_TITLE = { expense: 'Add expense', transfer: 'Transfer', income: 'Side income' } as const;
  let incomeKind = $state<'commission' | 'freelance' | 'other'>('commission');
  let incomeNote = $state('');
  // Typed phrase ("milk tea 120 gcash split"), read by rules in Rust; fills the form only.
  let typing = $state(false);
  let phrase = $state('');
  let note = $state('');
  // What the phrase filled in, to log the owner's corrections at save (§9C) and to say which
  // fields the assistant suggested.
  let parsed = $state<{ categoryId: number | null; amountText: string; share: ShareChoice; accountId: number | null; byModel: string[] } | null>(null);
  async function readPhrase() {
    if (!phrase.trim()) return;
    try {
      const r = await parseQuickText(phrase);
      parsed = { categoryId: r.categoryId, amountText: r.amountText, share: r.share, accountId: r.accountId, byModel: r.byModel };
      if (r.amountText) typed = r.amountText;
      if (r.categoryId !== null) {
        cat = r.categoryId;
        if (view && !view.categories.some((k) => k.id === r.categoryId)) view.categories = [{ id: r.categoryId, label: r.categoryLabel ?? 'Picked' }, ...view.categories];
      }
      if (r.accountId !== null) account = r.accountId;
      share = r.share;
      if (r.litersText) fuel.litersText = r.litersText;
      note = r.note;
      typing = false;
    } catch (e) {
      error = String(e);
    }
  }
  let toAccount = $state<number | null>(null);
  let place = $state('');
  // Fuel details (§4A.4) and online order details (§4A.5): optional, shown on demand.
  let fuel = $state({ litersText: '', odometerText: '', fullTank: false });
  let online = $state(false);
  let order = $state({ platformId: 0, shippingText: '', discountText: '' });
  let pay = $state<'now' | 'cod' | 'later'>('now');
  let later = $state({ installmentText: '', term: 3 });
  let isFuel = $derived(view?.fuelCategory != null && cat === view.fuelCategory);
  let detailsOpen = $derived(!transfer && !income && (isFuel || online || (tagOn && view?.tag?.key === 'weekend_outing')));

  const SHARE_LABEL: Record<ShareChoice, string> = { mine: 'Mine', split: 'Split 50/50', partner: 'Hers' };
  const SHARE_NOTE: Record<ShareChoice, string> = {
    mine: 'All yours',
    split: 'Split 50/50 · half counts in your budget',
    partner: 'Hers · not counted in your budget',
  };
  const NEXT: Record<ShareChoice, ShareChoice> = { mine: 'split', split: 'partner', partner: 'mine' };

  // Fetched as the sheet was asked for (warm.ts); set before the first paint when it is here.
  const first = take<QuickAddView>('quick');
  if (first) fill(first);
  onMount(async () => {
    try {
      if (!first) fill(await load('quick', quickAddView));
      if (initialPhrase) {
        phrase = initialPhrase;
        await readPhrase();
      }
    } catch (e) {
      error = String(e);
    }
  });

  function fill(v: QuickAddView) {
      view = v;
      cat = initialCategory ?? v.categories[0]?.id ?? null;
      account = v.defaultAccount;
      tagOn = v.tag !== null;
      order.platformId = v.platforms[0]?.id ?? 0;
      toAccount = v.allAccounts.find((a) => a.id !== v.defaultAccount)?.id ?? null;
      if (initialTransfer) {
        mode = 'transfer';
        typed = initialTransfer.amountText;
        toAccount = initialTransfer.to;
        if (account === toAccount) account = v.allAccounts.find((a) => a.id !== toAccount)?.id ?? null;
      }
  }

  $effect(() => {
    const t = typed;
    const s = share;
    void mode;
    previewSpend(t, s)
      .then((p) => {
        // A slower answer for an amount already typed over.
        if (t !== typed || s !== share) return;
        preview = p;
        warnOnce();
      })
      .catch(() => {});
  });

  // One warning per sheet (§6B.3), when this spend is what takes today over: not on a day
  // that was over already, and not for a transfer or income. It waits for a pause in the
  // typing, so passing through a big amount stays quiet and it never lands on a key's tick.
  let warned = false;
  let warnTimer: number | undefined;
  function warnOnce() {
    clearTimeout(warnTimer);
    const p = preview;
    const red = p?.status.key === 'over' || p?.status.key === 'act';
    if (!p || !red || warned || mode !== 'expense' || p.baseBp * 100 > p.budgetBp * 115) return;
    warnTimer = window.setTimeout(() => {
      warned = true;
      haptic('warning');
    }, 350);
  }
  onMount(() => () => clearTimeout(warnTimer));

  function press(k: string) {
    const before = typed;
    if (k === 'del') typed = typed.slice(0, -1);
    else if (typed.length < 9 && !(typed === '' && (k === '0' || k === '00'))) typed += k;
    // A key that did nothing (a leading 0, a full field) stays silent.
    if (typed !== before) haptic('key');
  }

  function cycleAccount() {
    const list = transfer ? view?.allAccounts : view?.accounts;
    if (!list || list.length === 0) return;
    const i = list.findIndex((a) => a.id === account);
    account = list[(i + 1) % list.length].id;
    if (account === toAccount) toAccount = list.find((a) => a.id !== account)?.id ?? null;
  }

  async function save() {
    if (!preview?.valid || account === null || saving) return;
    if (transfer ? toAccount === null : !income && cat === null) return;
    saving = true;
    clearTimeout(warnTimer);
    error = '';
    try {
      if (income) {
        const ev = await addSideIncome(typed, account, incomeKind, incomeNote.trim() || null);
        haptic('success');
        onsaved(ev);
        return;
      } else if (transfer && toAccount !== null) {
        await addTransfer(typed, account, toAccount);
      } else if (cat !== null) {
        if (parsed) {
          const p = parsed;
          const changed = [
            p.categoryId !== null && p.categoryId !== cat ? 'category' : null,
            p.amountText && p.amountText !== typed ? 'amount' : null,
            p.share !== share ? 'share' : null,
            p.accountId !== null && p.accountId !== account ? 'account' : null,
          ].filter((x): x is string => x !== null);
          logEvent({
            feature: 'quick_add',
            stage: 'typed_phrase_saved',
            status: changed.length ? 'user_corrected' : 'ok',
            data: { changed, byModel: p.byModel, modelFieldChanged: changed.some((f) => p.byModel.includes(f)) },
            text: { phrase, before: { categoryId: p.categoryId, amount: p.amountText, share: p.share }, after: { categoryId: cat, amount: typed, share } },
          });
        }
        const weekend = tagOn && view?.tag?.key === 'weekend_outing';
        await addExpense({
          amountText: typed,
          categoryId: cat,
          accountId: account,
          share,
          note: note.trim() || null,
          tagKey: tagOn ? view?.tag?.key : null,
          place: weekend && place.trim() ? place.trim() : null,
          fuel: isFuel && (fuel.litersText.trim() || fuel.odometerText.trim() || fuel.fullTank) ? fuel : null,
          online: online && order.platformId
            ? { ...order, cod: pay === 'cod', bnpl: pay === 'later' ? { installmentText: later.installmentText, term: later.term } : null }
            : null,
        });
      }
      haptic('success');
      onsaved();
    } catch (e) {
      error = String(e);
      haptic('error');
      saving = false;
    }
  }

  const KEYS = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '00', '0', 'del'];
  let accountName = $derived(view?.allAccounts.find((a) => a.id === account)?.label ?? '');
  let c = $derived(preview ? STATUS_COLOR[preview.status.key] : STATUS_COLOR.learn);
</script>

<div class="sheet-wrap page-sheet" role="dialog" aria-modal="true" aria-label="Add expense">
  <div aria-hidden="true" class="glow glow-soft" style="--g:{c}"></div>
  <div class="sheetc">
    <header class="head">
      <button class="glass press round" aria-label="Close" onclick={onclose}>
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6 6 18"></path></svg>
      </button>
      <div class="title">
        <button class="t1 tbtn" onclick={() => (mode = NEXT_MODE[mode])} aria-label="Switch to {MODE_TITLE[NEXT_MODE[mode]]}">{MODE_TITLE[mode]} <span aria-hidden="true">⇄</span></button>
        <button class="t2 tbtn" onclick={cycleAccount} aria-label="Change account">{view?.whenLabel ?? ''} · {transfer ? 'from ' : income ? 'into ' : ''}{accountName}</button>
      </div>
      {#if transfer || income}
        <span class="pillbtn ghostpill" aria-hidden="true"></span>
      {:else}
        <button class="glass press pillbtn" onclick={() => (share = NEXT[share])}>{SHARE_LABEL[share]}</button>
      {/if}
    </header>

    <div class="mid scrolly">
    {#if view?.tag && !transfer && !income}
      <button class="tagrow press" class:on={tagOn} onclick={() => (tagOn = !tagOn)} aria-pressed={tagOn}>
        <span class="tagdot" aria-hidden="true">{tagOn ? '✓' : '+'}</span>
        <span>{view.tag.label} today</span>
      </button>
    {/if}

    {#if mode === 'expense'}
      {#if typing}
        <form class="typerow" onsubmit={(e) => { e.preventDefault(); readPhrase(); }}>
          <input aria-label="Type it" placeholder="milk tea 120 gcash split" bind:value={phrase} />
          <button class="press chip" type="submit">Fill in</button>
        </form>
      {:else}
        <div class="alts">
          {#if onreceipt}<button class="press typebtn" onclick={onreceipt}>📷 Scan receipt</button>{/if}
          <button class="press typebtn" onclick={() => (typing = true)}>⌨ Type it instead{note ? ` · ${note}` : ''}</button>
        </div>
        {#if parsed?.byModel.length}<p class="suggested">Suggested by the assistant: {parsed.byModel.join(', ')}. Check before saving.</p>{/if}
      {/if}
    {/if}

    <div class="amount">
      <div class="num big">{preview?.amountText ?? '₱0'}</div>
      <div class="note">{transfer ? 'Not spending · records money moved between your accounts' : income ? 'Half goes up the ladder to your goal' : SHARE_NOTE[share]}</div>
    </div>

    {#if income}
      <div class="chips" role="radiogroup" aria-label="Income type">
        {#each [['commission', 'Commission'], ['freelance', 'Freelance'], ['other', 'Other']] as [k, lab] (k)}
          <button role="radio" aria-checked={incomeKind === k} class="press chip" class:sel={incomeKind === k} onclick={() => (incomeKind = k as typeof incomeKind)}>{lab}</button>
        {/each}
      </div>
      <section class="glass details">
        <label class="drow">Note<input placeholder="e.g. USD 35 @ 57.17" bind:value={incomeNote} /></label>
      </section>
    {:else if transfer}
      <div class="chips" role="radiogroup" aria-label="To account">
        {#each view?.allAccounts.filter((a) => a.id !== account) ?? [] as a (a.id)}
          <button role="radio" aria-checked={toAccount === a.id} class="press chip" class:sel={toAccount === a.id} onclick={() => (toAccount = a.id)}>To {a.label}</button>
        {/each}
      </div>
    {:else}
    <div class="chips" role="radiogroup" aria-label="Category" bind:this={catRow}>
      {#each view?.categories ?? [] as k (k.id)}
        <button role="radio" aria-checked={cat === k.id} class="press chip" class:sel={cat === k.id} onclick={() => (cat = k.id)}>{k.label}</button>
      {/each}
      <button class="press chip online" class:sel={online} aria-pressed={online} onclick={() => (online = !online)}>Online order</button>
    </div>
    {/if}

    {#if detailsOpen}
      <section class="glass details">
        {#if tagOn && view?.tag?.key === 'weekend_outing'}
          <label class="drow">Where<input placeholder="SM, Ayala…" bind:value={place} /></label>
        {/if}
        {#if isFuel}
          <div class="dgrid">
            <label>Liters<input inputmode="decimal" placeholder="2.9" bind:value={fuel.litersText} /></label>
            <label>Odometer km<input inputmode="numeric" placeholder="18,450" bind:value={fuel.odometerText} /></label>
            <label class="dcheck"><input type="checkbox" bind:checked={fuel.fullTank} /> Full tank</label>
          </div>
        {/if}
        {#if online}
          <div class="chips wrap" role="radiogroup" aria-label="Platform">
            {#each view?.platforms ?? [] as p (p.id)}
              <button role="radio" aria-checked={order.platformId === p.id} class="press chip sm" class:sel={order.platformId === p.id} onclick={() => (order.platformId = p.id)}>{p.label}</button>
            {/each}
          </div>
          <div class="dgrid">
            <label>Shipping ₱<input inputmode="decimal" placeholder="0" bind:value={order.shippingText} /></label>
            <label>Voucher ₱<input inputmode="decimal" placeholder="0" bind:value={order.discountText} /></label>
          </div>
          <div class="chips wrap" role="radiogroup" aria-label="Payment">
            {#each [['now', 'Paid now'], ['cod', 'COD'], ['later', 'PayLater']] as [k, lab] (k)}
              <button role="radio" aria-checked={pay === k} class="press chip sm" class:sel={pay === k} onclick={() => (pay = k as typeof pay)}>{lab}</button>
            {/each}
          </div>
          {#if pay === 'cod'}<p class="dnote">Counted when it's delivered and paid; held back from safe to spend until then.</p>{/if}
          {#if pay === 'later'}
            <div class="dgrid">
              <label>Monthly ₱<input inputmode="decimal" placeholder="350" bind:value={later.installmentText} /></label>
              <label>Months<input type="number" min="1" max="36" bind:value={later.term} /></label>
            </div>
            <p class="dnote">Counts now in its category; the installments go on Loans.</p>
          {/if}
        {/if}
      </section>
    {/if}

    {#if preview && !transfer && !income && !detailsOpen}
      <section class="glass check" style="box-shadow:inset 0 0 0 1.5px {preview.valid ? c : 'rgba(255,255,255,.09)'},0 10px 30px rgba(0,0,0,.35)">
        <div class="row">
          <span class="ct">Before you save</span>
          <span class="tint badge" role="status" style="background-color:{c};color:{STATUS_INK[preview.status.key]}">{preview.status.icon} {preview.status.word}</span>
        </div>
        <div class="row line"><span>Today</span><span class="num">{preview.todayLine}</span></div>
        <div class="bar">
          <div class="glide lq lq-dark base" style="width:{pct(preview.baseBp)}"></div>
          <div class="tint ghost glide" style="width:{pct(preview.addBp)};background-color:{c}"></div>
        </div>
        <div class="tickwrap"><div class="tick" style="left:{pct(preview.budgetBp)}"></div></div>
        <p class="coach"><span>Coach · </span>{preview.coach}</p>
      </section>
    {/if}

    {#if error}<p class="err" role="alert">{error}</p>{/if}
    </div>

    <div class="keypad">
      {#each KEYS as k (k)}
        <button class="press key" aria-label={k === 'del' ? 'Delete' : k} onclick={() => press(k)}>{k === 'del' ? '⌫' : k}</button>
      {/each}
    </div>
    <button class="press save" disabled={!preview?.valid || saving || (transfer && toAccount === null)} onclick={save}>{transfer ? 'Record transfer' : income ? 'Record income' : online && pay === 'cod' ? 'Save COD order' : 'Save'} {preview?.valid ? preview.amountText : ''}</button>
  </div>
</div>

<style>
  .sheet-wrap { position: absolute; inset: 0; z-index: 30; background: var(--bg); overflow: hidden; }
  .glow { position: absolute; width: 360px; height: 360px; left: 15px; top: 60px; opacity: .2; transition: --g .9s ease; }
  .sheetc { position: absolute; inset: 0; padding: calc(var(--sat) + 12px) calc(var(--sar) + var(--gut)) calc(var(--sab) + 14px) calc(var(--sal) + var(--gut)); display: flex; flex-direction: column; gap: 10px; }
  :global(.page-sheet:not(.still)) > .sheetc > :global(*) { animation: m-through .5s var(--e-in) backwards; }
  .head { display: flex; align-items: center; justify-content: space-between; }
  /* Bleeds to the edges so chips and shadows aren't clipped at the gutter. */
  .mid { flex: 1; min-height: 0; overflow-y: auto; scrollbar-width: none; margin: 0 calc(var(--gut) * -1); padding: 2px var(--gut) 8px; display: flex; flex-direction: column; gap: 10px; }
  .mid::-webkit-scrollbar { display: none; }
  .mid > :global(*) { flex-shrink: 0; }
  .round { width: 40px; height: 40px; border-radius: 50%; border: 0; display: grid; place-items: center; cursor: pointer; }
  .title { display: flex; flex-direction: column; align-items: center; }
  .tbtn { min-height: 24px; background: none; border: 0; color: var(--ink); font-family: inherit; cursor: pointer; padding: 0; }
  .t1 span { font-size: 12px; opacity: .6; }
  .ghostpill { width: 40px; }
  .chip.online { box-shadow: inset 0 0 0 1px rgba(255,255,255,.14); }
  .chips.wrap { flex-wrap: wrap; margin: 0; padding: 0; }
  .chip.sm { height: 30px; font-size: 11.5px; }
  .details { border-radius: 20px; padding: 12px; display: flex; flex-direction: column; gap: 9px; }
  .dgrid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; align-items: end; }
  .details label { display: flex; flex-direction: column; gap: 4px; font-size: 11px; font-weight: 700; color: var(--ink-2); }
  .details label.drow { flex-direction: row; align-items: center; gap: 10px; }
  .details label.drow input { flex: 1; }
  .details label.dcheck { flex-direction: row; align-items: center; gap: 6px; height: 38px; }
  .details input { height: 38px; border: 0; border-radius: 12px; padding: 0 10px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 14px; font-weight: 700; min-width: 0; }
  .details input[type='checkbox'] { width: 18px; height: 18px; accent-color: var(--ok); }
  .alts { align-self: center; display: flex; gap: 4px; }
  .suggested { margin: -2px 0 0; align-self: center; font-size: 11px; font-weight: 700; color: var(--watch); text-align: center; }
  .typebtn { align-self: center; height: 34px; padding: 0 10px; border: 0; border-radius: 999px; background: none; color: rgba(244,244,246,.6); font: inherit; font-size: 11.5px; font-weight: 700; cursor: pointer; }
  .typerow { display: flex; gap: 6px; }
  .typerow input { flex: 1; height: 36px; border: 0; border-radius: 12px; padding: 0 10px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 14px; min-width: 0; }
  .dnote { margin: 0; font-size: 11.5px; color: var(--ink-2); }
  .t1 { font-size: 16px; font-weight: 800; }
  .t2 { font-size: 11.5px; color: rgba(244,244,246,.6); }
  .pillbtn { height: 40px; padding: 0 12px; border: 0; border-radius: 999px; font-size: 12px; font-weight: 800; cursor: pointer; }
  .tagrow { align-self: flex-start; display: flex; align-items: center; gap: 8px; height: 34px; padding: 0 12px 0 8px; border: 0; border-radius: 999px; background: rgba(255,255,255,.07); font-size: 12px; font-weight: 700; cursor: pointer; }
  .tagrow.on { background: rgba(200,242,125,.16); color: var(--win); }
  .tagdot { width: 20px; height: 20px; border-radius: 50%; display: grid; place-items: center; background: rgba(255,255,255,.1); font-size: 11px; }
  .amount { text-align: center; margin-top: 2px; }
  .big { font-size: 52px; font-weight: 800; line-height: 1.05; letter-spacing: -.04em; }
  .note { font-size: 12px; color: rgba(244,244,246,.6); margin-top: 2px; }
  .chips { display: flex; gap: 6px; overflow-x: auto; scrollbar-width: none; margin: 0 calc(var(--gut) * -1); padding: 0 var(--gut); }
  .chips::-webkit-scrollbar { display: none; }
  .chip { flex-shrink: 0; height: 34px; padding: 0 11px; border: 0; border-radius: 999px; font-size: 12px; font-weight: 700; white-space: nowrap; cursor: pointer; background: rgba(255,255,255,.07); color: var(--ink); }
  .chip.sel { background: var(--ink); color: #101014; }
  .check { border-radius: 22px; padding: 14px; animation: up .6s var(--spring) .3s backwards; }
  @keyframes up { from { transform: translateY(60px) scale(.96); opacity: 0; } }
  .row { display: flex; justify-content: space-between; align-items: center; }
  .ct { font-size: 13px; font-weight: 800; }
  .badge { font-size: 11.5px; font-weight: 800; padding: 5px 10px; border-radius: 999px; }
  .line { font-size: 11.5px; color: rgba(244,244,246,.7); margin-top: 10px; }
  .bar { position: relative; height: 12px; border-radius: 999px; background: rgba(255,255,255,.08); margin-top: 6px; display: flex; overflow: hidden; }
  .base { height: 100%; background: rgba(244,244,246,.55); }
  .ghost { height: 100%; background-image: repeating-linear-gradient(135deg, rgba(255,255,255,.35) 0 3px, transparent 3px 7px); }
  .tickwrap { position: relative; height: 0; }
  .tick { position: absolute; top: -16px; width: 2.5px; height: 20px; border-radius: 2px; background: #fff; }
  .coach { margin: 10px 0 0; font-size: 12.5px; line-height: 1.45; color: rgba(244,244,246,.9); }
  .coach span { color: var(--coach-soft); font-weight: 800; }
  .err { margin: 0; font-size: 12.5px; color: var(--ink-2); }
  .keypad { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 6px; }
  :global(html.kb) .keypad { display: none; }
  .key { height: clamp(36px, 5.6vh, 48px); border: 0; border-radius: 14px; display: grid; place-items: center; font-size: 20px; font-weight: 700; cursor: pointer; background: rgba(255,255,255,.06); color: var(--ink); }
  .save { flex: none; height: clamp(46px, 6.4vh, 54px); border: 0; border-radius: 18px; background: var(--action); color: #fff; display: flex; align-items: center; justify-content: center; font-size: 15px; font-weight: 800; box-shadow: 0 10px 24px rgba(255,106,43,.45); cursor: pointer; }
  .save:disabled { opacity: .5; }
  @media (max-height: 660px) { .big { font-size: 40px; } .mid { gap: 7px; } }
  /* Short and wide (a phone on its side): the form on the left, the keypad on the right. */
  @media (orientation: landscape) and (max-height: 520px) {
    .sheetc { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); grid-template-rows: auto minmax(0, 1fr) auto; gap: 8px 16px; }
    .head { grid-column: 1 / -1; }
    .mid { grid-row: 2 / 4; margin: 0; padding: 0 0 8px; }
    .mid .chips { margin: 0; padding: 0; }
    .keypad { align-self: end; }
  }
  @media (prefers-reduced-motion: reduce) { .glow { transition: none; } :global(.page-sheet:not(.still)) > .sheetc > :global(*), .check { animation: none; } }
</style>
