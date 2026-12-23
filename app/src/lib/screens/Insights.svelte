<script lang="ts">
  // Insights (design/Insights.dc.html): budgets by pace, where it went, level targets and
  // the month day by day. Reports (month on month, outings, debts…) open from here.
  import Screen from '../components/Screen.svelte';
  import { insightsView, type InsightsView } from '../ipc';
  import { STATUS_COLOR, STATUS_INK } from '../status';
  import { take, load } from '../warm';

  interface Props { onreports?: () => void }
  let { onreports }: Props = $props();

  type Range = 'period' | 'month' | 'year';
  const RANGES: [Range, string][] = [['period', 'Pay period'], ['month', 'Month'], ['year', 'Year']];
  let range = $state<Range>('month');
  // Fetched just before this page opened (warm.ts), so it arrives with its content.
  const first = take<InsightsView>('insights');
  let v = $state<InsightsView | null>(first);
  let fresh = first !== null;
  let error = $state('');

  $effect(() => {
    const r = range;
    if (fresh) { fresh = false; return; }
    (r === 'month' ? load('insights', () => insightsView(r)) : insightsView(r))
      .then((x) => (v = x))
      .catch((e) => (error = String(e)));
  });

  // Learning: slices in shades of the learning grey, separated by thin gaps (drawing only).
  const SHADES = ['rgba(244,244,246,.92)', 'rgba(244,244,246,.72)', 'rgba(244,244,246,.55)', 'rgba(244,244,246,.4)', 'rgba(244,244,246,.28)', 'rgba(244,244,246,.18)'];
  let donut = $derived.by(() => {
    if (!v || v.parts.length === 0) return 'rgba(255,255,255,.08)';
    let acc = 0;
    const stops = v.parts.map((p, i) => {
      const a = acc;
      acc += p.pct;
      return `${SHADES[i % SHADES.length]} ${a}% ${acc - 0.8}%, #101015 ${acc - 0.8}% ${acc}%`;
    });
    return `conic-gradient(${stops.join(', ')})`;
  });
</script>

