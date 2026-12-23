<script lang="ts">
  // Auto-logged inbox (PLAN §9B.1): payments logged from notifications with an undo, and
  // the ones waiting for one tap. A payment message can also be pasted or shared here.
  import { inboxView, undoAuto, confirmCapture, ignoreCapture, ingestCapture, quickAddView, captureStatus, openCaptureSettings, allowSmsCapture, type InboxRow, type Choice, type QuickAddView } from '../ipc';
  import { haptic, type Feel } from '../haptics';
  import { take, load } from '../warm';

  interface Props {
    onback: () => void;
    onchanged: () => void;
  }
  let { onback, onchanged }: Props = $props();

  // Fetched just before this page opened (warm.ts), so it arrives with its content.
  type View = Awaited<ReturnType<typeof inboxView>>;
  const first = take<View>('inbox');
  const quick = take<QuickAddView>('quick');
  const capture = take<Awaited<ReturnType<typeof captureStatus>>>('capture');
  let fresh = first !== null;
  let auto = $state<InboxRow[]>(first?.auto ?? []);
  let pending = $state<InboxRow[]>(first?.pending ?? []);
  let cats = $state<Choice[]>(quick?.categories ?? []);
  let accounts = $state<Choice[]>(quick?.accounts ?? []);
  let picks = $state<Record<number, { cat: number | null; acct: number | null }>>(Object.fromEntries((first?.pending ?? []).map((p) => [p.capture, { cat: p.categoryId, acct: p.accountId }])));
  let error = $state('');
  let tick = $state(0);
  let pasted = $state('');
  let pasteResult = $state('');
  let listening = $state<boolean | null>(capture?.notifications ?? null);
  let sms = $state<boolean | null>(capture?.sms ?? null);
  if (!capture) load('capture', captureStatus).then((s) => { listening = s.notifications; sms = s.sms; }).catch(() => {});

  if (!quick) load('quick', quickAddView)
    .then((q) => {
      cats = q.categories;
      accounts = q.accounts;
    })
    .catch(() => {});

  $effect(() => {
    void tick;
    if (fresh) { fresh = false; return; }
    load('inbox', inboxView)
      .then((v) => {
        auto = v.auto;
        pending = v.pending;
        for (const p of v.pending) {
          if (!picks[p.capture]) picks[p.capture] = { cat: p.categoryId, acct: p.accountId };
        }
      })
      .catch((e) => (error = String(e)));
  });

  async function act(f: () => Promise<unknown>, feel?: Feel) {
    error = '';
    try {
      await f();
      if (feel) haptic(feel);
      tick += 1;
      onchanged();
    } catch (e) {
      error = String(e).replace(/^invalid input: /, '');
      haptic('error');
    }
  }

  const RESULT: Record<string, string> = {
    auto: 'Logged. It is in the list below with an undo.',
    pending: 'Read it. Pick the category below to save it.',
    duplicate: 'Already logged: this one is the same payment.',
    ignored: "Couldn't read a payment in that. Senders known so far: GCash, Maya, RCBC, BPI, ShopeePay.",
  };

  async function paste() {
    const text = pasted.trim();
    if (!text) return;
    await act(async () => {
      const r = await ingestCapture('share', text, text);
      pasteResult = RESULT[r] ?? r;
      if (r === 'auto') haptic('success');
      if (r !== 'ignored') pasted = '';
    });
  }
</script>

