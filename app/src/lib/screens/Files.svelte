<script lang="ts">
  // Backup and files (PLAN §9, §10 Phase 3): encrypted backup, restore, CSV export, statement
  // import. Android's own file screen picks the place; nothing is uploaded. No design file
  // exists for this screen, so it uses the Settings cards.
  import {
    backupCreate, backupStatus, backupPick, backupInspect, backupRestore, csvExport, csvPick, csvPreview, csvImport,
    type BackupContents, type ImportView,
  } from '../ipc';
  import { haptic } from '../haptics';
  import { take } from '../warm';

  interface Props {
    onback: () => void;
    onchanged: () => void;
    /** First launch: only the restore part. */
    restoreOnly?: boolean;
  }
  let { onback, onchanged, restoreOnly = false }: Props = $props();

  const first = take<string>('backup');
  let status = $state(first ?? '');
  let error = $state('');
  let done = $state('');
  let busy = $state('');

  let pw = $state('');
  let pw2 = $state('');

  let file = $state<string | null>(null);
  let rpw = $state('');
  let found = $state<BackupContents | null>(null);

  let sheet = $state<string | null>(null);
  let imp = $state<ImportView | null>(null);
  let account = $state<number | null>(null);
  let flip = $state(false);

  $effect(() => { if (!restoreOnly && first === null) backupStatus().then((s) => (status = s)).catch(() => {}); });

  async function run(what: string, f: () => Promise<void>) {
    if (busy) return;
    busy = what;
    error = '';
    done = '';
    try { await f(); } catch (e) { error = String(e).replace(/^invalid input: /, '').replace(/^./, (c) => c.toUpperCase()); haptic('error'); }
    busy = '';
  }

  const backup = () => run('backup', async () => {
    const r = await backupCreate(pw);
    if (r.saved) {
      haptic('success');
      done = `Saved ${r.name}: ${r.detail}. Keep a copy off this phone, and remember the password.`;
      pw = pw2 = '';
      status = await backupStatus();
    }
  });
  const pick = () => run('pick', async () => {
    const f = await backupPick();
    if (f) { file = f; found = null; rpw = ''; }
  });
  const check = () => run('check', async () => { found = await backupInspect(rpw); });
  const restore = () => run('restore', async () => {
    await backupRestore(rpw);
    haptic('success');
    // Every screen starts again from the restored data.
    location.reload();
  });
  const exportAll = () => run('export', async () => {
    const r = await csvExport(null);
    if (r.saved) {
      haptic('success');
      done = `Saved ${r.name}: ${r.detail}.`;
    }
  });
  const openSheet = () => run('open', async () => {
    const f = await csvPick();
    if (!f) return;
    sheet = f;
    flip = false;
    account = null;
    imp = await csvPreview(null, false);
  });
  const again = () => run('open', async () => { imp = await csvPreview(account, flip); });

  const chosen = $derived(imp?.rows.filter((r) => r.include) ?? []);
  const missing = $derived(chosen.filter((r) => r.flow === 'out' && r.categoryId === null).length);
  const save = () => run('import', async () => {
    if (account === null) return;
    const n = await csvImport(account, flip, chosen.map((r) => ({ line: r.line, categoryId: r.categoryId })));
    haptic('success');
    done = `Added ${n} ${n === 1 ? 'transaction' : 'transactions'}.`;
    imp = null;
    sheet = null;
    onchanged();
  });
</script>

