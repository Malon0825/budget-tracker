<script lang="ts">
  // Receipt (PLAN §9A.3): opens straight into the camera; the photo is read by itself (ML Kit
  // + the vision chain, in Rust) into buckets to confirm. A photo from the gallery is the
  // second way in, typed or pasted text the last resort. Fields that failed a check are
  // marked with an icon and words, not colour alone. Nothing is saved until Save.
  import { onMount } from 'svelte';
  import { receiptDraft, saveReceipt, scanReceipt, quickAddView, inTauri, type ReceiptDraft, type Choice } from '../ipc';
  import { haptic } from '../haptics';

  interface Props {
    onback: () => void;
    onsaved: () => void;
  }
  let { onback, onsaved }: Props = $props();

  let text = $state('');
  let d = $state<ReceiptDraft | null>(null);
  let cats = $state<Choice[]>([]);
  let accounts = $state<Choice[]>([]);
  let account = $state<number | null>(null);
  let day = $state('');
  let edits = $state<{ categoryId: number | null; amountText: string }[]>([]);
  // Who read the figures ("rules" or a model) and what each step did, from a scan.
  let source = $state('rules');
  let steps = $state<string[]>([]);
  let scanning = $state(false);
  // The text box, out of the way until asked for.
  let byText = $state(false);
  let error = $state('');
  let saving = $state(false);

  const BAD: Record<string, string> = {
    total: "Couldn't find the total. Check the amounts below.",
    items: "The items don't add up to the total. One may be misread.",
    vat: "The VAT isn't 12% of the VATable sales.",
    change: 'Cash minus the total isn’t the change printed.',
    date: 'No usable date was read, so it’s set to today. Change it below if needed.',
    fuel: "The liters times the pump price don't come to the fuel amount.",
  };

  onMount(() => {
    quickAddView()
      .then((q) => {
        cats = q.categories;
        accounts = q.accounts;
        account = q.defaultAccount;
      })
      .catch((e) => (error = String(e)));
    // Camera first. Leaving it without a photo lands on the screen below.
    if (inTauri) scan('scan');
  });

  function useDraft(r: ReceiptDraft) {
    d = r;
    day = r.dateInput;
    edits = r.buckets.map((b) => ({ categoryId: b.categoryId, amountText: b.amountInput }));
    // The receipt's own payment line (GCash, Maya, cash) picks the account; the user can change it.
    if (r.accountId !== null && accounts.some((a) => a.id === r.accountId)) account = r.accountId;
  }

  async function scan(from: 'scan' | 'pick') {
    if (scanning) return;
    error = '';
    scanning = true;
    try {
      const s = await scanReceipt(from);
      if (!s.cancelled && s.draft) {
        text = s.text;
        source = s.source;
        steps = s.steps;
        useDraft(s.draft);
        haptic('ready');
      }
    } catch (e) {
      // No Play services scanner on this phone: the photo picker still works.
      error = String(e).includes('unavailable') && from === 'scan' ? 'The camera scanner isn\u2019t available here. Pick a photo instead.' : String(e);
      haptic('error');
    } finally {
      scanning = false;
    }
  }

  async function read() {
    error = '';
    source = 'rules';
    steps = [];
    try {
      useDraft(await receiptDraft(text));
    } catch (e) {
      error = String(e);
    }
  }

  // A picked category further along the row is scrolled into view, so it never looks unpicked.
  function showPicked(row: HTMLElement) {
    const on = row.querySelector<HTMLElement>('.sel');
    if (on) row.scrollLeft = on.offsetLeft - row.offsetLeft - (row.clientWidth - on.offsetWidth) / 2;
  }

  async function save() {
    if (!d || account === null || saving) return;
    if (edits.some((e) => e.categoryId === null)) {
      error = 'Pick a category for each line.';
      haptic('error');
      return;
    }
    saving = true;
    try {
      const corrected = day !== d.dateInput || edits.some((e, i) => e.categoryId !== d!.buckets[i]?.categoryId || e.amountText !== d!.buckets[i]?.amountInput);
      await saveReceipt({ text, merchant: d.merchant, accountId: account, buckets: edits.map((e) => ({ categoryId: e.categoryId as number, amountText: e.amountText })), tagKey: d.tagKey, date: day, source, corrected });
      haptic('success');
      onsaved();
    } catch (e) {
      error = String(e);
      haptic('error');
      saving = false;
    }
  }
</script>