<main class="page-push" aria-label="Auto-logged">
  <div class="scroll">
    <header class="head">
      <button class="glass press round" aria-label="Back" onclick={onback}>
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M15 5l-7 7 7 7"></path></svg>
      </button>
      <h1>Auto-logged</h1>
      <span class="round"></span>
    </header>
    {#if error}<p class="err" role="alert">{error}</p>{/if}

    {#if pending.length}
      <h2 class="lbl">Waiting for a tap</h2>
      {#each pending as p (p.capture)}
        <section class="glass card">
          <div class="row"><div class="grow min0"><div class="name">{p.title}</div><div class="muted s">{p.sub}</div></div><div class="num amt">{p.amount}</div></div>
          <div class="chips" role="radiogroup" aria-label="Category">
            {#each cats as k (k.id)}
              <button role="radio" aria-checked={picks[p.capture]?.cat === k.id} class="press chip" class:sel={picks[p.capture]?.cat === k.id} onclick={() => (picks[p.capture] = { ...picks[p.capture], cat: k.id })}>{k.label}</button>
            {/each}
          </div>
          <div class="chips" role="radiogroup" aria-label="Account">
            {#each accounts as a (a.id)}
              <button role="radio" aria-checked={picks[p.capture]?.acct === a.id} class="press chip sm" class:sel={picks[p.capture]?.acct === a.id} onclick={() => (picks[p.capture] = { ...picks[p.capture], acct: a.id })}>{a.label}</button>
            {/each}
          </div>
          <div class="btns">
            <button class="press ghost" onclick={() => act(() => ignoreCapture(p.capture), 'remove')}>Not a spend</button>
            <button class="press cta" disabled={!picks[p.capture]?.cat || !picks[p.capture]?.acct}
              onclick={() => { const k = picks[p.capture]; if (k?.cat && k.acct) { const c = k.cat; const a = k.acct; act(() => confirmCapture(p.capture, c, a), 'success'); } }}>Save</button>
          </div>
        </section>
      {/each}
    {/if}

    <h2 class="lbl">Logged by itself · last 7 days</h2>
    {#each auto as a (a.capture)}
      <div class="glass row card2">
        <div class="grow min0"><div class="name">{a.title}</div><div class="muted s">{a.sub}</div></div>
        <div class="num amt">{a.amount}</div>
        <button class="press ghost" onclick={() => act(() => undoAuto(a.capture), 'remove')}>Undo</button>
      </div>
    {:else}
      <p class="muted s">Nothing yet. Payment notifications land here once capture is on (it needs "Allow restricted settings" on the phone).</p>
    {/each}

    {#if listening === false}
      <section class="glass card">
        <div class="name">Log payments by themselves</div>
        <p class="muted s m0">Turn on notification access for Budget. On a sideloaded app Android first asks you to "Allow restricted settings" in the app's info screen. Only GCash, Maya, ShopeePay, RCBC and BPI messages are read, and they never leave the phone.</p>
        <div class="btns"><button class="press cta" onclick={() => openCaptureSettings().catch(() => {})}>Open settings</button></div>
      </section>
    {/if}

    {#if sms === false}
      <section class="glass card">
        <div class="name">Card purchase texts</div>
        <p class="muted s m0">RCBC and BPI send card purchases by SMS. Allow SMS reading and only those senders' texts are kept.</p>
        <div class="btns"><button class="press ghost" onclick={() => allowSmsCapture().then(() => captureStatus()).then((s) => (sms = s.sms)).catch(() => {})}>Allow SMS</button></div>
      </section>
    {/if}

    <h2 class="lbl">Paste a payment message</h2>
    <section class="glass card">
      <textarea rows="3" aria-label="Payment message" placeholder="e.g. You have paid P160.00 to Jollibee… Ref No. …" bind:value={pasted}></textarea>
      <div class="btns"><button class="press cta" disabled={!pasted.trim()} onclick={paste}>Read it</button></div>
      {#if pasteResult}<p class="muted s m0" role="status">{pasteResult}</p>{/if}
    </section>
  </div>
</main>

<style>
  main { position: absolute; inset: 0; z-index: 6; background: var(--bg); }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding: calc(var(--sat) + 16px) calc(var(--sar) + var(--gut)) calc(var(--sab) + 130px) calc(var(--sal) + var(--gut)); display: flex; flex-direction: column; gap: 10px; }
  .head { display: flex; align-items: center; justify-content: space-between; }
  h1 { margin: 0; font-size: 20px; font-weight: 800; letter-spacing: -.03em; }
  h2 { margin: 10px 4px 0; color: var(--ink-2); }
  .round { width: 44px; height: 44px; border-radius: 50%; border: 0; display: grid; place-items: center; cursor: pointer; color: var(--ink); }
  .card { border-radius: 18px; padding: 12px; display: flex; flex-direction: column; gap: 9px; }
  .card2 { border-radius: 18px; padding: 12px 14px; }
  .row { display: flex; align-items: center; gap: 10px; }
  .grow { flex: 1; }
  .min0 { min-width: 0; }
  .name { font-size: 14px; font-weight: 700; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .muted { color: var(--ink-3); }
  .s { font-size: 11.5px; }
  .m0 { margin: 0; }
  .amt { font-size: 14.5px; font-weight: 800; }
  .chips { display: flex; gap: 6px; flex-wrap: wrap; }
  .chip { height: 30px; padding: 0 10px; border: 0; border-radius: 999px; font-size: 12px; font-weight: 700; cursor: pointer; background: rgba(255,255,255,.07); color: var(--ink); }
  .chip.sm { height: 28px; font-size: 11.5px; }
  .chip.sel { background: var(--ink); color: #101014; }
  .btns { display: flex; gap: 8px; justify-content: flex-end; }
  .ghost { height: 36px; padding: 0 12px; border: 0; border-radius: 12px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 12.5px; font-weight: 800; cursor: pointer; }
  .cta { height: 36px; padding: 0 16px; border: 0; border-radius: 12px; background: var(--action); color: #fff; font: inherit; font-size: 12.5px; font-weight: 800; cursor: pointer; }
  .cta:disabled { opacity: .5; }
  textarea { width: 100%; box-sizing: border-box; border: 0; border-radius: 12px; padding: 10px; background: rgba(255,255,255,.07); color: var(--ink); font: inherit; font-size: 13px; resize: vertical; }
  .err { margin: 0; font-size: 12.5px; color: var(--over); }
</style>
