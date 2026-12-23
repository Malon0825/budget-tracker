<script lang="ts">
  // Goals (design/Goals.dc.html). Level, ring and split come from Rust (goals::view).
  // The savings-rate chart shows once a month has logged pay; the baseline split stays below.
  import { onMount } from 'svelte';
  import { STATUS_COLOR } from '../status';
  import { goalsView, confirmDebts, acceptSmallerStep, spendSkipToken, stopRollover, answerRefill, type GoalsView } from '../ipc';
  import { haptic } from '../haptics';
  import { take, load } from '../warm';

  interface Props {
    /** Changes when something was saved elsewhere. */
    reload?: number;
    onback: () => void;
    onchanged: () => void;
    /** Opens Quick add as a transfer to the goal's account, filled in for the user to save. */
    ontransfer: (to: number, amountText: string) => void;
  }
  let { reload = 0, onback, onchanged, ontransfer }: Props = $props();

  // Fetched just before this page opened (warm.ts), so it arrives with its content.
  const first = take<GoalsView>('goals');
  let v = $state<GoalsView | null>(first);
  let fresh = first !== null;
  let error = $state('');
  let open = $state<number | null>(first?.level ?? null);
  let shown = $state(0);
  let tick = $state(0);

  $effect(() => {
    void tick;
    void reload;
    if (fresh) { fresh = false; return; }
    load('goals', goalsView)
      .then((r) => {
        v = r;
        if (open === null) open = r.level;
      })
      .catch((e) => (error = String(e)));
  });

  onMount(() => {
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) {
      shown = 1;
      return;
    }
    const t = setTimeout(() => (shown = 1), 120);
    return () => clearTimeout(t);
  });

  async function confirm() {
    try {
      await confirmDebts();
      haptic('success');
      tick += 1;
      onchanged();
    } catch (e) {
      error = String(e);
      haptic('error');
    }
  }

  const C = 2 * Math.PI * 56;
  let dash = $derived(`${((C * (v?.ringBp ?? 0)) / 10000 * shown).toFixed(1)} ${C.toFixed(1)}`);
  const STYLE = {
    done: { tint: 'rgba(200,242,125,.16)', ink: '#C8F27D', chipBg: 'rgba(200,242,125,.12)', chipInk: '#C8F27D' },
    now: { tint: '#FF6A2B', ink: '#fff', chipBg: 'rgba(255,106,43,.2)', chipInk: '#FF9A6B' },
    next: { tint: 'rgba(255,255,255,.07)', ink: 'rgba(244,244,246,.7)', chipBg: 'rgba(255,255,255,.06)', chipInk: 'rgba(244,244,246,.6)' },
    locked: { tint: 'rgba(255,255,255,.07)', ink: 'rgba(244,244,246,.7)', chipBg: 'rgba(255,255,255,.06)', chipInk: 'rgba(244,244,246,.6)' },
  };
  const BAR = ['#7AA2FF', '#FFC046', '#8B7BFF', '#2DD4BF'];

  let reason = $state('');
  async function act(f: () => Promise<void>) {
    try { await f(); haptic('success'); reason = ''; tick += 1; onchanged(); } catch (e) { error = String(e); haptic('error'); }
  }
</script>

