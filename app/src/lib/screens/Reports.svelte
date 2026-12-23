<script lang="ts">
  // Reports (PLAN §10 Phase 3, §4A). No design file exists for this screen, so it uses the
  // Insights cards and tokens. Everything shown is added up and worded in Rust.
  import { reportsView, payoffView, annualView, csvExport, type ReportsView, type PayoffView, type AnnualView, type ReportBar } from '../ipc';
  import { haptic } from '../haptics';
  import { STATUS_COLOR } from '../status';
  import { take, load } from '../warm';

  interface Props { onback: () => void }
  let { onback }: Props = $props();

  // Fetched just before this page opened (warm.ts), so it arrives with its content.
  const first = take<ReportsView>('reports');
  let v = $state<ReportsView | null>(first);
  const firstPay = take<PayoffView>('payoff1000');
  const firstYear = take<AnnualView>('annual');
  let pay = $state<PayoffView | null>(firstPay);
  let freshPay = firstPay !== null;
  let year = $state<AnnualView | null>(firstYear);
  let extra = $state('1,000');
  let error = $state('');
  let payError = $state('');
  let saved = $state('');
  let pick = $state<number | null>(first ? first.months.length - 1 : null);

  $effect(() => {
    if (!first) load('reports', reportsView).then((r) => { v = r; pick = r.months.length - 1; }).catch((e) => (error = String(e)));
    if (!firstYear) load('annual', () => annualView(null)).then((r) => (year = r)).catch((e) => (error = String(e)));
  });
  $effect(() => {
    const x = extra;
    if (freshPay) { freshPay = false; return; }
    payoffView(x).then((r) => { pay = r; payError = ''; }).catch((e) => (payError = String(e).replace(/^invalid input: /, '')));
  });

  const m = $derived(v && pick !== null ? v.months[pick] : null);
  // Same shades as the Insights donut: status colours mean something, groups don't.
  const G = [['needsBp', 'needs', 'Needs', 'rgba(244,244,246,.92)'], ['motoBp', 'moto', 'Motorcycle', 'rgba(244,244,246,.66)'], ['wantsBp', 'wants', 'Wants', 'rgba(244,244,246,.44)'], ['loansBp', 'loans', 'Loan payments', 'rgba(244,244,246,.24)']] as const;

  async function exportYear() {
    if (!year) return;
    try {
      const r = await csvExport(year.year);
      saved = r.saved ? `Saved ${r.name}` : '';
      if (r.saved) haptic('success');
    } catch (e) { error = String(e); haptic('error'); }
  }
</script>

