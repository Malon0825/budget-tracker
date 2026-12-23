<script lang="ts">
  // Spends read from the conversation (design/Assistant.dc.html): saved only on a yes.
  import type { Msg } from '../chat.svelte';

  interface Props {
    msg: Msg;
    onlog: () => void;
    onedit?: () => void;
  }
  let { msg, onlog, onedit }: Props = $props();
</script>

<div class="items">
  {#each msg.items ?? [] as it, j (j)}
    <div class="it"><span>{it.categoryLabel}{#if it.share === 'split'}{' · split'}{:else if it.share === 'partner'}{' · for partner'}{/if}</span><span class="num amt">{it.amountDisplay}</span></div>
  {/each}
</div>
{#if msg.done}
  <div class="done">{msg.done === 'logged' ? '✓ Logged' : '✕ Not logged'}</div>
{:else}
  <div class="btns">
    <button class="press yes" onclick={onlog}>Yes, log it</button>
    {#if onedit}<button class="press edit" onclick={onedit}>Edit</button>{/if}
  </div>
{/if}

<style>
  .items { display: flex; flex-direction: column; gap: 8px; margin-top: 10px; }
  .it { display: flex; justify-content: space-between; align-items: center; gap: 12px; padding: 10px 12px; border-radius: 14px; background: rgba(255,255,255,.05); font-size: 13px; font-weight: 600; }
  .amt { font-size: 14px; font-weight: 800; }
  .btns { display: flex; gap: 8px; margin-top: 12px; }
  .btns button { flex: 1; height: 44px; border: 0; border-radius: 14px; font: inherit; font-weight: 700; font-size: 14px; cursor: pointer; }
  .yes { background: var(--action); color: #fff; box-shadow: 0 8px 20px rgba(255,106,43,.35); }
  .edit { background: rgba(255,255,255,.08); color: var(--ink); }
  .done { margin-top: 10px; font-size: 12px; color: var(--ink-3); }
</style>
