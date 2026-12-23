<script lang="ts">
  // The one signature animation (PLAN §5.4, §6B): a level reached or a debt closed. The ring
  // closes, the star lands, sparks fly out once. Transform and opacity only; with reduced
  // motion the finished picture shows at once.
  import { onMount } from 'svelte';
  import type { Celebration } from '../ipc';
  import { haptic } from '../haptics';
  import { reducedMotion } from '../motion';
  interface Props { c: Celebration; onclose: () => void }
  let { c, onclose }: Props = $props();
  const SPARKS = Array.from({ length: 12 }, (_, i) => i * 30);
  let btn: HTMLButtonElement | undefined = $state();
  $effect(() => btn?.focus({ preventScroll: true }));
  // Felt as the star lands (.disc below); at once when nothing moves.
  onMount(() => {
    const t = setTimeout(() => haptic('celebrate'), reducedMotion() ? 0 : 320);
    return () => clearTimeout(t);
  });
</script>

<div class="wrap" role="dialog" aria-modal="true" aria-label={c.title}>
  <div class="card">
    <div class="burst" aria-hidden="true">
      {#each SPARKS as a (a)}<span class="ray" style="transform:rotate({a}deg)"><i></i></span>{/each}
      <span class="halo"></span>
      <span class="disc"><svg width="54" height="54" viewBox="0 0 24 24" fill="currentColor"><path d="M12 2l2.9 6.3 6.9.7-5.2 4.6 1.5 6.8L12 17l-6.1 3.4 1.5-6.8L2.2 9l6.9-.7z"></path></svg></span>
    </div>
    <h2>{c.title}</h2>
    <p>{c.line}</p>
    <button bind:this={btn} class="press" onclick={onclose}>Nice</button>
  </div>
</div>

<style>
  .wrap { position: absolute; inset: 0; z-index: 60; display: grid; place-items: center; padding: 24px; background: rgba(7,7,10,.82); animation: in .25s ease-out both; }
  .card { width: 100%; max-width: 340px; border-radius: 28px; padding: 26px 22px 20px; text-align: center; background: #17171D; color: var(--ink); animation: up .5s var(--spring) both; }
  .burst { position: relative; width: 150px; height: 150px; margin: 0 auto 14px; }
  .disc { position: absolute; inset: 27px; border-radius: 50%; display: grid; place-items: center; background: var(--win); color: #12210A; animation: land .6s .12s var(--spring) both; }
  .halo { position: absolute; inset: 14px; border-radius: 50%; border: 4px solid var(--win); opacity: .35; animation: halo .8s .2s ease-out both; }
  .ray { position: absolute; inset: 0; }
  .ray i { position: absolute; left: 50%; top: 0; width: 5px; height: 12px; margin-left: -2.5px; border-radius: 3px; background: var(--win); animation: spark .7s .3s ease-out both; }
  .ray:nth-child(3n) i { background: #FF6A2B; }
  h2 { margin: 0; font-size: 23px; font-weight: 800; letter-spacing: -.03em; }
  p { margin: 8px 0 18px; font-size: 14px; line-height: 1.45; color: rgba(244,244,246,.78); }
  button { width: 100%; height: 50px; border: 0; border-radius: 16px; background: #FF6A2B; color: #1A0D05; font: inherit; font-size: 15px; font-weight: 800; cursor: pointer; }
  @keyframes in { from { opacity: 0; } }
  @keyframes up { from { opacity: 0; transform: translateY(26px) scale(.94); } }
  @keyframes land { from { opacity: 0; transform: scale(.2) rotate(-40deg); } }
  @keyframes halo { from { opacity: 0; transform: scale(.5); } }
  @keyframes spark { from { opacity: 0; transform: translateY(52px) scaleY(.4); } }
  @media (prefers-reduced-motion: reduce) { .wrap, .card, .disc, .halo, .ray i { animation: none; } }
</style>
