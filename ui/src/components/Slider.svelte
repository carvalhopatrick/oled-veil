<script lang="ts">
  interface Props {
    label: string;
    value: number;
    min?: number;
    max?: number;
    step?: number;
    unit?: string;
    hint?: string;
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
    onchange,
  }: Props = $props();
</script>

<div class="space-y-1.5">
  <div class="flex items-center justify-between gap-3">
    <span class="text-sm text-zinc-200">{label}</span>
    <span class="rounded bg-white/5 px-2 py-0.5 font-mono text-xs text-[#2DD4BF]">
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
