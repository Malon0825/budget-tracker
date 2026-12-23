<script lang="ts">
  // Settings → Diagnostics (PLAN §9C): export the log as a zip through the share sheet (the
  // owner's action; the app never sends it anywhere), clear it, and look through it with
  // filters by feature, model and status. No design file: built from Settings' components.
  import { diagView, diagExport, diagClear, type DiagView, type DiagRow, type DiagExported } from '../ipc';
  import { haptic } from '../haptics';
  import { take, load } from '../warm';
  import { nearEnd } from '../nearEnd';

  interface Props {
    onback: () => void;
  }
  let { onback }: Props = $props();

  // Fetched just before this page opened (warm.ts), so it arrives with its content.
  const first = take<DiagView>('diagnostics');
  let v = $state<DiagView | null>(first);
  let fresh = first !== null;
  let error = $state('');
  let feature = $state('');
  let model = $state('');
  let status = $state('');
  let includeText = $state(true);
  let busy = $state(false);
  let exported = $state<DiagExported | null>(null);
  let armed = $state(false);
  let open = $state<number | null>(null);
  let tick = $state(0);
  let shown = $state(25);

  $effect(() => {
    void tick;
    const f = { feature: feature || undefined, model: model || undefined, status: status || undefined, limit: 300 };
    if (fresh) { fresh = false; return; }
    (feature || model || status ? diagView(f) : load('diagnostics', () => diagView(f)))
      .then((r) => (v = r))
      .catch((e) => (error = String(e)));
  });

  // Words and marks for each status: colour is never the only signal.
  const STATUS: Record<string, { icon: string; tone: string }> = {
    ok: { icon: '✓', tone: 'ok' },
    fallback: { icon: '↺', tone: 'watch' },
    guard_trip: { icon: '#', tone: 'watch' },
    validation_fail: { icon: '≠', tone: 'watch' },
    low_confidence: { icon: '?', tone: 'watch' },
    user_corrected: { icon: '✎', tone: 'set' },
    cancelled: { icon: '–', tone: 'set' },
    timeout: { icon: '!', tone: 'over' },
    oom: { icon: '!', tone: 'over' },
    error: { icon: '!', tone: 'over' },
  };
  const st = (s: string) => STATUS[s] ?? STATUS.error;
  const word = (s: string) => s.replace('_', ' ');

  function size(bytes: number): string {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
    return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
  }

  function when(ms: number): string {
    const d = new Date(ms);
    return d.toLocaleString('en-PH', { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit', second: '2-digit' });
  }

  function pretty(x: unknown): string {
    try {
      return JSON.stringify(x, null, 2);
    } catch {
      return String(x);
    }
  }

  async function doExport(share: boolean) {
    error = '';
    busy = true;
    try {
      exported = await diagExport(includeText, share);
      haptic('success');
      tick += 1;
    } catch (e) {
      error = String(e);
      haptic('error');
    } finally {
      busy = false;
    }
  }

  async function doClear() {
    if (!armed) {
      armed = true;
      haptic('arm');
      return;
    }
    armed = false;
    error = '';
    try {
      await diagClear();
      haptic('remove');
      exported = null;
      tick += 1;
    } catch (e) {
      error = String(e);
      haptic('error');
    }
  }

  const summary = (r: DiagRow) => [r.model, r.duration_ms != null ? `${r.duration_ms} ms` : null].filter(Boolean).join(' · ');
</script>

<main class="page-push" aria-label="Diagnostics">
  <div class="scroll">
    <header class="head">
      <button class="glass press round" aria-label="Back" onclick={onback}>
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M15 5l-7 7 7 7"></path></svg>
      </button>
      <h1>Diagnostics</h1>
      <span class="round"></span>
    </header>
    {#if error}<p class="err" role="alert">{error}</p>{/if}

    <section class="glass card">
      <div class="name">Export logs</div>
      <div class="muted s">
        Which model ran, how it did, and every error, kept on this phone for 30 days. The zip goes only where you share it.
      </div>
      {#if v}
        <div class="stats" aria-live="polite">
          <span><b class="num">{v.facets.count}</b> events</span>
          <span><b class="num">{v.facets.errors}</b> errors</span>
          <span><b class="num">{size(v.facets.bytes)}</b></span>
        </div>
      {/if}
      <label class="check"><input type="checkbox" bind:checked={includeText} /> Include message and receipt text</label>
      <div class="actions">
        <button class="press ghost" class:armed onclick={doClear}>{armed ? 'Tap again to clear' : 'Clear logs'}</button>
        <button class="press cta" disabled={busy} onclick={() => doExport(true)}>{busy ? 'Exporting…' : 'Export logs'}</button>
      </div>
      {#if exported}
        <div class="muted s">{exported.events} events, {size(exported.bytes)}{exported.debugCopy ? ` · debug copy: ${exported.debugCopy}` : ''}</div>
      {/if}
    </section>

    {#if v}
      <h2 class="lbl">Filter</h2>
      {#snippet chips(label: string, values: string[], cur: string, set: (x: string) => void)}
        <div class="chips" role="radiogroup" aria-label={label}>
          <button role="radio" aria-checked={cur === ''} class="chip press" class:sel={cur === ''} onclick={() => set('')}>All {label.toLowerCase()}</button>
          {#each values as x (x)}<button role="radio" aria-checked={cur === x} class="chip press" class:sel={cur === x} onclick={() => set(x)}>{word(x)}</button>{/each}
        </div>
      {/snippet}
      {@render chips('Features', v.facets.features, feature, (x) => (feature = x))}
      {#if v.facets.models.length}{@render chips('Models', v.facets.models, model, (x) => (model = x))}{/if}
      {@render chips('Statuses', v.facets.statuses, status, (x) => (status = x))}

      <h2 class="lbl">Events{v.rows.length >= 300 ? ' (newest 300)' : ''}</h2>
      {#each v.rows.slice(0, shown) as r (r.id)}
        {@const s = st(r.status)}
        <button class="glass row press" aria-expanded={open === r.id} onclick={() => (open = open === r.id ? null : r.id)}>
          <span class="dot {s.tone}" aria-hidden="true">{s.icon}</span>
          <div class="grow min0">
            <div class="name">{r.feature} · {r.stage}</div>
            <div class="muted s">{when(r.at_ms)}{summary(r) ? ` · ${summary(r)}` : ''}</div>
            {#if r.message}<div class="s msg">{r.message}</div>{/if}
          </div>
          <span class="s word {s.tone}">{word(r.status)}</span>
        </button>
        {#if open === r.id}
          <pre class="glass detail">{pretty({ error_kind: r.error_kind, data: r.data, text: r.text, backtrace: r.backtrace, app: `${r.app_version} ${r.git_commit} ${r.build}`, session: r.session })}</pre>
        {/if}
      {:else}
        <p class="muted s note">Nothing logged{feature || model || status ? ' for this filter' : ' yet'}.</p>
      {/each}
      {#if shown < v.rows.length}{#key shown}<div {@attach nearEnd(() => (shown += 25))}></div>{/key}{/if}
    {/if}
  </div>
</main>

<style>
  main { position: absolute; inset: 0; z-index: 7; background: var(--bg); }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding: calc(var(--sat) + 16px) calc(var(--sar) + var(--gut)) calc(var(--sab) + 130px) calc(var(--sal) + var(--gut)); display: flex; flex-direction: column; gap: 10px; }
  .head { display: flex; align-items: center; justify-content: space-between; }
  h1 { margin: 0; font-size: 20px; font-weight: 800; letter-spacing: -.03em; }
  h2 { margin: 10px 4px 0; color: var(--ink-2); }
  .round { width: 44px; height: 44px; border-radius: 50%; border: 0; display: grid; place-items: center; cursor: pointer; }
  .card { border-radius: 18px; padding: 12px; display: flex; flex-direction: column; gap: 9px; }
  .name { font-size: 14px; font-weight: 700; }
  .muted { color: var(--ink-3); }
  .s { font-size: 11.5px; }
  .note { margin: 0 4px; }
  .stats { display: flex; gap: 14px; font-size: 12.5px; color: var(--ink-2); }
  .stats b { color: var(--ink); font-size: 15px; font-weight: 800; }
  label.check { display: flex; align-items: center; gap: 8px; font-size: 12.5px; font-weight: 700; color: var(--ink-2); min-height: 40px; }
  input[type='checkbox'] { width: 18px; height: 18px; accent-color: var(--ok); }
  .actions { display: flex; gap: 8px; justify-content: flex-end; flex-wrap: wrap; }
  .ghost { height: 38px; padding: 0 12px; border: 0; border-radius: 12px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 12.5px; font-weight: 800; cursor: pointer; }
  .ghost.armed { background: rgba(255,92,92,.18); color: var(--over); }
  .cta { height: 38px; padding: 0 16px; border: 0; border-radius: 12px; background: var(--action); color: #fff; font: inherit; font-size: 12.5px; font-weight: 800; cursor: pointer; }
  .cta:disabled { opacity: .6; }
  .chips { display: flex; gap: 6px; flex-wrap: wrap; }
  .chip { height: 30px; padding: 0 10px; border: 0; border-radius: 999px; font-size: 12px; font-weight: 700; cursor: pointer; background: rgba(255,255,255,.07); color: var(--ink); }
  .chip.sel { background: var(--ink); color: #101014; }
  .row { border: 0; color: var(--ink); font: inherit; text-align: left; border-radius: 16px; padding: 10px 12px; display: flex; align-items: flex-start; gap: 10px; cursor: pointer; }
  .grow { flex: 1; }
  .min0 { min-width: 0; }
  .msg { margin-top: 3px; color: var(--ink-2); overflow-wrap: anywhere; }
  .dot { width: 22px; height: 22px; border-radius: 7px; display: grid; place-items: center; font-size: 11px; font-weight: 900; flex: none; margin-top: 1px; }
  .dot.ok { background: var(--ok); color: var(--ok-ink); }
  .dot.watch { background: var(--watch); color: var(--watch-ink); }
  .dot.over { background: var(--over); color: var(--over-ink); }
  .dot.set { background: var(--set); color: #0B1430; }
  .word { font-weight: 800; flex: none; }
  .word.ok { color: var(--ok); }
  .word.watch { color: var(--watch); }
  .word.over { color: var(--over); }
  .word.set { color: var(--set); }
  .detail { margin: -4px 0 0; border-radius: 14px; padding: 10px 12px; font-size: 10.5px; line-height: 1.45; white-space: pre-wrap; overflow-wrap: anywhere; color: var(--ink-2); max-height: 360px; overflow-y: auto; }
  .err { margin: 0; font-size: 12.5px; color: var(--over); }
</style>