{#snippet bars(rows: ReportBar[])}
  <div class="bars">
    {#each rows as b, n (n)}
      <div class="brow">
        <span class="bl">{b.label}</span>
        <span class="bt"><i style="transform:scaleX({b.bp / 10000})"></i></span>
        <span class="num bv">{b.text}</span>
      </div>
    {/each}
  </div>
{/snippet}

<main class="page-push" aria-label="Reports">
  <div class="scroll">
    <header class="head">
      <button class="glass press round" aria-label="Back" onclick={onback}>
        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M15 5l-7 7 7 7"></path></svg>
      </button>
      <h1>Reports</h1>
      <span class="round"></span>
    </header>
    {#if error}<p class="err" role="alert">{error}</p>{/if}

    {#if v}
      <section class="glass card">
        <h2>Month by month</h2>
        <div class="cols" role="group" aria-label="Months">
          {#each v.months as x, i (i)}
            <button class="col" class:on={pick === i} aria-pressed={pick === i} aria-label="{x.label}: {x.spent} spent" onclick={() => (pick = i)}>
              <span class="stack">
                {#each [...G].reverse() as [bp, , , c] (bp)}<i style="height:{x[bp] / 100}%;background:{c}"></i>{/each}
              </span>
              <span class="cl">{x.label}</span>
            </button>
          {/each}
        </div>
        {#if m}
          <div class="mhead"><span class="mt">{m.label}{m.partial ? ' so far' : ''}</span><span class="num mt">{m.spent} spent</span></div>
          <div class="kv">
            {#each G as [, k, name, c] (k)}<div><span><i class="sw" style="background:{c}"></i>{name}</span><span class="num">{m[k]}</span></div>{/each}
            <div><span>Income</span><span class="num">{m.income}</span></div>
            <div><span>Moved to savings</span><span class="num">{m.saved}{m.savingsRateText ? ` · ${m.savingsRateText}` : ''}</span></div>
            {#if m.burdenText}<div><span>Loan payments of income</span><span class="num" style="color:{STATUS_COLOR[m.burdenStatus.key]}">{m.burdenStatus.icon} {m.burdenText}</span></div>{/if}
          </div>
        {/if}
        <p class="note">{v.monthNote}</p>
      </section>

      {#if v.incomeMix.length || v.pay.length}
        <section class="glass card">
          <h2>Income</h2>
          {@render bars(v.incomeMix)}
          {#if v.pay.length}
            <div class="kv">
              {#each v.pay as p, n (n)}<div><span>{p.label}</span><span style="color:{STATUS_COLOR[p.status.key]}">{p.status.icon} {p.text}</span></div>{/each}
            </div>
          {/if}
          <p class="note">{v.payNote}</p>
        </section>
      {/if}

      {#if v.week.length}
        <section class="glass card">
          <h2>By day of the week</h2>
          {@render bars(v.week)}
          <p class="note">{v.weekNote}</p>
        </section>
      {/if}

      {#each v.outings as o, n (n)}
        <section class="glass card">
          <div class="row"><h2>{o.name}</h2><span class="muted s">{o.freeText}</span></div>
          <div class="big">{o.averageText}</div>
          <div class="muted s">{o.countText}</div>
          {@render bars(o.parts)}
          {#if o.places.length}<h3>Places</h3>{@render bars(o.places)}{/if}
          <p class="note">{o.trendText}</p>
        </section>
      {/each}

      {#if v.moto}
        <section class="glass card">
          <h2>Motorcycle</h2>
          <div class="big">{v.moto.monthText}</div>
          {@render bars(v.moto.parts)}
          <p class="note">{v.moto.economyText}</p>
          {#if v.moto.warning}<p class="warn"><span aria-hidden="true">!</span>{v.moto.warning}</p>{/if}
          {#if v.moto.prices.length > 1}<h3>Price per liter</h3>{@render bars(v.moto.prices)}{/if}
        </section>
      {/if}

      {#if v.online}
        <section class="glass card">
          <h2>Online orders</h2>
          <div class="big">{v.online.shareText}</div>
          {@render bars(v.online.platforms)}
          <h3>Orders per month</h3>
          {@render bars(v.online.months)}
          {#if v.online.top.length}<h3>Most bought</h3>{@render bars(v.online.top)}{/if}
          <p class="note">{v.online.shippingText}</p>
          {#if v.online.pendingText}<p class="note">{v.online.pendingText}</p>{/if}
          {#if v.online.spikeText}<p class="warn"><span aria-hidden="true">!</span>{v.online.spikeText}</p>{/if}
        </section>
      {/if}

      {#if pay}
        <section class="glass card">
          <h2>Paying debts off</h2>
          <h3>Payments freed as each one ends</h3>
          {#each pay.freed as f, n (n)}
            <div class="free">
              <div class="frow"><span class="fw">{f.when}</span><span class="fn">{f.name}</span><span class="num fa">{f.freed}</span></div>
              <div class="bt"><i style="transform:scaleX({f.bp / 10000})"></i></div>
              <div class="muted s">{f.soFar} a month free by then</div>
            </div>
          {/each}
          <label class="extra">Extra each month ₱<input inputmode="decimal" bind:value={extra} /></label>
          {#if payError}<p class="err">{payError}</p>{/if}
          {#each pay.plans as p, n (n)}
            <div class="plan">
              <div class="frow"><span class="fn"><b>{p.name}</b></span><span class="num fa">{p.doneText}</span></div>
              <div class="muted s">{p.what} · {p.interestText}</div>
              {#if p.order.length}<div class="muted s">{p.order.join(' → ')}</div>{/if}
            </div>
          {/each}
          <p class="note">{pay.note}</p>
        </section>
      {/if}

      {#if v.funds.length}
        <section class="glass card">
          <h2>Savings and funds</h2>
          {#each v.funds as f, n (n)}
            <div class="free">
              <div class="frow"><span class="fn">{f.name}</span><span class="num fa">{f.text}</span></div>
              <div class="bt"><i style="transform:scaleX({f.bp / 10000})"></i></div>
            </div>
          {/each}
        </section>
      {/if}
    {/if}

    {#if year}
      <section class="glass card">
        <div class="row"><h2>Year {year.year}</h2>
          {#if year.years.length > 1}
            <span class="years">{#each year.years as y (y)}<button class="press chip" class:on={y === year.year} onclick={() => annualView(y).then((r) => (year = r))}>{y}</button>{/each}</span>
          {/if}
        </div>
        <div class="kv">
          {#each year.income as l, n (n)}<div><span>{l.name}</span><span class="num">{l.amount}</span></div>{/each}
          <div class="tot"><span>Income</span><span class="num">{year.incomeTotal}</span></div>
          {#each year.spending as l, n (n)}<div><span>{l.name}</span><span class="num">{l.amount}</span></div>{/each}
          <div class="tot"><span>Spending</span><span class="num">{year.spendingTotal}</span></div>
          <div><span>Moved to savings</span><span class="num">{year.saved}</span></div>
        </div>
        <button class="press cta" onclick={exportYear}>Save as CSV, month by month</button>
        {#if saved}<p class="note" role="status">✓ {saved}</p>{/if}
        <p class="note">{year.note}</p>
      </section>
    {/if}
  </div>
</main>

<style>
  main { position: absolute; inset: 0; z-index: 12; background: var(--bg); }
  .scroll { position: absolute; inset: 0; overflow-y: auto; padding: calc(var(--sat) + 16px) calc(var(--sar) + var(--gut)) calc(var(--sab) + 32px) calc(var(--sal) + var(--gut)); display: flex; flex-direction: column; gap: 14px; }
  .scroll > * { flex-shrink: 0; }
  .head, .row { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
  h1 { margin: 0; font-size: 20px; font-weight: 800; letter-spacing: -.03em; }
  h2 { margin: 0; font-size: 15px; font-weight: 800; }
  h3 { margin: 6px 0 0; font-size: 12px; font-weight: 700; color: var(--ink-2); }
  p { margin: 0; }
  .round { width: 44px; height: 44px; border-radius: 50%; border: 0; display: grid; place-items: center; color: var(--ink); cursor: pointer; }
  .card { border-radius: 26px; padding: 18px; display: flex; flex-direction: column; gap: 10px; }
  .big { font-size: 17px; font-weight: 800; letter-spacing: -.02em; }
  .muted { color: var(--ink-3); }
  .s { font-size: 12px; }
  .note { font-size: 12px; line-height: 1.45; color: rgba(244,244,246,.66); }
  .err { color: var(--over); font-size: 12.5px; }
  .warn { display: flex; gap: 8px; font-size: 12.5px; line-height: 1.45; color: var(--watch); }
  .warn span { flex: none; width: 16px; height: 16px; border-radius: 50%; display: grid; place-items: center; font-weight: 900; font-size: 10px; background: var(--watch); color: var(--watch-ink); }
  .cols { display: flex; gap: 8px; height: 150px; }
  .col { flex: 1; min-width: 0; border: 0; padding: 6px 4px; border-radius: 14px; background: transparent; color: var(--ink-3); font: inherit; display: flex; flex-direction: column; gap: 6px; cursor: pointer; }
  .col.on { background: rgba(255,255,255,.08); color: var(--ink); }
  .stack { flex: 1; min-height: 0; display: flex; flex-direction: column; justify-content: flex-end; border-radius: 8px; overflow: hidden; }
  .stack i { display: block; flex: none; }
  .cl { font-size: 11.5px; font-weight: 700; }
  .mhead { display: flex; justify-content: space-between; }
  .mt { font-size: 14px; font-weight: 800; }
  .kv { display: flex; flex-direction: column; gap: 7px; font-size: 13px; }
  .kv > div { display: flex; justify-content: space-between; gap: 12px; }
  .kv > div > span:first-child { color: rgba(244,244,246,.78); min-width: 0; }
  .kv > div > span:last-child { font-weight: 700; text-align: right; flex: none; max-width: 62%; }
  .kv .tot { border-top: 1px solid rgba(255,255,255,.1); padding-top: 7px; margin-bottom: 6px; }
  .sw { display: inline-block; width: 11px; height: 11px; border-radius: 4px; margin-right: 8px; }
  .bars { display: flex; flex-direction: column; gap: 8px; }
  .brow { display: grid; grid-template-columns: minmax(0, 92px) 1fr auto; gap: 10px; align-items: center; font-size: 12.5px; }
  .bl { font-weight: 600; overflow-wrap: anywhere; line-height: 1.25; }
  .bt { display: block; height: 8px; border-radius: 99px; background: rgba(255,255,255,.08); overflow: hidden; }
  .bt i { display: block; height: 100%; border-radius: 99px; background: rgba(244,244,246,.8); transform-origin: left; }
  .bv { font-weight: 700; text-align: right; }
  .free, .plan { display: flex; flex-direction: column; gap: 5px; }
  .plan { border-top: 1px solid rgba(255,255,255,.08); padding-top: 10px; }
  .frow { display: flex; gap: 10px; align-items: baseline; font-size: 13px; }
  .fw { flex: none; width: 66px; color: var(--ink-3); }
  .fn { flex: 1; min-width: 0; font-weight: 600; overflow-wrap: anywhere; }
  .fa { flex: none; font-weight: 800; }
  .extra { display: flex; align-items: center; gap: 10px; font-size: 13px; font-weight: 700; }
  .extra input { flex: 1; min-width: 0; height: 42px; border: 0; border-radius: 12px; padding: 0 12px; background: rgba(255,255,255,.06); color: var(--ink); font: inherit; font-size: 15px; }
  .years { display: flex; gap: 6px; }
  .chip { height: 32px; padding: 0 12px; border: 0; border-radius: 999px; background: rgba(255,255,255,.08); color: var(--ink); font: inherit; font-weight: 700; font-size: 12px; cursor: pointer; }
  .chip.on { background: var(--ink); color: #101014; }
  .cta { height: 46px; border: 0; border-radius: 14px; background: var(--action); color: #fff; font: inherit; font-weight: 800; font-size: 14px; cursor: pointer; }
</style>