<main class="page-push" class:first={restoreOnly} aria-label={restoreOnly ? 'Restore a backup' : 'Backup and files'}>
  <div class="scroll">
    <header class="head">
      <button class="glass press round" aria-label="Back" onclick={onback}>
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M15 5l-7 7 7 7"></path></svg>
      </button>
      <h1>{restoreOnly ? 'Restore a backup' : 'Backup & files'}</h1>
      <span class="round"></span>
    </header>
    {#if error}<p class="err" role="alert"><span aria-hidden="true">!</span>{error}</p>{/if}
    {#if done}<p class="ok" role="status"><span aria-hidden="true">✓</span>{done}</p>{/if}

    {#if imp}
      <section class="glass card">
        <div class="name">{sheet}</div>
        {#each imp.notes as n, i (i)}<p class="muted s">{n}</p>{/each}
        <div class="lbl2">Which account is this?</div>
        <div class="chips" role="radiogroup" aria-label="Account">
          {#each imp.accounts as a (a.id)}<button role="radio" aria-checked={account === a.id} class="chip press" class:sel={account === a.id} onclick={() => { account = a.id; again(); }}>{a.label}</button>{/each}
        </div>
        <label class="check"><input type="checkbox" bind:checked={flip} onchange={again} /> In and out are swapped</label>
      </section>
      {#each imp.rows as r (r.line)}
        <section class="glass card tight" class:off={!r.include}>
          <label class="line">
            <input type="checkbox" bind:checked={r.include} aria-label="Import {r.description}" />
            <span class="grow"><span class="name">{r.description}</span><span class="muted s">{r.dateText}{r.duplicate ? ' · looks already logged' : ''}{r.flow === 'in' ? ' · money in' : ''}</span></span>
            <span class="num amt">{r.flow === 'in' ? '+' : ''}{r.amountText}</span>
          </label>
          {#if r.include && r.flow === 'out'}
            <select aria-label="Category for {r.description}" bind:value={r.categoryId}>
              <option value={null}>Choose a category</option>
              {#each imp.categories as c (c.id)}<option value={c.id}>{c.label}</option>{/each}
            </select>
          {/if}
        </section>
      {/each}
      <div class="actions sticky">
        <button class="press ghost" onclick={() => { imp = null; sheet = null; }}>Cancel</button>
        <button class="press cta" disabled={!!busy || account === null || !chosen.length || missing > 0} onclick={save}>
          {account === null ? 'Choose the account' : missing ? `${missing} without a category` : `Add ${chosen.length}`}
        </button>
      </div>
    {:else}
      {#if !restoreOnly}
        <h2 class="lbl">Back up</h2>
        <section class="glass card">
          <div class="name">{status}</div>
          <p class="muted s">One encrypted file with everything except the Deepgram key and downloaded models. Without the password nobody can open it, and it can’t be recovered.</p>
          <label>Password, 8 characters or more<input type="password" autocomplete="new-password" bind:value={pw} /></label>
          <label>Same password again<input type="password" autocomplete="new-password" bind:value={pw2} /></label>
          {#if pw2 && pw !== pw2}<p class="muted s">The two don’t match yet.</p>{/if}
          <button class="press cta" disabled={!!busy || pw.length < 8 || pw !== pw2} onclick={backup}>{busy === 'backup' ? 'Making the backup…' : 'Save a backup'}</button>
        </section>
      {/if}

      {#if !restoreOnly}<h2 class="lbl">Restore</h2>{/if}
      <section class="glass card">
        {#if !file}
          <p class="muted s">Open a .budget file saved from this app.</p>
          <button class="press ghost" disabled={!!busy} onclick={pick}>Choose a backup file</button>
        {:else}
          <div class="name">{file}</div>
          <label>Its password<input type="password" autocomplete="off" bind:value={rpw} oninput={() => (found = null)} /></label>
          {#if found}
            <p class="s">{found.transactions} transactions, {found.accounts} accounts, {found.loans} loans. {found.rangeText}.</p>
            {#if !restoreOnly}<p class="warn"><span aria-hidden="true">!</span>This replaces everything in the app now. It can’t be undone unless you back up first.</p>{/if}
            <div class="actions">
              <button class="press ghost" onclick={() => { file = null; found = null; }}>Cancel</button>
              <button class="press cta" disabled={!!busy} onclick={restore}>{busy === 'restore' ? 'Restoring…' : restoreOnly ? 'Restore' : 'Replace my data'}</button>
            </div>
          {:else}
            <div class="actions">
              <button class="press ghost" onclick={() => (file = null)}>Cancel</button>
              <button class="press cta" disabled={!!busy || !rpw} onclick={check}>{busy === 'check' ? 'Checking…' : 'Check the file'}</button>
            </div>
          {/if}
        {/if}
      </section>

      {#if !restoreOnly}
        <h2 class="lbl">Statements and spreadsheets</h2>
        <section class="glass card">
          <div class="name">Add from a statement</div>
          <p class="muted s">Open a bank or e-wallet statement saved as CSV. You check every line before anything is added.</p>
          <button class="press ghost" disabled={!!busy} onclick={openSheet}>Choose a CSV file</button>
        </section>
        <section class="glass card">
          <div class="name">Save all transactions as CSV</div>
          <p class="muted s">Opens in Excel or Sheets. This file isn’t encrypted. A yearly summary is in Insights → Reports.</p>
          <button class="press ghost" disabled={!!busy} onclick={exportAll}>Save a CSV file</button>
        </section>
      {/if}
    {/if}
  </div>
</main>

<style>
  main { position: absolute; inset: 0; z-index: 12; background: var(--bg); }
  /* Over onboarding on the first launch. */
  main.first { z-index: 45; }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding: calc(var(--sat) + 16px) calc(var(--sar) + var(--gut)) calc(var(--sab) + 32px) calc(var(--sal) + var(--gut)); display: flex; flex-direction: column; gap: 10px; }
  .scroll > * { flex-shrink: 0; }
  .head { display: flex; align-items: center; justify-content: space-between; }
  h1 { margin: 0; font-size: 20px; font-weight: 800; letter-spacing: -.03em; }
  h2 { margin: 10px 4px 0; color: var(--ink-2); }
  p { margin: 0; line-height: 1.45; }
  .round { width: 44px; height: 44px; border-radius: 50%; border: 0; display: grid; place-items: center; color: var(--ink); cursor: pointer; }
  .card { border-radius: 18px; padding: 14px; display: flex; flex-direction: column; gap: 10px; }
  .card.tight { padding: 10px 12px; gap: 8px; }
  .card.off { opacity: .62; }
  .name { font-size: 14px; font-weight: 700; display: block; overflow-wrap: anywhere; }
  .muted { color: var(--ink-3); }
  .s { font-size: 12px; }
  .lbl2 { font-size: 12px; font-weight: 700; color: var(--ink-2); }
  label { display: flex; flex-direction: column; gap: 5px; font-size: 12px; font-weight: 700; color: var(--ink-2); }
  label.check, label.line { flex-direction: row; align-items: center; gap: 10px; min-height: 40px; }
  label.line { color: var(--ink); }
  .grow { flex: 1; min-width: 0; }
  .amt { font-size: 14px; font-weight: 800; flex: none; }
  input[type='password'], select { height: 44px; border: 0; border-radius: 12px; padding: 0 12px; background: rgba(255,255,255,.06); color: var(--ink); font: inherit; font-size: 15px; min-width: 0; }
  select option { color: #101014; }
  input[type='checkbox'] { width: 20px; height: 20px; accent-color: var(--action); flex: none; }
  .chips { display: flex; flex-wrap: wrap; gap: 7px; }
  .chip { height: 36px; padding: 0 13px; border: 0; border-radius: 999px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-weight: 600; font-size: 12.5px; cursor: pointer; }
  .chip.sel { background: var(--ink); color: #101014; }
  .actions { display: flex; gap: 8px; }
  .actions button { flex: 1; }
  .sticky { position: sticky; bottom: 0; padding-top: 8px; }
  .sticky .ghost { background: #26262d; }
  .cta, .ghost { height: 46px; border: 0; border-radius: 14px; font: inherit; font-weight: 800; font-size: 14px; cursor: pointer; color: #fff; }
  .cta { background: var(--action); }
  .ghost { background: rgba(255,255,255,.08); color: var(--ink); }
  .cta:disabled, .ghost:disabled { opacity: .5; }
  .sticky .cta:disabled { opacity: 1; background: #6b3a22; }
  .err, .ok, .warn { display: flex; gap: 8px; font-size: 13px; line-height: 1.45; }
  .err { color: var(--over); }
  .ok { color: #34D399; }
  .warn { color: var(--watch); font-size: 12.5px; }
  .err span, .ok span, .warn span { flex: none; width: 17px; height: 17px; border-radius: 50%; display: grid; place-items: center; font-weight: 900; font-size: 11px; box-shadow: inset 0 0 0 1.5px currentColor; }
</style>
