<script lang="ts">
  import { api, type AppConfig, type HotkeysConfig, type LiveSnapshot } from '../api/veil';
  import HotkeyRecorder from '../components/HotkeyRecorder.svelte';
  import SectionHeader from '../components/SectionHeader.svelte';
  import Toggle from '../components/Toggle.svelte';

  interface Props {
    config: AppConfig;
    snapshot: LiveSnapshot | null;
    onchange: (cfg: AppConfig) => void;
    onreset: () => void;
  }
  let { config, snapshot, onchange, onreset }: Props = $props();

  function patch(mutator: (c: AppConfig) => void) {
    const next = structuredClone($state.snapshot(config));
    mutator(next);
    onchange(next);
  }

  type StringHotkeyKey = Exclude<keyof HotkeysConfig, 'toggle_monitor_hdr_id'>;

  const hotkeyRows: { key: StringHotkeyKey; label: string }[] = [
    { key: 'open_settings', label: 'Open Settings' },
    { key: 'toggle_manual_dim', label: 'Toggle Manual Dim' },
    { key: 'toggle_manual_blackout', label: 'Toggle Manual Blackout' },
    { key: 'toggle_pause', label: 'Pause / Resume Protection' },
    { key: 'peek_undim', label: 'Peek (Temporarily Clear Dim)' },
    { key: 'toggle_hdr', label: 'Toggle HDR (Protected Monitors)' },
    { key: 'toggle_browser_dim', label: 'Toggle Browser Dimming' },
    { key: 'toggle_taskbar_dim', label: 'Toggle Taskbar Dimming' },
    { key: 'emergency_restore_cursor', label: 'Emergency Restore Cursor & Icons' },
  ];

  let connectedMonitors = $derived((snapshot?.monitors ?? []).filter((m) => m.connected));
  let selectedHdrMonitorMissing = $derived.by(() => {
    const id = config.hotkeys.toggle_monitor_hdr_id;
    return Boolean(id && !connectedMonitors.some((m) => m.id === id));
  });

  let openSettingsEmpty = $derived(config.hotkeys.open_settings.trim() === '');
  let confirmResetAll = $state(false);
</script>

