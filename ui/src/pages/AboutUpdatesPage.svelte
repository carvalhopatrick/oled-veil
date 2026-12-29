<script lang="ts">
  import { api, type AppConfig, type LiveSnapshot } from '../api/veil';
  import SectionHeader from '../components/SectionHeader.svelte';
  import Toggle from '../components/Toggle.svelte';

  const REPO_URL = 'https://github.com/carvalhopatrick/oled-veil';
  const RELEASES_URL = 'https://github.com/carvalhopatrick/oled-veil/releases';
  const KOFI_URL = 'https://ko-fi.com/C8Q22CCME3';

  interface Props {
    config: AppConfig;
    snapshot: LiveSnapshot | null;
    onchange: (cfg: AppConfig) => void;
  }
  let { config, snapshot, onchange }: Props = $props();

  function patch(mutator: (c: AppConfig) => void) {
    const next = structuredClone($state.snapshot(config));
    mutator(next);
    onchange(next);
  }

  function formatDate(raw: string | null | undefined): string {
    if (!raw) return '—';
    const datePart = raw.includes('T') ? raw.slice(0, 10) : raw;
    const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(datePart);
    if (!match) return raw;
    const dt = new Date(Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3])));
    if (Number.isNaN(dt.getTime())) return raw;
    return dt.toLocaleDateString('en-US', {
      year: 'numeric',
      month: 'short',
      day: 'numeric',
      timeZone: 'UTC',
    });
  }

  let updateStatus = $derived(snapshot?.update_status ?? null);
  let isChecking = $derived(updateStatus?.state === 'checking');
  let releaseUrl = $derived(updateStatus?.latest_url ?? RELEASES_URL);
</script>