<main class="page-push" aria-label="Goals">
  <div aria-hidden="true" class="drift glow-a glow-soft"></div>
  <div aria-hidden="true" class="glow-b glow-soft"></div>
  <div class="scroll">
    <header class="head">
      <button class="glass press round" aria-label="Back to Home" onclick={onback}>
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M15 5l-7 7 7 7"></path></svg>
      </button>
      <h1>Goals</h1>
      {#if v}<span class="lvchip"><svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12 2l2.9 6.3 6.9.7-5.2 4.6 1.5 6.8L12 17l-6.1 3.4 1.5-6.8L2.2 9l6.9-.7z"></path></svg>{v.levelLabel}</span>{/if}
    </header>

    {#if error}<p class="muted">{error}</p>{/if}
    {#if v}
      <section class="hero">
        <div aria-hidden="true" class="shine"></div>
        <div class="herorow">
          <div class="ringbox">
            <svg width="132" height="132" viewBox="0 0 132 132" role="img" aria-label="{v.title} {v.pctText} done">
              <circle cx="66" cy="66" r="56" fill="none" stroke="rgba(0,0,0,.22)" stroke-width="13"></circle>
              <circle class="ring gd" cx="66" cy="66" r="56" fill="none" stroke="#fff" stroke-width="13" stroke-linecap="round" stroke-dasharray={dash} transform="rotate(-90 66 66)"></circle>
            </svg>
            <div class="ringtext"><div><div class="num pct">{v.pctText}</div><div class="cap">{v.ringCaption}</div></div></div>
          </div>
          <div class="min0">
            <p class="lbl kicker">{v.kicker}</p>
            <div class="htitle">{v.title}</div>
            {#if v.amountText}<div class="num hamt">{v.amountText} <span>{v.amountOf}</span></div>{/if}
            {#if v.sub}<div class="hsub">{v.sub}</div>{/if}
          </div>
        </div>
        {#if v.chips.length}
          <div class="hchips">{#each v.chips as c, n (n)}<span>{c}</span>{/each}</div>
        {/if}
        {#if v.transfer}
          {@const t = v.transfer}
          <button class="press payin" onclick={() => ontransfer(t.toAccount, t.amountText)}><span aria-hidden="true">+</span>{t.label}</button>
        {/if}
      </section>

      {#if v.offerText}
        <section class="glass card offer">
          <div class="ctitle">A smaller step</div>
          <p class="s m0">{v.offerText}</p>
          <button class="press confirm" onclick={() => act(acceptSmallerStep)}>Take the smaller step</button>
        </section>
      {/if}

      {#if v.refill}
        <section class="glass card offer">
          <div class="ctitle">{v.refill.title}</div>
          <p class="s m0">{v.refill.line}</p>
          {#if v.refill.asking}
            <input class="reason" type="text" placeholder="For example: hospital, motorcycle repair" aria-label="What happened?" bind:value={reason} />
            <button class="press confirm" disabled={!reason.trim()} onclick={() => act(() => answerRefill(reason))}>Make a refill plan</button>
            <button class="press plain" onclick={() => act(() => answerRefill(''))}>It wasn't an emergency</button>
          {:else}
            <div class="strack" role="img" aria-label="{Math.floor(v.refill.bp / 100)}% back"><div class="sfill gw glide" style="width:{Math.min(100, v.refill.bp / 100)}%;background:#7AA2FF"></div></div>
          {/if}
        </section>
      {/if}
      {#if v.rolloverText}
        <section class="glass card">
          <div class="ctitle">Rolled over</div>
          <p class="s m0">{v.rolloverText}</p>
          <button class="press plain" onclick={() => act(stopRollover)}>Keep that money free instead</button>
        </section>
      {/if}

      {#if v.level0}
        <section class="glass card">
          <div class="ctitle">Level 0 checklist</div>
          <div class="check" class:ok={v.level0.daysLogged >= 30}><span aria-hidden="true">{v.level0.daysLogged >= 30 ? '✓' : '○'}</span>{v.level0.daysText}</div>
          <div class="check" class:ok={v.level0.debtsConfirmed}><span aria-hidden="true">{v.level0.debtsConfirmed ? '✓' : '○'}</span>{v.level0.debtsText}</div>
          {#if !v.level0.debtsConfirmed}
            <button class="press confirm" onclick={confirm}>Yes, every debt is entered</button>
          {/if}
          <p class="muted s m0">A ₱0 day counts as logged: tap "Nothing bought" or "Free day" on Today.</p>
        </section>
      {/if}

      {#if v.savings}
        {@const s = v.savings}
        <section class="glass card">
          <div class="shead">
            <div><div class="ctitle">Savings rate</div><div class="muted s">Share of take-home saved each month</div></div>
            <div class="sright"><div class="num snow" style="color:{STATUS_COLOR[s.status.key]}">{s.status.icon} {s.nowText}</div><div class="muted s">{s.targetText}</div></div>
          </div>
          <div class="sbars">
            <div aria-hidden="true" class="tline" style="bottom:{s.targetHeightBp / 100}%"></div>
            {#each s.months as m, i (i)}
              <div class="scol"><div class="num sval">{m.text}</div><div class="gh sbar" class:lqv={m.heightBp > 800} style="height:{m.heightBp / 100}%;--c:{m.onTarget ? '#2DD4BF' : 'rgba(45,212,191,.45)'};background:var(--c)"></div></div>
            {/each}
          </div>
          <div class="smonths">{#each s.months as m, i (i)}<span>{m.label}</span>{/each}</div>
        </section>
      {/if}

      <section class="glass card">
        <div class="ctitle">{v.baselineTitle}</div>
        <div class="muted s">{v.baselineNote}</div>
        <div class="split">
          {#each v.baseline as b, i (i)}
            <div class="srow">
              <span class="sl">{b.label}</span>
              <div class="strack"><div class="sfill gw glide" style="width:{Math.min(100, b.bp / 100)}%;background:{BAR[i % BAR.length]}"></div></div>
              <span class="num sp">{b.pctText}</span>
            </div>
          {/each}
        </div>
      </section>

      <div class="ladderhead"><h2>Your ladder</h2><span class="muted s">Tap a level</span></div>
      <div class="ladder">
        {#each v.levels as l (l.ordinal)}
          {@const st = STYLE[l.state]}
          <button class="glass press lv" class:glowing={l.state === 'now'} style="opacity:{l.state === 'locked' ? 0.62 : 1}" aria-expanded={open === l.ordinal} onclick={() => (open = open === l.ordinal ? null : l.ordinal)}>
            <div class="lvrow">
              <div class="badge" style="background:{st.tint};color:{st.ink}">{l.state === 'done' ? '✓' : l.ordinal}</div>
              <div class="grow min0"><div class="lvt">{l.title}</div><div class="lvg">{l.goal}</div></div>
              <span class="lvs" style="background:{st.chipBg};color:{st.chipInk}">{l.stateLabel}</span>
            </div>
            {#if open === l.ordinal}
              <div class="lvd">
                <div><b>Goal:</b> {l.detail}</div>
                <div class="mt4"><b>Unlocks next when:</b> {l.unlock}</div>
              </div>
            {/if}
          </button>
        {/each}
      </div>

      <section class="glass card forgive">
        <div>
          <p class="lbl muted m0">On track</p>
          <div class="num ft">{v.onTrackText}</div>
          <div class="muted s">{v.onTrackText.includes(' of ') ? 'months on this level' : 'on this level'}</div>
        </div>
        <div>
          <p class="lbl muted m0">Skip token</p>
          <div class="tokens">{#each Array(v.skipTokens) as _, i (i)}<span class="token"></span>{:else}<span class="muted s">Used this quarter</span>{/each}</div>
          <div class="muted s">{v.skipTokens} left this quarter</div>
          {#if v.canSkip}<button class="press plain" onclick={() => act(spendSkipToken)}>Skip last month's miss</button>{/if}
        </div>
        <div class="s rules full">{v.paused ? 'A due date was missed: pay it first. Unlocks wait for one clean month, and your level stays.' : 'A miss never drops your level. Two in a row and the next step gets smaller, with a fresh start on payday.'}</div>
      </section>

      {#if v.milestones.length}
        <h2>Milestones</h2>
        <section class="glass miles">
          {#each v.milestones as m, i (i)}
            <div class="mile">
              <span aria-hidden="true" class="mtick"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.8" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5"></path></svg></span>
              <div class="min0"><div class="mt">{m.title}</div><div class="ms">{m.sub}</div></div>
            </div>
          {/each}
        </section>
      {/if}
    {/if}
  </div>
</main>

<style>
  main { position: absolute; inset: 0; z-index: 6; background: var(--bg); overflow: hidden; }
  .glow-a { position: absolute; width: 320px; height: 320px; left: -90px; top: 40px; --g: #FF6A2B; opacity: .24; }
  .glow-b { position: absolute; width: 300px; height: 300px; right: -130px; top: 470px; --g: #2DD4BF; opacity: .16; }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding: calc(var(--sat) + 16px) calc(var(--sar) + var(--gut)) calc(var(--sab) + 130px) calc(var(--sal) + var(--gut)); display: flex; flex-direction: column; gap: 14px; }
  .head { display: flex; align-items: center; gap: 12px; }
  h1 { margin: 0; font-size: 28px; font-weight: 800; letter-spacing: -.035em; flex: 1; }
  .round { width: 44px; height: 44px; border-radius: 50%; border: 0; display: grid; place-items: center; cursor: pointer; flex: none; color: var(--ink); }
  .lvchip { height: 32px; padding: 0 12px; border-radius: 999px; display: flex; align-items: center; gap: 6px; font-size: 12.5px; font-weight: 800; background: rgba(200,242,125,.14); color: var(--win); }
  .hero { border-radius: 28px; padding: 18px; background: linear-gradient(140deg, #F2541B 0%, #D42A63 55%, #5B34D6 100%); position: relative; overflow: hidden; color: #fff; }
  .shine { position: absolute; inset: 0; background: radial-gradient(80% 60% at 100% 0%, rgba(255,255,255,.28), transparent 60%); }
  .herorow { position: relative; display: flex; gap: 16px; align-items: center; }
  .ringbox { position: relative; width: 132px; height: 132px; flex: none; }
  .ring { transition: stroke-dasharray 1s var(--spring); }
  .ringtext { position: absolute; inset: 0; display: grid; place-items: center; text-align: center; }
  .pct { font-size: 32px; font-weight: 800; line-height: 1; }
  .cap { font-size: 11px; font-weight: 700; color: rgba(255,255,255,.85); margin-top: 3px; }
  .kicker { margin: 0; color: rgba(255,255,255,.85); }
  .htitle { font-size: 22px; font-weight: 800; letter-spacing: -.03em; margin-top: 2px; }
  .hamt { font-size: 15px; font-weight: 800; margin-top: 8px; }
  .hamt span { font-weight: 600; opacity: .8; }
  .hsub { font-size: 12px; font-weight: 600; opacity: .85; margin-top: 2px; }
  .hchips { position: relative; display: flex; gap: 8px; margin-top: 14px; flex-wrap: wrap; }
  .hchips span { font-size: 11.5px; font-weight: 700; padding: 6px 10px; border-radius: 999px; background: rgba(0,0,0,.24); }
  .miles { border-radius: 24px; padding: 6px 16px; }
  .mile { display: flex; align-items: center; gap: 12px; padding: 10px 0; border-bottom: 1px solid rgba(255,255,255,.07); }
  .mile:last-child { border-bottom: 0; }
  .mtick { width: 32px; height: 32px; border-radius: 50%; background: rgba(200,242,125,.14); color: var(--win); display: grid; place-items: center; flex: none; }
  .mt { font-size: 13.5px; font-weight: 700; }
  .ms { font-size: 11.5px; color: rgba(244,244,246,.6); }
  .payin { position: relative; margin-top: 14px; width: 100%; height: 48px; border: 0; border-radius: 16px; background: #fff; color: #101014; font: inherit; font-size: 14.5px; font-weight: 800; display: flex; align-items: center; justify-content: center; gap: 8px; cursor: pointer; }
  .shead { display: flex; justify-content: space-between; align-items: flex-start; gap: 10px; }
  .sright { text-align: right; flex: none; }
  .snow { font-size: 24px; font-weight: 800; }
  .sbars { position: relative; display: flex; gap: 10px; height: 92px; margin-top: 6px; }
  .tline { position: absolute; left: 0; right: 0; border-top: 1.5px dashed rgba(244,244,246,.4); }
  .scol { flex: 1; min-width: 0; height: 100%; display: flex; flex-direction: column; justify-content: flex-end; align-items: center; gap: 4px; }
  .sval { font-size: 10.5px; font-weight: 700; color: rgba(244,244,246,.75); }
  .sbar { width: 100%; max-width: 30px; border-radius: 8px; flex: none; }
  .smonths { display: flex; gap: 10px; font-size: 11px; color: rgba(244,244,246,.6); text-align: center; }
  .smonths span { flex: 1; }
  .card { border-radius: 24px; padding: 16px; display: flex; flex-direction: column; gap: 8px; }
  .ctitle { font-size: 16px; font-weight: 700; }
  .check { display: flex; gap: 10px; align-items: center; font-size: 13.5px; font-weight: 600; }
  .check span { width: 22px; height: 22px; border-radius: 50%; display: grid; place-items: center; background: rgba(255,255,255,.08); font-size: 12px; }
  .check.ok span { background: rgba(200,242,125,.18); color: var(--win); }
  .confirm { height: 42px; border: 0; border-radius: 14px; background: rgba(255,255,255,.1); color: var(--ink); font: inherit; font-size: 13px; font-weight: 800; cursor: pointer; }
  .confirm:disabled { opacity: .5; }
  .reason { height: 44px; border: 0; border-radius: 14px; padding: 0 14px; background: rgba(255,255,255,.08); color: var(--ink); font: inherit; font-size: 14px; }
  .plain { height: 44px; border: 0; background: none; color: rgba(244,244,246,.8); font: inherit; font-size: 12.5px; font-weight: 700; cursor: pointer; }
  .split { display: flex; flex-direction: column; gap: 10px; margin-top: 6px; }
  .srow { display: grid; grid-template-columns: 92px 1fr 40px; gap: 10px; align-items: center; }
  .sl { font-size: 12.5px; font-weight: 700; }
  .strack { height: 10px; border-radius: 999px; background: rgba(255,255,255,.08); overflow: hidden; }
  .sfill { height: 100%; border-radius: 999px; }
  .sp { font-size: 13px; font-weight: 800; text-align: right; }
  .ladderhead { display: flex; justify-content: space-between; align-items: baseline; margin-top: 4px; }
  h2 { margin: 0; font-size: 18px; font-weight: 700; letter-spacing: -.02em; }
  .ladder { display: flex; flex-direction: column; gap: 8px; }
  .lv { border: 0; color: var(--ink); font: inherit; text-align: left; border-radius: 20px; padding: 12px 14px; display: block; cursor: pointer; }
  /* The pulse is a second shadow fading in and out: opacity only. */
  .lv.glowing { position: relative; box-shadow: inset 0 0 0 1.5px rgba(255,106,43,.75); }
  .lv.glowing::after { content: ""; position: absolute; inset: 0; border-radius: inherit; pointer-events: none; box-shadow: inset 0 0 0 1.5px rgba(255,106,43,.95), 0 0 26px rgba(255,106,43,.35); animation: glow 2.4s ease-in-out infinite; }
  @keyframes glow { 0%, 100% { opacity: 0; } 50% { opacity: 1; } }
  .lvrow { display: flex; align-items: center; gap: 12px; }
  .badge { width: 36px; height: 36px; border-radius: 12px; display: grid; place-items: center; flex: none; font-size: 14px; font-weight: 800; }
  .lvt { font-size: 14.5px; font-weight: 700; }
  .lvg { font-size: 12px; color: rgba(244,244,246,.66); display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; overflow-wrap: anywhere; }
  .lvs { font-size: 11px; font-weight: 700; padding: 5px 9px; border-radius: 999px; flex: none; }
  .lvd { margin: 10px 0 2px 48px; font-size: 12.5px; line-height: 1.45; color: rgba(244,244,246,.82); }
  .lvd b { color: var(--ink); }
  .mt4 { margin-top: 4px; }
  .rules { line-height: 1.45; color: rgba(244,244,246,.78); }
  .offer { box-shadow: inset 0 0 0 1.5px rgba(139,123,255,.45), 0 10px 30px rgba(0,0,0,.35); }
  .forgive { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
  .forgive .full { grid-column: 1 / -1; border-top: 1px solid rgba(255,255,255,.08); padding-top: 10px; }
  .ft { font-size: 22px; font-weight: 800; margin-top: 4px; }
  .tokens { display: flex; gap: 6px; margin-top: 8px; min-height: 22px; align-items: center; }
  .token { width: 22px; height: 22px; border-radius: 50%; background: #8B7BFF; box-shadow: 0 0 14px rgba(139,123,255,.6); }
  .grow { flex: 1; }
  .min0 { min-width: 0; }
  .muted { color: var(--ink-3); }
  .s { font-size: 12px; }
  .m0 { margin: 0; }
  @media (prefers-reduced-motion: reduce) { .lv.glowing::after { animation: none; } .ring { transition: none; } }
</style>
