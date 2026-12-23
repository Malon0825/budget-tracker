<script lang="ts">
  // Today (design/Today.dc.html), a drill-in from Home's Today card (x-axis push entrance).
  import { todayView, pickupNothingBought, settleShared, quickAddView, type TodayView, type Choice, type QuickAddView } from '../ipc';
  import { haptic } from '../haptics';
  import { STATUS_COLOR, STATUS_INK, pct } from '../status';
  import { take, load } from '../warm';

  interface Props {
    onback: () => void;
    /** Opens Quick add, with a category picked when a tile was tapped. */
    onadd: (categoryId?: number) => void;
    onall?: () => void;
    /** Changes when something was saved elsewhere. */
    reload?: number;
  }
  let { onback, onadd, onall, reload = 0 }: Props = $props();

  // Quick-add tiles (design/Today.dc.html): the first eight quick categories.
  const quick = take<QuickAddView>('quick');
  let tiles = $state<Choice[]>(quick?.categories.slice(0, 8) ?? []);
  if (!quick) load('quick', quickAddView).then((q) => (tiles = q.categories.slice(0, 8))).catch(() => {});

  // Fetched just before this page opened (warm.ts), so it arrives with its content.
  const first = take<TodayView>('today');
  let v = $state<TodayView | null>(first);
  let fresh = first !== null;
  let error = $state('');
  let tick = $state(0);
  // Day picker (§10 Daily log): null is today.
  let date = $state<string | null>(null);
  let todayDate = $state('');
  $effect(() => {
    if (v && date === null) todayDate = v.date;
  });
  $effect(() => {
    void tick;
    void reload;
    const day = date;
    if (fresh) { fresh = false; return; }
    (day === null ? load('today', () => todayView(null)) : todayView(day))
      .then((r) => (v = r))
      .catch((e) => (error = String(e)));
  });

  async function act(f: () => Promise<unknown>) {
    try {
      await f();
      haptic('success');
      tick += 1;
    } catch (e) {
      error = String(e);
      haptic('error');
    }
  }
</script>