<div class="space-y-4">
  <SectionHeader
    title="About / Updates"
    subtitle="Version information, GitHub release checks, and supporting OLED Veil."
  />

  <!-- App Identity -->
  <div class="rounded-xl border border-white/7 bg-[#151820] p-5">
    <div class="flex flex-col items-start gap-6 sm:flex-row sm:items-center">
      <img src="/logo-neutral-swapped-dark.svg" alt="OLED Veil" class="h-28 w-auto shrink-0 px-2 select-none" />

      <div class="min-w-0 flex-1 space-y-3">
        <div>
          <h2 class="text-base font-semibold text-zinc-100">OLED Veil</h2>
          <p class="mt-0.5 text-xs text-zinc-400">
            Lightweight, portable Windows OLED burn-in protection daemon.
          </p>
        </div>

        <div class="grid max-w-sm grid-cols-2 gap-3 pt-1">
          <div class="rounded-lg border border-white/7 bg-[#101217] px-3 py-2">
            <div class="text-[11px] uppercase tracking-wider text-zinc-500">Version</div>
            <div class="mt-0.5 font-mono text-sm font-medium text-zinc-100">
              v{updateStatus?.current_version ?? '—'}
            </div>
          </div>
          <div class="rounded-lg border border-white/7 bg-[#101217] px-3 py-2">
            <div class="text-[11px] uppercase tracking-wider text-zinc-500">Release Date</div>
            <div class="mt-0.5 text-sm font-medium text-zinc-100">
              {formatDate(updateStatus?.build_date)}
            </div>
          </div>
        </div>

        <div class="flex max-w-sm justify-end pt-0.5">
          <button
            type="button"
            onclick={() => api.openExternalUrl(REPO_URL)}
            class="inline-flex items-center gap-1.5 text-xs text-zinc-400 transition hover:text-[#2DD4BF]"
          >
            <span>github.com/carvalhopatrick/oled-veil</span>
            <span aria-hidden="true">↗</span>
          </button>
        </div>
      </div>
    </div>
  </div>

  <!-- Updates -->
  <div class="space-y-4 rounded-xl border border-white/7 bg-[#151820] p-5">
    <div class="flex items-center justify-between gap-4">
      <div>
        <div class="text-sm font-medium text-zinc-200">Notify on new versions</div>
        <div class="text-xs text-zinc-500">
          Check GitHub Releases on startup and alert when a newer release is available
        </div>
      </div>
      <Toggle
        checked={config.system.notify_updates}
        onchange={(v) => patch((c) => (c.system.notify_updates = v))}
      />
    </div>

    <div class="flex flex-wrap items-center justify-between gap-3 border-t border-white/7 pt-4">
      <div class="flex items-center gap-2 text-xs">
        {#if !updateStatus || updateStatus.state === 'idle'}
          <span class="h-2 w-2 rounded-full bg-zinc-500"></span>
          <span class="text-zinc-400">Automatic checks run on app startup</span>
        {:else if updateStatus.state === 'checking'}
          <span class="h-2 w-2 animate-pulse rounded-full bg-[#2DD4BF]"></span>
          <span class="text-zinc-300">Checking GitHub Releases…</span>
        {:else if updateStatus.state === 'up_to_date'}
          <span class="h-2 w-2 rounded-full bg-emerald-400"></span>
          <span class="text-emerald-300">
            You're up to date{updateStatus.latest_tag ? ` (${updateStatus.latest_tag})` : ''}
          </span>
        {:else if updateStatus.state === 'update_available'}
          <span
            class="h-2 w-2 rounded-full bg-orange-400 shadow-[0_0_8px_rgba(251,146,60,0.8)]"
          ></span>
          <span class="font-medium text-orange-300">New version available</span>
        {:else if updateStatus.state === 'error'}
          <span class="h-2 w-2 rounded-full bg-red-400"></span>
          <span class="text-red-300">{updateStatus.error ?? 'Could not check for updates'}</span>
        {/if}
      </div>

      <button
        type="button"
        disabled={isChecking}
        onclick={() => api.checkForUpdates()}
        class="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs font-medium text-zinc-200 transition hover:border-white/20 hover:bg-white/10 disabled:cursor-not-allowed disabled:opacity-50"
      >
        {isChecking ? 'Checking…' : 'Check now'}
      </button>
    </div>

    {#if updateStatus?.state === 'update_available'}
      <div
        class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-orange-400/30 bg-orange-500/10 p-3.5"
      >
        <div class="space-y-0.5">
          <div class="flex items-center gap-2">
            <span class="text-sm font-semibold text-orange-200">
              {updateStatus.latest_tag ?? `v${updateStatus.latest_version}`}
            </span>
            {#if updateStatus.is_prerelease}
              <span
                class="rounded-full bg-orange-400/20 px-2 py-0.5 text-[10px] font-medium text-orange-200 ring-1 ring-orange-400/30"
              >
                Pre-release
              </span>
            {/if}
          </div>
          <div class="text-xs text-orange-200/75">
            {#if updateStatus.latest_published_at}
              Released {formatDate(updateStatus.latest_published_at)}
            {:else}
              A newer release is available on GitHub
            {/if}
          </div>
        </div>

        <button
          type="button"
          onclick={() => api.openExternalUrl(releaseUrl)}
          class="rounded-lg bg-orange-400/20 px-3.5 py-1.5 text-xs font-medium text-orange-100 ring-1 ring-orange-400/40 transition hover:bg-orange-400/30"
        >
          View on GitHub ↗
        </button>
      </div>
    {/if}
  </div>

  <!-- Support / Ko-fi -->
  <div class="rounded-xl border border-white/7 bg-[#151820] p-5">
    <div class="flex flex-wrap items-center justify-between gap-4">
      <div>
        <div class="text-sm font-medium text-zinc-200">Support the development</div>
        <div class="text-xs text-zinc-500">
          OLED Veil is free and open-source. Enjoying it? Fuel future updates on Ko-fi.
        </div>
      </div>

      <button
        type="button"
        onclick={() => api.openExternalUrl(KOFI_URL)}
        class="inline-flex items-center gap-2 rounded-lg bg-[#14B8A6]/15 px-4 py-2 text-xs font-medium text-[#2DD4BF] ring-1 ring-[#14B8A6]/35 transition hover:bg-[#14B8A6]/25"
      >
        <img src="/kofi_symbol.png" alt="" class="h-4 w-4 object-contain" />
        <span>Support on Ko-fi</span>
        <span aria-hidden="true">↗</span>
      </button>
    </div>
  </div>
</div>
