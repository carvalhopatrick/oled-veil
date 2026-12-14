<script lang="ts">
  interface Props {
    title: string;
    subtitle: string;
    onreset?: () => void;
  }
  let { title, subtitle, onreset }: Props = $props();
  let confirming = $state(false);
</script>

<div class="mb-5 flex flex-wrap items-start justify-between gap-3 border-b border-white/7 pb-4">
  <div>
    <h1 class="text-lg font-semibold tracking-tight text-zinc-100">{title}</h1>
    <p class="mt-0.5 whitespace-pre-line text-xs text-zinc-400">{subtitle}</p>
  </div>
  {#if onreset}
    {#if confirming}
      <div class="flex items-center gap-2">
        <button
          type="button"
          onclick={() => {
            confirming = false;
            onreset();
          }}
          class="rounded-md bg-red-500/20 px-2.5 py-1 text-xs font-medium text-red-300 ring-1 ring-red-500/40 hover:bg-red-500/30"
        >
          Confirm Reset
        </button>
        <button
          type="button"
          onclick={() => (confirming = false)}
          class="rounded-md bg-white/5 px-2.5 py-1 text-xs text-zinc-300 hover:bg-white/10"
        >
          Cancel
        </button>
      </div>
    {:else}
      <button
        type="button"
        onclick={() => (confirming = true)}
        class="rounded-md border border-white/10 bg-white/5 px-2.5 py-1 text-xs text-zinc-400 transition hover:border-white/20 hover:text-zinc-200"
      >
        Reset Section
      </button>
    {/if}
  {/if}
</div>
