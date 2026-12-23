<script lang="ts">
  // One tab page: a scrolling column that starts below the status bar (PLAN §6C).
  // `.page-tab` gives the fade-through entrance from motion.css.
  import type { Snippet } from 'svelte';

  interface Props {
    label: string;
    children: Snippet;
  }
  let { label, children }: Props = $props();
</script>

<main class="page-tab" aria-label={label}>
  <div class="scroll">
    {@render children()}
  </div>
</main>

<style>
  main {
    position: absolute;
    inset: 0;
  }
  .scroll {
    position: absolute;
    inset: 0;
    overflow-y: auto;
    padding: calc(var(--sat) + 16px) calc(var(--sar) + var(--gut)) calc(var(--sab) + 130px) calc(var(--sal) + var(--gut));
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
</style>
