<script lang="ts">
  // Settings (PLAN §10 Phase 1): accounts, pay schedules, categories. Balances and amounts
  // come formatted from Rust; typed amounts go back as text for Rust to parse.
  import {
    settingsView, updateAccount, addAccount, archiveAccount, updateSchedule, setCategoryActive, allowNotifications, syncReminders, saveBill, removeBill, motoView, serviceDone, setServiceAmount, setRate, addPocket, removePocket, type MotoView,
    type SettingsView, type AccountRow, type ScheduleRow,
  } from '../ipc';
  import { haptic, type Feel } from '../haptics';
  import { STATUS_COLOR, STATUS_INK } from '../status';
  import { take, load } from '../warm';
  import ModelCard from '../components/ModelCard.svelte';
  import VoiceCard from '../components/VoiceCard.svelte';

  interface Props {
    onback: () => void;
    onchanged: () => void;
    ondiagnostics: () => void;
    onfiles: () => void;
  }
  let { onback, onchanged, ondiagnostics, onfiles }: Props = $props();

  // Fetched just before this page opened (warm.ts), so it arrives with its content.
  const first = take<SettingsView>('settings');
  let v = $state<SettingsView | null>(first);
  let fresh = first !== null;
  let error = $state('');
  let tick = $state(0);
  let openGroup = $state<string | null>(null);

  // One editor open at a time.
  let editAcc = $state<{ id: number | null; name: string; kind: string; purpose: string; insured: boolean; balanceText: string; rateText: string; pocketName: string; pocketTarget: string } | null>(null);
  let editPay = $state<{ id: number; startDay: number; endDay: number; amountText: string } | null>(null);
  let armed = $state<number | null>(null);
  let editBill = $state<{ id: number | null; name: string; categoryId: number; amountText: string; dueDay: number } | null>(null);

  const PURPOSE: Record<string, string> = { spending: 'Spending', bills: 'Bills', emergency: 'Emergency fund', sinking: 'Sinking fund', goal: 'Goal' };
  const KIND: Record<string, string> = { bank: 'Bank', ewallet: 'E-wallet', cash: 'Cash', savings: 'Savings' };

  const firstMoto = take<MotoView>('moto');
  let moto = $state<MotoView | null>(firstMoto);
  let freshMoto = firstMoto !== null;
  let costFor = $state<{ id: number; text: string } | null>(null);
  $effect(() => {
    void tick;
    if (freshMoto) { freshMoto = false; return; }
    load('moto', motoView).then((m) => (moto = m)).catch(() => {});
  });
  $effect(() => {
    void tick;
    if (fresh) { fresh = false; return; }
    load('settings', settingsView)
      .then((r) => (v = r))
      .catch((e) => (error = String(e)));
  });

  async function run(f: () => Promise<unknown>, feel: Feel | null = 'success') {
    error = '';
    try {
      await f();
      if (feel) haptic(feel);
      editAcc = null;
      editPay = null;
      editBill = null;
      armed = null;
      tick += 1;
      onchanged();
    } catch (e) {
      error = String(e).replace(/^invalid input: /, '');
      haptic('error');
    }
  }

  function startAcc(a: AccountRow) {
    editPay = null;
    editAcc = { id: a.id, name: a.name, kind: a.kind, purpose: a.purpose, insured: a.insured, balanceText: '', rateText: a.rateText ? a.rateText.split('%')[0] : '', pocketName: '', pocketTarget: '' };
  }
  function startPay(s: ScheduleRow) {
    editAcc = null;
    editPay = { id: s.id, startDay: s.startDay, endDay: s.endDay, amountText: s.amount.replace('₱', '') };
  }
  function saveAcc() {
    const e = editAcc;
    if (!e) return;
    run(async () => {
      if (e.id === null) {
        await addAccount(e.name, e.kind, e.purpose, e.insured, e.balanceText);
      } else {
        await updateAccount(e.id, e.name, e.purpose, e.insured);
        await setRate(e.id, e.rateText);
      }
    });
  }
  function archive(id: number) {
    if (armed !== id) {
      armed = id;
      haptic('arm');
      return;
    }
    run(() => archiveAccount(id), 'remove');
  }
</script>

