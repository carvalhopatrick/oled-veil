<script lang="ts">
  interface Props {
    label: string;
    value: number;
    min?: number;
    max?: number;
    step?: number;
    unit?: string;
    hint?: string;
    layout?: 'stacked' | 'inline';
    onchange: (value: number) => void;
  }
  let {
    label,
    value,
    min = 0,
    max = 100,
    step = 1,
    unit = '%',
    hint = '',
    layout = 'stacked',
    onchange,
  }: Props = $props();
</script>

{#if layout === 'inline'}
  <div class="flex flex-col gap-2 @md:flex-row @md:items-center @md:justify-between @md:gap-6">
    <div class="min-w-0">
      <div class="text-sm text-zinc-200">{label}</div>
      {#if hint}
        <p class="text-xs text-zinc-500">{hint}</p>
      {/if}
    </div>
    <div class="flex items-center gap-3 @md:w-72 @md:shrink-0">
      <input
        type="range"
        {min}
        {max}
        {step}
        {value}
        oninput={(e) => onchange(Number((e.currentTarget as HTMLInputElement).value))}
        class="h-1.5 flex-1 cursor-pointer appearance-none rounded-lg bg-white/10"
      />
      <span class="min-w-14 shrink-0 rounded bg-white/5 px-2 py-0.5 text-center font-mono text-xs tabular-nums text-[#2DD4BF]">
        {value}{unit}
      </span>
    </div>
  </div>
{:else}
  <div class="max-w-md space-y-1.5">
    <div class="flex items-center justify-between gap-3">
      <span class="text-sm text-zinc-200">{label}</span>
      <span class="min-w-14 shrink-0 rounded bg-white/5 px-2 py-0.5 text-center font-mono text-xs tabular-nums text-[#2DD4BF]">
        {value}{unit}
      </span>
    </div>
    <input
      type="range"
      {min}
      {max}
      {step}
      {value}
      oninput={(e) => onchange(Number((e.currentTarget as HTMLInputElement).value))}
      class="h-1.5 w-full cursor-pointer appearance-none rounded-lg bg-white/10"
    />
    {#if hint}
      <p class="text-xs text-zinc-500">{hint}</p>
    {/if}
  </div>
{/if}
