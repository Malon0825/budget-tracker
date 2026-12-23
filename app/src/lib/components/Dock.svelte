<script lang="ts">
  // Floating glass dock with four tabs and the raised orange + (design/Main.dc.html).
  // It is an anchor: it never animates during navigation (PLAN §6B.4 rule 2).
  import type { Tab } from '../nav';

  interface Props {
    current: Tab;
    onselect: (tab: Tab) => void;
    onadd: () => void;
    /** Just saved from Quick add: show the tick. */
    ticked?: boolean;
  }
  let { current, onselect, onadd, ticked = false }: Props = $props();
</script>

<nav class="dock glass" aria-label="Main">
  <button class="tab" class:on={current === 'home'} aria-current={current === 'home' ? 'page' : undefined} onclick={() => onselect('home')}>
    {#if current === 'home'}
      <svg width="22" height="22" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6h-6v6H4a1 1 0 0 1-1-1z"></path></svg>
    {:else}
      <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true"><path d="M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6h-6v6H4a1 1 0 0 1-1-1z"></path></svg>
    {/if}
    Home
  </button>
  <button class="tab" class:on={current === 'insights'} aria-current={current === 'insights' ? 'page' : undefined} onclick={() => onselect('insights')}>
    <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M4 20V10M10 20V4M16 20v-7M22 20H2"></path></svg>
    Insights
  </button>
  <button class="fab press" class:ticked aria-label="Add expense" onclick={onadd}>
    {#if ticked}
      <svg class="tick" width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7.5"></path></svg>
    {:else}
      <svg width="26" height="26" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" aria-hidden="true"><path d="M12 5v14M5 12h14"></path></svg>
    {/if}
  </button>
  <button class="tab" class:on={current === 'loans'} aria-current={current === 'loans' ? 'page' : undefined} onclick={() => onselect('loans')}>
    <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><rect x="2" y="5" width="20" height="14" rx="3"></rect><path d="M2 10h20M6 15h4"></path></svg>
    Loans
  </button>
  <button class="tab" class:on={current === 'assistant'} aria-current={current === 'assistant' ? 'page' : undefined} onclick={() => onselect('assistant')}>
    <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3l1.8 4.7L18.5 9.5l-4.7 1.8L12 16l-1.8-4.7L5.5 9.5l4.7-1.8zM19 15l.8 2.2L22 18l-2.2.8L19 21l-.8-2.2L16 18l2.2-.8z"></path></svg>
    Assistant
  </button>
</nav>

<style>
  .dock {
    position: absolute;
    left: calc(var(--sal) + var(--gut) - 6px);
    right: calc(var(--sar) + var(--gut) - 6px);
    bottom: max(16px, calc(var(--sab) + 8px));
    height: 68px;
    border-radius: 24px;
    display: flex;
    align-items: center;
    justify-content: space-around;
    background: linear-gradient(180deg, rgba(255, 255, 255, 0.1), rgba(255, 255, 255, 0.02) 46%, rgba(255, 255, 255, 0.05)), var(--dock-bg);
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.26), inset 0 0 0 1px rgba(255, 255, 255, 0.08), 0 14px 34px rgba(0, 0, 0, 0.5);
    z-index: 10;
    /* The one live blur in the app: pages scroll under the dock. */
    backdrop-filter: blur(22px) saturate(1.5);
  }
  .tab {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 3px;
    font-size: 10.5px;
    font-weight: 600;
    color: var(--ink-2);
    min-width: 48px;
    min-height: 48px;
    justify-content: center;
    background: none;
    border: 0;
    padding: 0;
    cursor: pointer;
  }
  .tab.on {
    font-weight: 700;
    color: var(--action-ink);
  }
  .fab {
    width: 58px;
    height: 58px;
    margin-top: -30px;
    border-radius: 50%;
    border: 0;
    background: var(--action);
    display: grid;
    place-items: center;
    color: #fff;
    cursor: pointer;
    box-shadow: 0 10px 24px rgba(255, 106, 43, 0.5), inset 0 1px 0 rgba(255, 255, 255, 0.35);
  }
  /* Saved: the FAB gives a lime tick (§6B.2) for a moment. */
  .fab.ticked { background: var(--win); color: var(--win-ink); box-shadow: 0 10px 24px rgba(200, 242, 125, 0.45); }
  .tick { animation: tick-pop .5s var(--bounce) backwards; }
  @keyframes tick-pop { from { transform: scale(0); } }
  @media (prefers-reduced-motion: reduce) { .tick { animation: none; } }
</style>
