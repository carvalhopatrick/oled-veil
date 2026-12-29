<script lang="ts">
  import type { MonitorLiveStatus } from '../api/veil';
  import Toggle from './Toggle.svelte';

  interface Props {
    monitors: MonitorLiveStatus[];
    ontoggle: (id: string, protect: boolean) => void;
    ontoggleHdr: (id: string) => void;
    onremoveDisconnected: (id: string) => void;
  }
  let { monitors, ontoggle, ontoggleHdr, onremoveDisconnected }: Props = $props();

  let connected = $derived(monitors.filter((m) => m.connected));
  let disconnected = $derived(monitors.filter((m) => !m.connected));
</script>

<div class="space-y-3">
  {#if connected.length === 0}
    <div class="flex h-28 items-center justify-center rounded-xl border border-white/7 bg-[#0B0C0F] text-xs text-zinc-500">
      No connected displays detected.
    </div>
  {:else}
    <div class="space-y-2">
      {#each connected as m, idx}
        <div
          class="flex flex-wrap items-center justify-between gap-3 rounded-xl border px-3.5 py-3 transition-all {m.protected
            ? 'border-[#14B8A6]/50 bg-[#14B8A6]/10'
            : 'border-white/7 bg-[#0B0C0F]'}"
        >
          <div class="flex min-w-0 items-center gap-3">
            <div
              class="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg border text-sm font-bold {m.protected
                ? 'border-[#14B8A6]/60 bg-[#14B8A6]/20 text-[#2DD4BF]'
                : 'border-white/10 bg-white/5 text-zinc-300'}"
            >
              {idx + 1}
            </div>
            <div class="min-w-0">
              <div class="flex flex-wrap items-center gap-2">
                <span class="truncate text-sm font-semibold text-zinc-100">
                  {m.friendly_name}
                </span>
                {#if m.is_primary}
                  <span class="rounded bg-white/10 px-1.5 py-0.5 text-[10px] font-medium text-zinc-200">
                    Primary
                  </span>
                {/if}
                {#if m.hdr_supported}
                  <span
                    class="rounded px-1.5 py-0.5 text-[10px] font-medium {m.hdr_enabled
                      ? 'bg-amber-500/20 text-amber-300'
                      : 'bg-white/10 text-zinc-400'}"
                  >
                    {m.hdr_enabled ? 'HDR' : 'SDR (HDR Ready)'}
                  </span>
                {:else}
                  <span class="rounded bg-white/5 px-1.5 py-0.5 text-[10px] text-zinc-500">SDR</span>
                {/if}
              </div>
              <div class="mt-0.5 text-xs text-zinc-400">
                {m.gdi_name.replace(/^\\\\\.\\/, '')} · {m.rect.right - m.rect.left}×{m.rect.bottom - m.rect.top} · {m.refresh_hz} Hz · {Math.round(m.dpi_scale * 100)}%
              </div>
            </div>
          </div>

          <div class="flex items-center gap-3">
            <button
              type="button"
              disabled={!m.hdr_supported}
              onclick={() => ontoggleHdr(m.id)}
              class="rounded-lg border px-2.5 py-1 text-xs font-medium transition disabled:cursor-not-allowed disabled:opacity-40 {m.hdr_enabled
                ? 'border-amber-500/50 bg-amber-500/15 text-amber-300 hover:bg-amber-500/25'
                : 'border-white/10 bg-white/5 text-zinc-300 hover:bg-white/10'}"
              title={m.hdr_supported
                ? `Toggle HDR for ${m.friendly_name}`
                : `${m.friendly_name} does not support HDR`}
            >
              {m.hdr_supported ? (m.hdr_enabled ? 'HDR On' : 'HDR Off') : 'No HDR'}
            </button>

            {#if m.protected}
              <span class="text-xs font-medium text-[#2DD4BF]">Protected</span>
            {/if}
            <Toggle checked={m.protected} onchange={(v) => ontoggle(m.id, v)} />
          </div>
        </div>
      {/each}
    </div>
  {/if}

  {#if disconnected.length > 0}
    <div class="rounded-lg border border-white/7 bg-[#0B0C0F] p-3">
      <div class="mb-2 text-xs font-medium text-zinc-400">Disconnected Protected Displays</div>
      <div class="flex flex-wrap gap-2">
        {#each disconnected as d}
          <div class="flex items-center gap-2 rounded-md border border-white/10 bg-black/30 px-2.5 py-1 text-xs text-zinc-400">
            <span>{d.friendly_name} (Disconnected)</span>
            <button
              type="button"
              onclick={() => onremoveDisconnected(d.id)}
              class="text-zinc-500 hover:text-red-400"
              title="Remove saved monitor"
            >
              ×
            </button>
          </div>
        {/each}
      </div>
    </div>
  {/if}
</div>