<main class="page-push" aria-label="Receipt">
  <div class="scroll">
    <header class="head">
      <button class="glass press round" aria-label="Back" onclick={onback}>
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M15 18l-6-6 6-6"></path></svg>
      </button>
      <h1>Receipt</h1>
      <span class="round" aria-hidden="true"></span>
    </header>

    {#if !d}
      {#if byText}
        <section class="glass card">
          <div class="name">Type the receipt</div>
          <div class="muted s">One line per printed line; it gets the same checks as a photo.</div>
          <textarea rows="9" aria-label="Receipt text" bind:value={text} placeholder={'JOLLIBEE SM NORTH\n12/18/2026\nChickenjoy 2 @ 99.00 198.00\nTOTAL 198.00'}></textarea>
          <div class="actions">
            <button class="press ghost" onclick={() => (byText = false)}>Use a photo</button>
            <button class="press cta" disabled={!text.trim()} onclick={read}>Read it</button>
          </div>
        </section>
      {:else}
        <button class="glass press shoot" disabled={scanning} onclick={() => scan('scan')}>
          <span class="finder" class:busy={scanning} aria-hidden="true">
            <i></i><i></i><i></i><i></i>
            <svg width="54" height="54" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M3 8.5A1.5 1.5 0 0 1 4.5 7H7l1.5-2.5h7L17 7h2.5A1.5 1.5 0 0 1 21 8.5v9a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z"></path><circle cx="12" cy="12.7" r="3.6"></circle></svg>
          </span>
          <span class="go" role="status">{scanning ? 'Reading…' : 'Take a photo'}</span>
          <span class="muted s">{scanning ? 'Usually a second. A hard-to-read one can take over a minute.' : 'Read on this phone. You check it before anything is saved.'}</span>
        </button>
        <button class="press ghost wide" disabled={scanning} onclick={() => scan('pick')}>Import from photos</button>
        <button class="link" disabled={scanning} onclick={() => (byText = true)}>No photo? Type it instead</button>
      {/if}
    {:else}
      <section class="glass card">
        <div class="row"><div class="grow"><div class="name">{d.merchant}</div><div class="muted s">{d.date ?? 'No date found'}{d.discountText ? ` · discount ${d.discountText}` : ''}</div>{#if d.fuelText}<div class="muted s">{d.fuelText} · goes to the fuel log</div>{/if}</div><div class="amt num">{d.totalText}</div></div>
        {#each d.bad as b (b)}
          <div class="bad s" role="alert"><span aria-hidden="true">!</span>{BAD[b]}</div>
        {/each}
        {#if d.bad.length === 0}<div class="ok s"><span aria-hidden="true">✓</span>Totals check out.</div>{/if}
        {#if steps.length}<div class="muted s">{steps.join(' · ')}</div>{/if}
      </section>

      <section class="glass card">
        <label class="amtin">Date<input type="date" max={d.today} bind:value={day} /></label>
      </section>

      <h2 class="lbl">Where it goes</h2>
      {#each edits as e, i (i)}
        <section class="glass card">
          <div class="chips" role="radiogroup" aria-label="Category" use:showPicked>
            {#each cats as k (k.id)}<button role="radio" aria-checked={e.categoryId === k.id} class="chip press" class:sel={e.categoryId === k.id} onclick={() => (e.categoryId = k.id)}>{k.label}</button>{/each}
          </div>
          <label class="amtin">Amount ₱<input inputmode="decimal" bind:value={e.amountText} /></label>
        </section>
      {/each}

      {#if d.items.length}
        <h2 class="lbl">Items read</h2>
        <section class="glass card tight">
          {#each d.items as it (it.row)}
            <div class="row item"><span class="grow">{it.qty > 1 ? `${it.qty} × ` : ''}{it.name}</span><span class="num">{it.amountText}</span></div>
          {/each}
        </section>
      {/if}

      <section class="glass card">
        <div class="chips" role="radiogroup" aria-label="Paid from" use:showPicked>
          {#each accounts as a (a.id)}<button role="radio" aria-checked={account === a.id} class="chip press" class:sel={account === a.id} onclick={() => (account = a.id)}>{a.label}</button>{/each}
        </div>
        <div class="actions">
          <button class="press ghost" disabled={scanning || saving} onclick={() => scan('scan')}>{scanning ? 'Reading…' : steps.length ? 'Retake photo' : 'Take a photo'}</button>
          <button class="press cta" disabled={saving || scanning || account === null} onclick={save}>Save</button>
        </div>
      </section>
      <button class="link" disabled={scanning} onclick={() => { d = null; byText = true; }}>Misread? Fix the text</button>
    {/if}
    {#if error}<p class="err s" role="alert">{error}</p>{/if}
  </div>
</main>

<style>
  /* Over the dock: confirming a receipt is a task of its own, like Quick add. */
  main { position: absolute; inset: 0; z-index: 12; background: var(--bg); }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding: calc(var(--sat) + 16px) calc(var(--sar) + var(--gut)) calc(var(--sab) + 32px) calc(var(--sal) + var(--gut)); display: flex; flex-direction: column; gap: 10px; }
  .head { display: flex; align-items: center; justify-content: space-between; }
  h1 { margin: 0; font-size: 20px; font-weight: 800; letter-spacing: -.03em; }
  h2 { margin: 10px 4px 0; color: var(--ink-2); }
  .round { width: 44px; height: 44px; border-radius: 50%; border: 0; display: grid; place-items: center; cursor: pointer; color: var(--ink); }
  .card { border-radius: 18px; padding: 12px; display: flex; flex-direction: column; gap: 9px; }
  .card.tight { padding: 4px 12px; gap: 0; }
  .row { display: flex; align-items: center; gap: 10px; }
  .item { padding: 8px 0; font-size: 13px; border-top: 1px solid rgba(255,255,255,.06); }
  .item:first-child { border-top: 0; }
  .grow { flex: 1; min-width: 0; }
  .name { font-size: 14px; font-weight: 700; }
  .amt { font-size: 18px; font-weight: 800; }
  .muted { color: var(--ink-3); }
  .s { font-size: 11.5px; }
  .bad, .ok { display: flex; gap: 8px; align-items: center; }
  .bad { color: var(--watch); }
  .ok { color: var(--ok); }
  .bad span, .ok span { width: 16px; height: 16px; border-radius: 50%; display: grid; place-items: center; font-weight: 900; font-size: 10px; flex: none; }
  .bad span { background: var(--watch); color: var(--watch-ink); }
  .ok span { background: var(--ok); color: var(--ok-ink); }
  textarea { width: 100%; box-sizing: border-box; border: 0; border-radius: 12px; padding: 10px; background: rgba(255,255,255,.06); color: var(--ink); font: inherit; font-size: 13px; resize: vertical; }
  .chips { display: flex; gap: 6px; overflow-x: auto; scrollbar-width: none; }
  .chip { flex: none; height: 34px; padding: 0 12px; border: 0; border-radius: 999px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 12.5px; font-weight: 700; cursor: pointer; }
  .chip.sel { background: var(--ink); color: var(--bg); }
  .amtin { display: flex; align-items: center; gap: 8px; font-size: 13px; color: var(--ink-2); }
  .amtin input { flex: 1; min-width: 0; color-scheme: dark; height: 38px; border: 0; border-radius: 10px; padding: 0 10px; background: rgba(255,255,255,.06); color: var(--ink); font: inherit; font-size: 15px; font-weight: 700; }
  .actions { display: flex; justify-content: flex-end; gap: 8px; }
  .shoot { flex: 1; min-height: 340px; max-height: 520px; border: 0; border-radius: 28px; padding: 24px; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 12px; color: var(--ink); font: inherit; text-align: center; cursor: pointer; }
  .finder { position: relative; width: min(56vw, 210px); aspect-ratio: 3 / 4; display: grid; place-items: center; color: var(--ink-2); }
  .finder i { position: absolute; width: 30px; height: 30px; border: 3px solid var(--action); }
  .finder i:nth-child(1) { left: 0; top: 0; border-right: 0; border-bottom: 0; border-top-left-radius: 14px; }
  .finder i:nth-child(2) { right: 0; top: 0; border-left: 0; border-bottom: 0; border-top-right-radius: 14px; }
  .finder i:nth-child(3) { left: 0; bottom: 0; border-right: 0; border-top: 0; border-bottom-left-radius: 14px; }
  .finder i:nth-child(4) { right: 0; bottom: 0; border-left: 0; border-top: 0; border-bottom-right-radius: 14px; }
  .finder.busy { animation: reading 1.4s ease-in-out infinite alternate; }
  @keyframes reading { from { opacity: 1; } to { opacity: .45; } }
  .go { margin-top: 8px; height: 50px; padding: 0 30px; border-radius: 16px; display: grid; place-items: center; background: var(--action); color: #fff; font-size: 16px; font-weight: 800; }
  .wide { width: 100%; height: 48px; flex: none; }
  .link { align-self: center; min-height: 44px; padding: 0 12px; border: 0; background: none; color: var(--ink-2); font: inherit; font-size: 12.5px; font-weight: 600; text-decoration: underline; text-underline-offset: 3px; cursor: pointer; }
  .ghost:disabled, .link:disabled { opacity: .5; }
  @media (prefers-reduced-motion: reduce) { .finder.busy { animation: none; } }
  .cta { height: 40px; padding: 0 18px; border: 0; border-radius: 12px; background: var(--action); color: #fff; font: inherit; font-size: 13px; font-weight: 800; cursor: pointer; }
  .cta:disabled { opacity: .5; }
  .ghost { height: 40px; padding: 0 14px; border: 0; border-radius: 12px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 13px; font-weight: 700; cursor: pointer; }
  .err { color: var(--over); }
</style>