<div class="space-y-4">
  <SectionHeader
    title="Hotkeys & System"
    subtitle="Global Windows keyboard shortcuts and portable daemon system preferences."
    {onreset}
  />

  <!-- Global Hotkeys -->
  <div class="space-y-3 rounded-xl border border-white/7 bg-[#151820] p-4">
    <h2 class="text-sm font-medium text-zinc-200">Global Hotkeys</h2>
    <div class="divide-y divide-white/7">
      {#each hotkeyRows as row}
        <div class="flex flex-wrap items-center justify-between gap-2 py-2.5">
          <span class="text-sm text-zinc-200">{row.label}</span>
          <HotkeyRecorder
            value={config.hotkeys[row.key]}
            onchange={(chord) =>
              patch((c) => {
                c.hotkeys[row.key] = chord;
                if (row.key === 'open_settings' && chord.trim() === '') {
                  c.system.hide_tray_icon = false;
                }
              })}
          />
        </div>
        {#if row.key === 'toggle_hdr'}
          <div class="flex flex-wrap items-center justify-between gap-2 py-2.5">
            <span class="text-sm text-zinc-200">Toggle HDR (Specific Monitor)</span>
            <div class="flex flex-wrap items-center gap-2">
              <select
                value={config.hotkeys.toggle_monitor_hdr_id ?? ''}
                onchange={(e) => {
                  const v = (e.currentTarget as HTMLSelectElement).value;
                  patch((c) => {
                    c.hotkeys.toggle_monitor_hdr_id = v === '' ? null : v;
                  });
                }}
                class="max-w-52 rounded-lg border border-white/10 bg-[#0B0C0F] px-2.5 py-1 text-xs text-zinc-100 outline-none focus:border-[#14B8A6]"
              >
                <option value="">Select monitor…</option>
                {#each connectedMonitors as m}
                  <option value={m.id}>
                    {m.friendly_name}{m.hdr_supported ? '' : ' (No HDR)'}
                  </option>
                {/each}
                {#if selectedHdrMonitorMissing && config.hotkeys.toggle_monitor_hdr_id}
                  {@const savedId = config.hotkeys.toggle_monitor_hdr_id}
                  <option value={savedId}>
                    {config.monitors.known_names[savedId] ?? savedId} (Disconnected)
                  </option>
                {/if}
              </select>
              <HotkeyRecorder
                value={config.hotkeys.toggle_monitor_hdr}
                onchange={(chord) =>
                  patch((c) => {
                    c.hotkeys.toggle_monitor_hdr = chord;
                  })}
              />
            </div>
          </div>
        {/if}
      {/each}
    </div>
  </div>

  <!-- System & Portability -->
  <div class="space-y-4 rounded-xl border border-white/7 bg-[#151820] p-4">
    <h2 class="text-sm font-medium text-zinc-200">System & Portability</h2>

    <div class="flex items-center justify-between gap-4">
      <div>
        <div class="text-sm text-zinc-200">Start with Windows</div>
        <div class="text-xs text-zinc-500">Registers portable executable in HKCU\...\Run</div>
      </div>
      <Toggle
        checked={config.system.start_with_windows}
        onchange={(v) => patch((c) => (c.system.start_with_windows = v))}
      />
    </div>

    <div class="flex items-center justify-between gap-4 border-t border-white/7 pt-3">
      <div>
        <div class="text-sm text-zinc-200">Hide Tray Icon</div>
        <div class="text-xs text-zinc-500">
          {openSettingsEmpty
            ? 'Disabled: bind an "Open Settings" hotkey first so you cannot lock yourself out'
            : 'Use your Open Settings hotkey to open this window'}
        </div>
      </div>
      <Toggle
        checked={config.system.hide_tray_icon}
        disabled={openSettingsEmpty}
        onchange={(v) => patch((c) => (c.system.hide_tray_icon = v))}
      />
    </div>

    <div class="flex items-center justify-between gap-4 border-t border-white/7 pt-3">
      <div>
        <div class="text-sm text-zinc-200">Debug Logging</div>
        <div class="text-xs text-zinc-500">Writes rotating oled-veil.log beside oled-veil.exe</div>
      </div>
      <div class="flex items-center gap-3">
        <button
          type="button"
          onclick={() => api.openLogFolder()}
          class="rounded-lg border border-white/10 bg-white/5 px-2.5 py-1 text-xs text-zinc-200 hover:bg-white/10"
        >
          Open Log Folder
        </button>
        <Toggle
          checked={config.system.debug_logging}
          onchange={(v) => patch((c) => (c.system.debug_logging = v))}
        />
      </div>
    </div>

    <div class="flex flex-wrap items-center justify-between gap-3 border-t border-white/7 pt-3">
      <div class="flex items-center gap-2">
        <button
          type="button"
          onclick={() => api.importConfig()}
          class="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs text-zinc-200 hover:bg-white/10"
        >
          Import config.toml
        </button>
        <button
          type="button"
          onclick={() => api.exportConfig()}
          class="rounded-lg border border-white/10 bg-white/5 px-3 py-1.5 text-xs text-zinc-200 hover:bg-white/10"
        >
          Export config.toml
        </button>
      </div>

      {#if confirmResetAll}
        <div class="flex items-center gap-2">
          <button
            type="button"
            onclick={() => {
              confirmResetAll = false;
              api.resetSection('all');
            }}
            class="rounded-lg bg-red-500/20 px-3 py-1.5 text-xs font-medium text-red-300 ring-1 ring-red-500/40"
          >
            Confirm Reset All
          </button>
          <button
            type="button"
            onclick={() => (confirmResetAll = false)}
            class="rounded-lg bg-white/5 px-3 py-1.5 text-xs text-zinc-300"
          >
            Cancel
          </button>
        </div>
      {:else}
        <button
          type="button"
          onclick={() => (confirmResetAll = true)}
          class="rounded-lg border border-red-500/30 bg-red-500/10 px-3 py-1.5 text-xs text-red-300 hover:bg-red-500/20"
        >
          Reset All Settings
        </button>
      {/if}
    </div>
  </div>
</div>