<main class="page-push" aria-label="Today">
  <div aria-hidden="true" class="drift glow-a glow-soft"></div>
  <div class="scroll">
    <header class="head">
      <button class="glass press round" aria-label="Back" onclick={onback}>
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M15 5l-7 7 7 7"></path></svg>
      </button>
      <div class="center daynav">
        <button class="press arrow" aria-label="Previous day" disabled={!v} onclick={() => v && (date = v.prevDate)}>‹</button>
        <div><h1>{v?.title ?? 'Today'}</h1><div class="sub">{v?.titleSub ?? ''}</div></div>
        <button class="press arrow" aria-label="Next day" disabled={!v?.nextDate} onclick={() => v?.nextDate && (date = v.nextDate === todayDate ? null : v.nextDate)}>›</button>
      </div>
      <span class="round"></span>
    </header>

    {#if error}
      <section class="glass card"><p class="muted">Couldn't load: {error}</p></section>
    {:else if v}
      <section class="glass card">
        <div class="row top">
          <div><p class="lbl muted m0">{v.title === 'Today' ? 'Spent today' : 'Spent'}</p><div class="num big">{v.spentText}</div></div>
          <span role="status" class="badge" style="color:{STATUS_INK[v.status.key]};background:{STATUS_COLOR[v.status.key]}">{v.status.icon} {v.status.word} · {v.overText}</span>
        </div>
        <div class="stack">
          <div class="gw glide lq lq-dark seg" style="width:{pct(v.needsBp)};background:rgba(244,244,246,.9)"></div>
          <div class="gw glide lq lq-dark seg" style="width:{pct(v.wantsBp)};background:rgba(244,244,246,.55);margin-left:2px"></div>
          <div class="gw glide lq lq-dark seg" style="width:{pct(v.motoBp)};background:rgba(244,244,246,.3);margin-left:2px"></div>
          <div class="tick" style="left:{pct(v.budgetBp)};background:{STATUS_COLOR[v.status.key]}"></div>
        </div>
        <div class="legend">
          <span><i style="background:rgba(244,244,246,.9)"></i>Needs {v.needsText}</span>
          <span><i style="background:rgba(244,244,246,.55)"></i>Wants {v.wantsText}</span>
          <span><i style="background:rgba(244,244,246,.3)"></i>Motorcycle {v.motoText}</span>
        </div>
        <div class="hours" role="img" aria-label="Spending by hour today">
          {#each v.hours as h, i (i)}
            <div class="hcol"><div class="gh glide {h * 70 >= 14 ? 'lqv' : ''} hbar" style="height:{Math.max(4, h * 70)}px;--c:{STATUS_COLOR[v.status.key]};background:{h > 0 ? STATUS_COLOR[v.status.key] : 'rgba(255,255,255,.08)'}"></div></div>
          {/each}
        </div>
        <div class="axis"><span>7 AM</span><span>12 NN</span><span>4 PM</span><span>8 PM</span></div>
      </section>

      {#if v.pickup}
        <section class="pickup">
          <div class="row">
            <div class="prow">
              <div class="picon" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><circle cx="6" cy="17" r="3"></circle><circle cx="18" cy="17" r="3"></circle><path d="M9 17h6l-3-7h4M6 17l3-7h3"></path></svg></div>
              <div><div class="ptitle">{v.pickup.title}</div></div>
            </div>
            <div class="num pamt">{v.pickup.shareText}</div>
          </div>
          <div class="pchips">
            {#each v.pickup.chips as c, n (n)}<span>{c}</span>{/each}
            <span>Your share {v.pickup.shareText}</span>
          </div>
          {#if v.outingBudgetText && v.outingBudgetStatus}
            <div class="obud" style="color:{STATUS_COLOR[v.outingBudgetStatus.key]}">{v.outingBudgetStatus.icon} {v.outingBudgetText}</div>
          {/if}
        </section>
      {/if}

      {#if v.pickupPrompt === 'ask'}
        <section class="glass card prompt">
          <div class="ptitle2">{v.weekend ? 'Went out today?' : 'Pickup run today'}</div>
          <p class="muted s m0">{v.weekend ? 'Log what the outing cost, or record a free day.' : 'Bought anything on the way home? Log it, or record a ₱0 day.'}</p>
          <div class="pbtns">
            <button class="press pbtn add" onclick={() => onadd()}>Log it</button>
            <button class="press pbtn" onclick={() => act(pickupNothingBought)}>{v.weekend ? 'Free day' : 'Nothing bought'}</button>
          </div>
        </section>
      {:else if v.pickupPrompt === 'no_spend'}
        <section class="glass card prompt"><div class="ptitle2">★ {v.weekend ? 'Free day out' : 'Pickup run · nothing bought'}</div><p class="muted s m0">Recorded as a ₱0 day.</p></section>
      {/if}

      {#if v.owedText && v.title === 'Today'}
        <section class="glass card prompt">
          <div class="row"><div class="ptitle2">Shared costs · she owes you</div><div class="num pamt">{v.owedText}</div></div>
          <p class="muted s m0">{v.owedSub}</p>
          <div class="pbtns"><button class="press pbtn" onclick={() => act(settleShared)}>Settled up</button></div>
        </section>
      {/if}

      <section>
        <h2>Quick add</h2>
        {#if tiles.length}
          <div class="tiles">
            {#each tiles as t (t.id)}
              <button class="glass press tile" onclick={() => onadd(t.id)}><span class="ini" aria-hidden="true">{t.label.slice(0, 1)}</span><span class="tl">{t.label}</span></button>
            {/each}
          </div>
        {:else}
          <button class="glass press addbig" onclick={() => onadd()}>+ Add an expense</button>
        {/if}
      </section>

      <section class="list">
        <div class="tl-head"><h2>Timeline</h2><button class="see" onclick={() => onall?.()}>All transactions</button></div>
        {#each v.timeline as t, i (i)}
          <div class="glass trow">
            <div class="time">{t.time}</div>
            <div class="rail"></div>
            <div class="grow min0"><div class="tname">{t.name}</div><div class="muted s">{t.sub}</div></div>
            <div class="num tamt">{t.amount}</div>
          </div>
        {:else}
          <div class="glass trow"><span class="muted">Nothing logged yet today.</span></div>
        {/each}
      </section>
    {/if}
  </div>
</main>

<style>
  main { position: absolute; inset: 0; z-index: 5; background: var(--bg); }
  .glow-a { position: absolute; width: 300px; height: 300px; right: -120px; top: 40px; --g: #C8F27D; opacity: .16; }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding: calc(var(--sat) + 16px) calc(var(--sar) + var(--gut)) calc(var(--sab) + 130px) calc(var(--sal) + var(--gut)); display: flex; flex-direction: column; gap: 14px; }
  .head { display: flex; align-items: center; justify-content: space-between; }
  .round { width: 44px; height: 44px; border-radius: 50%; border: 0; display: grid; place-items: center; cursor: pointer; }
  .center { text-align: center; }
  h1 { margin: 0; font-size: 20px; font-weight: 800; letter-spacing: -.03em; }
  h2 { margin: 4px 0 10px; font-size: 18px; font-weight: 700; letter-spacing: -.02em; }
  .sub { font-size: 12px; color: var(--ink-2); }
  .card { border-radius: 26px; padding: 18px; }
  .row { display: flex; justify-content: space-between; align-items: center; }
  .top { align-items: flex-start; }
  .m0 { margin: 0; }
  .muted { color: var(--ink-3); }
  .s { font-size: 12px; }
  .big { font-size: 40px; font-weight: 800; line-height: 1.1; margin-top: 4px; }
  .badge { display: flex; align-items: center; gap: 6px; font-size: 11.5px; font-weight: 800; padding: 6px 10px; border-radius: 999px; }
  .stack { position: relative; margin-top: 14px; height: 10px; border-radius: 999px; background: rgba(255,255,255,.08); display: flex; overflow: visible; }
  .seg { height: 100%; }
  .seg:first-child { border-radius: 999px 0 0 999px; }
  .tick { position: absolute; top: -4px; width: 2.5px; height: 18px; border-radius: 2px; }
  .legend { display: flex; gap: 14px; margin-top: 10px; font-size: 12px; color: rgba(244,244,246,.75); flex-wrap: wrap; }
  .legend span { display: flex; align-items: center; gap: 6px; }
  .legend i { width: 8px; height: 8px; border-radius: 3px; }
  .hours { display: flex; align-items: flex-end; gap: 4px; height: 70px; margin-top: 16px; }
  .hcol { flex: 1; display: flex; flex-direction: column; justify-content: flex-end; height: 100%; }
  .hbar { border-radius: 5px; }
  .axis { display: flex; justify-content: space-between; font-size: 11px; color: rgba(244,244,246,.6); margin-top: 6px; }
  .pickup { border-radius: 26px; padding: 16px; background: #C8F27D; color: #12160A; }
  .prow { display: flex; align-items: center; gap: 10px; }
  .picon { width: 40px; height: 40px; border-radius: 13px; background: #12160A; color: #C8F27D; display: grid; place-items: center; }
  .ptitle { font-size: 15px; font-weight: 800; }
  .pamt { font-size: 20px; font-weight: 800; }
  .pchips { display: flex; gap: 8px; margin-top: 12px; flex-wrap: wrap; }
  .pchips span { font-size: 12px; font-weight: 700; padding: 6px 10px; border-radius: 999px; background: rgba(18,22,10,.12); }
  .prompt { display: flex; flex-direction: column; gap: 8px; }
  .ptitle2 { font-size: 15px; font-weight: 800; }
  .pbtns { display: flex; gap: 8px; margin-top: 4px; }
  .pbtn { height: 40px; padding: 0 16px; border: 0; border-radius: 999px; font-size: 13px; font-weight: 800; background: rgba(255,255,255,.08); color: var(--ink); cursor: pointer; }
  .pbtn.add { background: var(--action); color: #fff; }
  .tiles { display: grid; grid-template-columns: repeat(4, 1fr); gap: 8px; }
  .tile { height: 72px; border: 0; border-radius: 16px; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 6px; color: var(--ink); font: inherit; cursor: pointer; padding: 0 4px; }
  .ini { width: 26px; height: 26px; border-radius: 8px; display: grid; place-items: center; background: rgba(255,255,255,.1); font-size: 12px; font-weight: 800; }
  .tl { font-size: 11px; font-weight: 700; max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .addbig { width: 100%; height: 56px; border: 0; border-radius: 18px; font-size: 14px; font-weight: 700; color: var(--ink); cursor: pointer; }
  .list { display: flex; flex-direction: column; gap: 10px; }
  .list h2 { margin-bottom: 0; }
  .tl-head { display: flex; justify-content: space-between; align-items: center; }
  .see { min-height: 40px; background: none; border: 0; font-size: 13px; font-weight: 600; color: rgba(244,244,246,.75); cursor: pointer; }
  .trow { border-radius: 20px; padding: 12px 14px; display: flex; align-items: center; gap: 12px; }
  .time { width: 44px; font-size: 11.5px; font-weight: 700; color: var(--ink-2); }
  .rail { width: 4px; align-self: stretch; border-radius: 4px; background: rgba(244,244,246,.3); }
  .grow { flex: 1; }
  .min0 { min-width: 0; }
  .tname { font-size: 14px; font-weight: 700; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .tamt { font-size: 15px; font-weight: 800; }
  .daynav { display: flex; align-items: center; gap: 6px; }
  .arrow { width: 32px; height: 32px; border: 0; border-radius: 50%; background: rgba(255,255,255,.06); color: var(--ink); font-size: 20px; line-height: 1; cursor: pointer; }
  .arrow:disabled { opacity: .25; }
  .obud { display: inline-block; margin-top: 10px; padding: 5px 10px; border-radius: 999px; background: #12160A; font-size: 12px; font-weight: 800; }
</style>