<Screen label="Insights">
  <header class="head">
    <h1>Insights</h1>
  </header>
  <div class="glass seg" role="tablist" aria-label="Time range">
    {#each RANGES as [k, label] (k)}
      <button role="tab" aria-selected={range === k} class:on={range === k} onclick={() => (range = k)}>{label}</button>
    {/each}
  </div>

  {#if error}
    <section class="glass card"><p>{error}</p></section>
  {:else if v}
    <section class="glass card">
      <div class="row"><h2>Budgets · pace</h2><span class="muted s">{v.paceNote}</span></div>
      {#if v.bullets.length}
        <div class="bullets">
          {#each v.bullets as b, n (n)}
            <div>
              <div class="bhead">
                <span class="bname">{b.name}</span>
                <span class="bnums"><span class="num bs">{b.spent}</span><span class="num bb">/ {b.budget}</span><span class="bw" style="color:{STATUS_COLOR[b.status.key]}">{b.status.icon} {b.status.word}</span></span>
              </div>
              <div class="btrack" style="background:linear-gradient(90deg,rgba(52,211,153,.13) 0 {b.watchBp / 100}%,rgba(255,192,70,.15) {b.watchBp / 100}% {b.overBp / 100}%,rgba(255,92,92,.15) {b.overBp / 100}% 100%)">
                <div class="bfill gw lq" style="width:{b.fillBp / 100}%;background-color:{STATUS_COLOR[b.status.key]}"></div>
                <div class="btick" style="left:calc({b.tickBp / 100}% - 1px)"></div>
                <div class="bend" style="left:calc({b.endBp / 100}% - 1px)"></div>
              </div>
              <div class="bnote">{b.note}</div>
            </div>
          {/each}
        </div>
        <div class="blegend">
          <span><i class="lt"></i>Usual by today</span>
          <span><i class="le"></i>Budget</span>
          <span>Budgets are learned · nothing to set</span>
        </div>
      {:else}
        <p class="muted s">Budgets appear once there's spending history to learn from.</p>
      {/if}
    </section>
    <section class="glass card">
      <div class="row"><h2>Where it went</h2><span class="muted s">{v.rangeText}</span></div>
      <div class="donutrow">
        <div class="donut" role="img" aria-label="Where it went, by group: {v.parts.map((p) => `${p.name} ${p.pctText}`).join(', ')}">
          <div class="sweep" aria-hidden="true" style="background:{donut}"></div>
          <div class="hole"><div class="num total">{v.totalText}</div><div class="muted xs">spent</div></div>
        </div>
        <div class="legend">
          {#each v.parts as p, i (i)}
            <div class="lrow">
              <span class="sw" style="background:{SHADES[i % SHADES.length]}"></span>
              <span class="ln">{p.name}</span>
              <span class="num lp">{p.pctText}</span>
            </div>
          {:else}
            <p class="muted s m0">Nothing logged in this range yet.</p>
          {/each}
        </div>
      </div>
      <p class="note"><span class="badge" style="background:{STATUS_COLOR[v.status.key]};color:{STATUS_INK[v.status.key]}">{v.status.icon} {v.status.word}</span> {v.note}</p>
    </section>

    {#if v.targets.length}
      <section class="glass card">
        <div class="row"><h2>{v.targetsTitle}</h2><span class="muted s">last 30 days</span></div>
        <div class="targets">
          {#each v.targets as t, n (n)}
            <div class="trow">
              <span class="tn">{t.name}</span>
              <div class="ttrack">
                <div class="tfill gw" style="width:{t.fillBp / 100}%;background:{STATUS_COLOR[t.status.key]}"></div>
                <div class="tmark" style="left:calc({t.markBp / 100}% - 1px)"></div>
              </div>
              <span class="tv"><span class="num">{t.valueText}</span> <span class="muted">{t.goalText}</span></span>
              <span class="ti" style="color:{STATUS_COLOR[t.status.key]}" aria-label={t.status.word}>{t.status.icon}</span>
            </div>
          {/each}
        </div>
      </section>
    {/if}
    {#if range === 'month'}
      <section class="glass card">
        <div class="row"><h2>{v.heatTitle}</h2><span class="muted s">vs. each day's usual</span></div>
        <div class="wk">{#each ['M', 'T', 'W', 'T', 'F', 'S', 'S'] as d, i (i)}<span>{d}</span>{/each}</div>
        <div class="heat">
          {#each v.heat as h, i (i)}
            <div class="cell" title={h.tip} aria-label={h.tip || undefined}
              style="background:{h.status ? STATUS_COLOR[h.status.key] : h.day ? 'rgba(255,255,255,.04)' : 'transparent'};color:{h.status ? STATUS_INK[h.status.key] : 'rgba(244,244,246,.35)'};box-shadow:{h.today ? '0 0 0 2px #F4F4F6' : 'none'}">
              {#if h.day}<span>{h.day}</span><span class="ic">{h.status && h.status.key !== 'ok' && h.status.key !== 'learn' ? h.status.icon : ''}</span>{/if}
            </div>
          {/each}
        </div>
        <div class="hlegend">
          {#each [['win', '★ Ahead / no spend'], ['ok', '✓ On track'], ['watch', '! Watch'], ['over', '▲ Over']] as [k, t] (k)}
            <span><i style="background:{STATUS_COLOR[k as 'win']}"></i>{t}</span>
          {/each}
        </div>
      </section>
    {/if}
    <button class="glass card press more" onclick={onreports}>
      <span class="grow"><b>Reports</b><span class="muted s">Months, pay, outings, motorcycle, online orders, debts, the year</span></span>
      <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" aria-hidden="true"><path d="M9 5l7 7-7 7"></path></svg>
    </button>
  {/if}
</Screen>

<style>
  .head { display: flex; align-items: center; justify-content: space-between; min-height: 44px; }
  h1 { margin: 0; font-size: 28px; font-weight: 800; letter-spacing: -0.035em; }
  h2 { margin: 0; font-size: 17px; font-weight: 700; }
  .seg { border-radius: 999px; padding: 5px; display: flex; gap: 4px; }
  .seg button { flex: 1; height: 38px; border: 0; border-radius: 999px; font: inherit; font-weight: 700; font-size: 13px; background: transparent; color: rgba(244,244,246,.7); cursor: pointer; }
  .seg button.on { background: var(--ink); color: #101014; box-shadow: 0 4px 14px rgba(0,0,0,.35); }
  .card { border-radius: 26px; padding: 18px; display: flex; flex-direction: column; gap: 8px; }
  .row { display: flex; justify-content: space-between; align-items: baseline; }
  .donutrow { display: flex; align-items: center; gap: clamp(10px, 4vw, 16px); margin-top: 6px; }
  .donut { position: relative; width: clamp(104px, 34vw, 146px); height: auto; aspect-ratio: 1; border-radius: 50%; flex: none; }
  .sweep { position: absolute; inset: 0; border-radius: 50%; animation: sweep .9s var(--e-in) .2s backwards; }
  @keyframes sweep { from { transform: rotate(-90deg) scale(.86); opacity: 0; } }
  .hole { position: absolute; inset: 22px; border-radius: 50%; background: #101015; box-shadow: inset 0 0 0 1px rgba(255,255,255,.06); display: flex; flex-direction: column; align-items: center; justify-content: center; }
  .total { font-size: 21px; font-weight: 800; }
  .legend { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 7px; }
  .lrow { display: flex; align-items: center; gap: 7px; font-size: 12.5px; }
  .sw { width: 16px; height: 16px; border-radius: 5px; flex: none; }
  .ln { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; color: rgba(244,244,246,.85); }
  .lp { font-weight: 800; }
  .note { margin: 4px 0 0; font-size: 12px; line-height: 1.45; color: rgba(244,244,246,.66); }
  .badge { font-size: 11px; font-weight: 800; padding: 3px 8px; border-radius: 999px; }
  .bullets { display: flex; flex-direction: column; gap: 15px; margin-top: 6px; }
  .bhead { display: flex; justify-content: space-between; align-items: baseline; font-size: 13px; margin-bottom: 7px; gap: 8px; }
  .bname { font-weight: 700; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .bnums { display: flex; align-items: baseline; gap: 6px; flex: none; }
  .bs { font-weight: 800; }
  .bb { font-size: 11.5px; color: rgba(244,244,246,.55); }
  .bw { font-size: 11px; font-weight: 800; min-width: 62px; text-align: right; }
  .btrack { position: relative; height: 10px; border-radius: 999px; }
  .bfill { height: 100%; border-radius: 999px; }
  .btick { position: absolute; top: -4px; width: 2.5px; height: 18px; border-radius: 2px; background: #fff; }
  .bend { position: absolute; top: -2px; width: 1.5px; height: 14px; background: rgba(244,244,246,.45); }
  .bnote { font-size: 11.5px; color: rgba(244,244,246,.62); margin-top: 6px; }
  .blegend { display: flex; gap: 12px; margin-top: 8px; font-size: 10.5px; color: rgba(244,244,246,.6); }
  .blegend span { display: flex; align-items: center; gap: 5px; }
  .lt { width: 2.5px; height: 12px; background: #fff; border-radius: 2px; }
  .le { width: 1.5px; height: 12px; background: rgba(244,244,246,.45); }
  .targets { display: flex; flex-direction: column; gap: 10px; margin-top: 6px; }
  .trow { display: grid; grid-template-columns: 62px 1fr auto 16px; gap: 10px; align-items: center; font-size: 12.5px; }
  .tn { font-weight: 700; }
  .ttrack { position: relative; height: 8px; border-radius: 999px; background: rgba(255,255,255,.08); }
  .tfill { height: 100%; border-radius: 999px; }
  .tmark { position: absolute; top: -3px; width: 2px; height: 14px; background: #fff; border-radius: 1px; }
  .tv { font-size: 11.5px; white-space: nowrap; }
  .ti { font-weight: 900; text-align: center; }
  .wk, .heat { display: grid; grid-template-columns: repeat(7, minmax(0, 1fr)); gap: 6px; }
  .wk { margin-top: 6px; font-size: 10.5px; color: rgba(244,244,246,.6); text-align: center; }
  .cell { aspect-ratio: 1; border-radius: 9px; display: flex; flex-direction: column; align-items: center; justify-content: center; font-size: 10.5px; font-weight: 700; line-height: 1.05; }
  .cell .ic { font-size: 8.5px; }
  .hlegend { display: flex; gap: 10px; flex-wrap: wrap; margin-top: 6px; font-size: 10.5px; color: rgba(244,244,246,.7); }
  .hlegend span { display: flex; align-items: center; gap: 5px; }
  .hlegend i { width: 10px; height: 10px; border-radius: 3px; }
  .more { flex-direction: row; align-items: center; border: 0; color: var(--ink); font: inherit; text-align: left; cursor: pointer; }
  .more .grow { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 3px; }
  .more b { font-size: 15px; font-weight: 800; }
  .muted { color: var(--ink-3); }
  .s { font-size: 12px; }
  .xs { font-size: 11px; }
  .m0 { margin: 0; }
  p { margin: 0; }
  @media (prefers-reduced-motion: reduce) { .sweep { animation: none; } }
</style>