<main class="page-push" aria-label="Settings">
  <div class="scroll">
    <header class="head">
      <button class="glass press round" aria-label="Back" onclick={onback}>
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M15 5l-7 7 7 7"></path></svg>
      </button>
      <h1>Settings</h1>
      <span class="round"></span>
    </header>
    {#if error}<p class="err" role="alert">{error}</p>{/if}

    {#if v}
      <h2 class="lbl">Accounts</h2>
      {#each v.accounts as a (a.id)}
        {#if editAcc?.id === a.id}
          {@render accEditor()}
        {:else}
          <button class="glass row press" onclick={() => startAcc(a)}>
            <div class="grow min0">
              <div class="name">{a.name}</div>
              <div class="muted s">{KIND[a.kind] ?? a.kind} · {PURPOSE[a.purpose] ?? a.purpose}{a.insured ? ' · insured' : ''}</div>
              {#if a.rateText}<div class="muted s" class:stale={a.rateStale}>{a.rateText}{a.rateStale ? ' · over 6 months old, check it' : ''}</div>{/if}
              {#if a.pockets.length}<div class="muted s">Pockets: {a.pockets.map((p) => p.target ? `${p.name} (${p.target})` : p.name).join(', ')}</div>{/if}
              {#if a.warn}<div class="warn s"><span aria-hidden="true">!</span> {a.warn}</div>{/if}
            </div>
            <div class="num amt">{a.balance}</div>
          </button>
        {/if}
      {/each}
      {#if editAcc?.id === null}
        {@render accEditor()}
      {:else}
        <button class="add press" onclick={() => { editPay = null; editAcc = { id: null, name: '', kind: 'bank', purpose: 'spending', insured: false, balanceText: '', rateText: '', pocketName: '', pocketTarget: '' }; }}>+ Add an account</button>
      {/if}

      <h2 class="lbl">Pay schedule</h2>
      {#each v.schedules as s (s.id)}
        {#if editPay?.id === s.id}
          <section class="glass card">
            <div class="name">{s.name}</div>
            <div class="grid3">
              <label>Day from<input type="number" min="1" max="31" bind:value={editPay.startDay} /></label>
              <label>to<input type="number" min="1" max="31" bind:value={editPay.endDay} /></label>
              <label>About ₱<input inputmode="decimal" bind:value={editPay.amountText} /></label>
            </div>
            <div class="actions">
              <button class="press ghost" onclick={() => (editPay = null)}>Cancel</button>
              <button class="press cta" onclick={() => { const e = editPay; if (e) run(() => updateSchedule(e.id, e.startDay, e.endDay, e.amountText)); }}>Save</button>
            </div>
          </section>
        {:else}
          <button class="glass row press" onclick={() => startPay(s)}>
            <div class="grow min0"><div class="name">{s.name}</div><div class="muted s">{s.line}</div></div>
            <span class="muted s">Edit</span>
          </button>
          {#if s.suggestion}
            <div class="glass row">
              <div class="grow min0 s">{s.suggestion}</div>
              <button class="press ghost" onclick={() => run(() => updateSchedule(s.id, s.suggestStart, s.suggestEnd, s.suggestAmount))}>Use it</button>
            </div>
          {/if}
        {/if}
      {:else}
        <p class="muted s">No pay schedule yet.</p>
      {/each}

      <h2 class="lbl">Bills</h2>
      {#each v.bills as b (b.id)}
        {#if editBill?.id === b.id}
          {@render billEditor()}
        {:else}
          <button class="glass row press" onclick={() => { editAcc = null; editPay = null; editBill = { id: b.id, name: b.name, categoryId: b.categoryId, amountText: b.amount, dueDay: b.dueDay }; }}>
            <div class="grow min0"><div class="name">{b.name}</div><div class="muted s">{b.line}</div></div>
            <span class="muted s">Edit</span>
          </button>
        {/if}
      {/each}
      {#each v.billSuggestions as sgt, n (n)}
        <div class="glass row">
          <div class="grow min0"><div class="name">{sgt.name}?</div><div class="muted s">Looks monthly: {sgt.line}</div></div>
          <button class="press ghost" onclick={() => run(() => saveBill(null, sgt.name, sgt.categoryId, sgt.amountText, sgt.dueDay))}>Add as bill</button>
        </div>
      {/each}
      {#if editBill?.id === null}
        {@render billEditor()}
      {:else}
        <button class="add press" onclick={() => { editAcc = null; editPay = null; editBill = { id: null, name: '', categoryId: v?.billCategories[0]?.id ?? 0, amountText: '', dueDay: 15 }; }}>+ Add a bill</button>
      {/if}

      {#if moto}
        <h2 class="lbl">{moto.name}</h2>
        <section class="glass card">
          <div class="muted s">{moto.odometerText}</div>
          {#each moto.services as sv (sv.id)}
            <div class="svc">
              <span class="svdot" style="background:{STATUS_COLOR[sv.status.key]};color:{STATUS_INK[sv.status.key]}" aria-label={sv.status.word}>{sv.status.icon}</span>
              <div class="grow min0">
                <div class="name">{sv.name}</div>
                <div class="muted s">{sv.dueText}</div>
                {#if sv.fundText}<div class="muted s">{sv.fundText}</div>{:else if sv.renewal}<button class="linkbtn" onclick={() => (costFor = { id: sv.id, text: '' })}>Add the yearly cost</button>{/if}
              </div>
              <button class="press ghost" onclick={() => run(() => serviceDone(sv.id))}>Done today</button>
            </div>
            {#if costFor?.id === sv.id}
              <div class="svc">
                <input class="grow" inputmode="decimal" aria-label="Yearly cost" placeholder="Yearly cost ₱" bind:value={costFor.text} />
                <button class="press cta" onclick={() => { const c = costFor; if (c) run(() => setServiceAmount(c.id, c.text)).then(() => (costFor = null)); }}>Save</button>
              </div>
            {/if}
          {/each}
        </section>
      {/if}

      <h2 class="lbl">Reminders</h2>
      <section class="glass card">
        <div class="name">Weekdays 6 PM · weekends 8 PM</div>
        <div class="muted s">Pickup run and outings, dues 3 days ahead, and a nudge when pay is late. Texts never show amounts.</div>
        <div class="muted s">Some phones (vivo, for one) stop an app fully when you clear it from recent apps: reminders and payment capture then stay off until you open Budget again. Lock it in recent apps to keep it.</div>
        <div class="actions">
          <button class="press cta" onclick={() => run(async () => { await allowNotifications(); await syncReminders(); }, null)}>Allow notifications</button>
        </div>
      </section>

      <ModelCard />

      <VoiceCard />

      <h2 class="lbl">Your data</h2>
      <button class="glass row press" onclick={onfiles}>
        <div class="grow min0"><div class="name">Backup & files</div><div class="muted s">Encrypted backup, restore, statements and spreadsheets</div></div>
        <span class="muted s">Open</span>
      </button>
      <button class="glass row press" onclick={ondiagnostics}>
        <div class="grow min0"><div class="name">Diagnostics</div><div class="muted s">Export the log of models, timings and errors, or clear it</div></div>
        <span class="muted s">Open</span>
      </button>

      <h2 class="lbl">Categories</h2>
      <p class="muted s note">Hidden categories stay in your history but leave the pickers.</p>
      {#each v.groups as g (g.key)}
        <section class="glass card tight">
          <button class="grouphead press" aria-expanded={openGroup === g.key} onclick={() => (openGroup = openGroup === g.key ? null : g.key)}>
            <span class="name">{g.name}</span>
            <span class="muted s">{g.categories.filter((k) => k.active).length} of {g.categories.length} {openGroup === g.key ? '▴' : '▾'}</span>
          </button>
          {#if openGroup === g.key}
            {#each g.categories as k (k.id)}
              <label class="cat">
                <span>{k.name}{#if k.kind !== 'n/a'}<span class="muted s"> · {k.kind}</span>{/if}</span>
                <input type="checkbox" checked={k.active} onchange={(e) => { const on = e.currentTarget.checked; run(() => setCategoryActive(k.id, on), on ? 'on' : 'off'); }} />
              </label>
            {/each}
          {/if}
        </section>
      {/each}
    {/if}
  </div>
</main>

{#snippet billEditor()}
  {#if editBill && v}
    <section class="glass card">
      <input class="nameinput" aria-label="Bill name" placeholder="Bill (e.g. Meralco)" bind:value={editBill.name} />
      <div class="chips" role="radiogroup" aria-label="Category">
        {#each v.billCategories as k (k.id)}<button role="radio" aria-checked={editBill.categoryId === k.id} class="chip press" class:sel={editBill.categoryId === k.id} onclick={() => editBill && (editBill.categoryId = k.id)}>{k.label}</button>{/each}
      </div>
      <div class="grid2">
        <label>Amount ₱<input inputmode="decimal" bind:value={editBill.amountText} /></label>
        <label>Due day<input type="number" min="1" max="31" bind:value={editBill.dueDay} /></label>
      </div>
      <div class="actions">
        {#if editBill.id !== null}
          {@const id = editBill.id}
          <button class="press ghost" class:armed={armed === id} onclick={() => { if (armed === id) run(() => removeBill(id), 'remove'); else { armed = id; haptic('arm'); } }}>{armed === id ? 'Tap again to remove' : 'Remove'}</button>
        {/if}
        <button class="press ghost" onclick={() => (editBill = null)}>Cancel</button>
        <button class="press cta" onclick={() => { const e = editBill; if (e) run(() => saveBill(e.id, e.name, e.categoryId, e.amountText, e.dueDay)); }}>Save</button>
      </div>
    </section>
  {/if}
{/snippet}

{#snippet accEditor()}
  {#if editAcc}
    <section class="glass card">
      <input class="nameinput" aria-label="Account name" placeholder="Account name" bind:value={editAcc.name} />
      {#if editAcc.id === null}
        <div class="chips" role="radiogroup" aria-label="Type">
          {#each Object.entries(KIND) as [k, l] (k)}<button role="radio" aria-checked={editAcc.kind === k} class="chip press" class:sel={editAcc.kind === k} onclick={() => editAcc && (editAcc.kind = k)}>{l}</button>{/each}
        </div>
      {/if}
      <div class="chips" role="radiogroup" aria-label="Used for">
        {#each Object.entries(PURPOSE) as [k, l] (k)}<button role="radio" aria-checked={editAcc.purpose === k} class="chip press" class:sel={editAcc.purpose === k} onclick={() => editAcc && (editAcc.purpose = k)}>{l}</button>{/each}
      </div>
      <div class="grid2">
        {#if editAcc.id === null}<label>Balance today ₱<input inputmode="decimal" placeholder="0" bind:value={editAcc.balanceText} /></label>{/if}
        <label class="check"><input type="checkbox" bind:checked={editAcc.insured} /> PDIC insured</label>
        {#if editAcc.id !== null}<label>Interest % a year<input inputmode="decimal" placeholder="e.g. 2.5" bind:value={editAcc.rateText} /></label>{/if}
      </div>
      {#if editAcc.id !== null}
        {@const acc = v?.accounts.find((x) => x.id === editAcc?.id)}
        {#each acc?.pockets ?? [] as p (p.id)}
          <div class="svc"><div class="grow min0 s">{p.name}{p.target ? ` · target ${p.target}` : ''}</div><button class="press ghost" onclick={() => run(() => removePocket(p.id), 'remove')}>Remove</button></div>
        {/each}
        <div class="grid2">
          <label>New pocket<input placeholder="Registration fund" bind:value={editAcc.pocketName} /></label>
          <label>Target ₱<input inputmode="decimal" placeholder="optional" bind:value={editAcc.pocketTarget} /></label>
        </div>
        <div class="actions"><button class="press ghost" onclick={() => { const e = editAcc; if (e && e.id !== null && e.pocketName.trim()) { const id = e.id; run(() => addPocket(id, e.pocketName, e.pocketTarget)); } }}>Add pocket</button></div>
      {/if}
      <div class="actions">
        {#if editAcc.id !== null}
          {@const id = editAcc.id}
          <button class="press ghost" class:armed={armed === id} onclick={() => archive(id)}>{armed === id ? 'Tap again to hide' : 'Hide account'}</button>
        {/if}
        <button class="press ghost" onclick={() => (editAcc = null)}>Cancel</button>
        <button class="press cta" onclick={saveAcc}>Save</button>
      </div>
    </section>
  {/if}
{/snippet}

<style>
  main { position: absolute; inset: 0; z-index: 6; background: var(--bg); }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding: calc(var(--sat) + 16px) calc(var(--sar) + var(--gut)) calc(var(--sab) + 130px) calc(var(--sal) + var(--gut)); display: flex; flex-direction: column; gap: 10px; }
  .head { display: flex; align-items: center; justify-content: space-between; }
  h1 { margin: 0; font-size: 20px; font-weight: 800; letter-spacing: -.03em; }
  h2 { margin: 10px 4px 0; color: var(--ink-2); }
  .round { width: 44px; height: 44px; border-radius: 50%; border: 0; display: grid; place-items: center; cursor: pointer; }
  .row { border: 0; color: var(--ink); font: inherit; text-align: left; border-radius: 18px; padding: 12px 14px; display: flex; align-items: center; gap: 10px; cursor: pointer; }
  .grow { flex: 1; }
  .min0 { min-width: 0; }
  .name { font-size: 14px; font-weight: 700; }
  .muted { color: var(--ink-3); }
  .s { font-size: 11.5px; }
  .note { margin: -4px 4px 0; }
  .amt { font-size: 14.5px; font-weight: 800; }
  .warn { color: var(--watch); margin-top: 3px; display: flex; gap: 6px; align-items: center; }
  .warn span { width: 15px; height: 15px; border-radius: 50%; display: grid; place-items: center; background: var(--watch); color: var(--watch-ink); font-weight: 900; font-size: 10px; }
  .card { border-radius: 18px; padding: 12px; display: flex; flex-direction: column; gap: 9px; }
  .card.tight { padding: 4px 12px; gap: 0; }
  .grouphead { border: 0; background: none; color: var(--ink); font: inherit; display: flex; justify-content: space-between; align-items: center; height: 44px; cursor: pointer; }
  .cat { display: flex; justify-content: space-between; align-items: center; height: 40px; border-top: 1px solid rgba(255,255,255,.06); font-size: 13px; font-weight: 600; }
  .grid2 { display: grid; grid-template-columns: 1fr 1fr; gap: 8px; align-items: end; }
  .grid3 { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; align-items: end; }
  label { display: flex; flex-direction: column; gap: 4px; font-size: 11px; font-weight: 700; color: var(--ink-2); }
  label.check { flex-direction: row; align-items: center; gap: 6px; height: 40px; }
  input { height: 40px; border: 0; border-radius: 12px; padding: 0 10px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 14px; font-weight: 700; min-width: 0; }
  input[type='checkbox'] { width: 18px; height: 18px; accent-color: var(--ok); }
  input:focus-visible { outline: 2px solid var(--set); }
  .nameinput { font-size: 15px; font-weight: 800; }
  .chips { display: flex; gap: 6px; flex-wrap: wrap; }
  .chip { height: 30px; padding: 0 10px; border: 0; border-radius: 999px; font-size: 12px; font-weight: 700; cursor: pointer; background: rgba(255,255,255,.07); color: var(--ink); }
  .chip.sel { background: var(--ink); color: #101014; }
  .actions { display: flex; gap: 8px; justify-content: flex-end; flex-wrap: wrap; }
  .ghost { height: 38px; padding: 0 12px; border: 0; border-radius: 12px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 12.5px; font-weight: 800; cursor: pointer; }
  .ghost.armed { background: rgba(255,92,92,.18); color: var(--over); }
  .cta { height: 38px; padding: 0 16px; border: 0; border-radius: 12px; background: var(--action); color: #fff; font: inherit; font-size: 12.5px; font-weight: 800; cursor: pointer; }
  .add { height: 44px; border: 1.5px dashed rgba(255,255,255,.18); border-radius: 16px; background: none; color: var(--ink); font: inherit; font-size: 13px; font-weight: 800; cursor: pointer; }
  .svc { display: flex; align-items: center; gap: 10px; }
  .svdot { width: 24px; height: 24px; border-radius: 8px; display: grid; place-items: center; font-size: 11px; font-weight: 900; flex: none; }
  .linkbtn { border: 0; background: none; padding: 7px 0; color: var(--set); font: inherit; font-size: 11.5px; font-weight: 700; cursor: pointer; }
  .stale { color: var(--watch); }
  .err { margin: 0; font-size: 12.5px; color: var(--over); }
</style>
