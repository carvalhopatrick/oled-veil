<script lang="ts">
  import { api, type AppConfig, type ZoneAppConfig, type ZoneItem } from '../api/veil';
  import ProcessPickerModal from '../components/ProcessPickerModal.svelte';
  import SectionHeader from '../components/SectionHeader.svelte';
  import Slider from '../components/Slider.svelte';
  import Toggle from '../components/Toggle.svelte';

  interface Props {
    config: AppConfig;
    onchange: (cfg: AppConfig) => void;
    onreset: () => void;
  }
  let { config, onchange, onreset }: Props = $props();

  let selectedAppIdx = $state(0);
  let selectedZoneIdx = $state(0);
  let pickerOpen = $state(false);

  function patch(mutator: (c: AppConfig) => void) {
    const next = structuredClone($state.snapshot(config));
    mutator(next);
    onchange(next);
  }

  let selectedApp = $derived<ZoneAppConfig | undefined>(config.zones.apps[selectedAppIdx]);
  let selectedZone = $derived<ZoneItem | undefined>(selectedApp?.items[selectedZoneIdx]);

  function addApp(exe: string) {
    const clean = exe.trim().toLowerCase();
    if (!clean) return;
    patch((c) => {
      let idx = c.zones.apps.findIndex((a) => a.exe === clean);
      if (idx === -1) {
        c.zones.apps.push({
          exe: clean,
          enabled: true,
          dim_percent: c.zones.default_dim_percent,
          fade_ms: c.zones.default_fade_ms,
          items: [
            {
              id: crypto.randomUUID(),
              name: 'Zone 1',
              enabled: true,
              shape: 'rect',
              x: 0,
              y: 0,
              w: 0.2,
              h: 1.0,
              pinned: false,
              pin_left: 0,
              pin_top: 0,
              pin_right: 0,
              pin_bottom: 0,
              expand_px: { left: 0, top: 0, right: 0, bottom: 0 },
              invert: false,
              undim_on_hover: true,
              hover_return_delay_sec: 2.0,
            },
          ],
        });
        idx = c.zones.apps.length - 1;
      }
      selectedAppIdx = idx;
      selectedZoneIdx = 0;
    });
  }

  function addZoneToSelectedApp() {
    if (!selectedApp) return;
    patch((c) => {
      const app = c.zones.apps[selectedAppIdx];
      app.items.push({
        id: crypto.randomUUID(),
        name: `Zone ${app.items.length + 1}`,
        enabled: true,
        shape: 'rect',
        x: 0.1,
        y: 0.1,
        w: 0.25,
        h: 0.25,
        pinned: false,
        pin_left: 0,
        pin_top: 0,
        pin_right: 0,
        pin_bottom: 0,
        expand_px: { left: 0, top: 0, right: 0, bottom: 0 },
        invert: false,
        undim_on_hover: true,
        hover_return_delay_sec: 2.0,
      });
      selectedZoneIdx = app.items.length - 1;
    });
  }
</script>

<div class="space-y-4">
  <SectionHeader
    title="Custom Zones"
    subtitle="Dim static sidebars, HUD elements, or circular minimaps inside specific apps on protected monitors."
    {onreset}
  />

  <div class="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-white/7 bg-[#151820] p-4">
    <div class="flex items-center gap-3">
      <Toggle
        checked={config.zones.enabled}
        onchange={(v) => patch((c) => (c.zones.enabled = v))}
      />
      <div>
        <div class="text-sm font-medium text-zinc-100">Enable Custom Zones</div>
        <div class="text-xs text-zinc-500">Supports Rectangle & Circle/Ellipse shapes with optional inversion</div>
      </div>
    </div>

    <button
      type="button"
      onclick={() => api.launchZoneEditor()}
      class="rounded-lg bg-[#14B8A6] px-3.5 py-1.5 text-xs font-semibold text-black transition hover:bg-[#2DD4BF]"
    >
      Draw Zones on Screen
    </button>
  </div>

  <div class="grid grid-cols-1 gap-4 @xl:grid-cols-12">
    <!-- Left: Apps & Zone list -->
    <div class="space-y-3 rounded-xl border border-white/7 bg-[#151820] p-3 @xl:col-span-5">
      <div class="flex items-center justify-between">
        <span class="text-xs font-semibold uppercase tracking-wider text-zinc-400">Apps</span>
        <button
          type="button"
          onclick={() => (pickerOpen = true)}
          class="rounded bg-white/5 px-2 py-1 text-xs text-[#2DD4BF] hover:bg-white/10"
        >
          + Add App
        </button>
      </div>

      {#if config.zones.apps.length === 0}
        <p class="py-6 text-center text-xs text-zinc-500">
          No app zones yet. Click "+ Add App" or "Draw Zones on Screen".
        </p>
      {:else}
        <div class="space-y-2">
          {#each config.zones.apps as app, ai}
            <div
              class="rounded-lg border p-2.5 {ai === selectedAppIdx
                ? 'border-[#14B8A6]/40 bg-[#14B8A6]/5'
                : 'border-white/7 bg-black/25'}"
            >
              <div class="flex items-center justify-between gap-2">
                <button
                  type="button"
                  onclick={() => {
                    selectedAppIdx = ai;
                    selectedZoneIdx = 0;
                  }}
                  class="truncate font-mono text-xs font-semibold text-zinc-100"
                >
                  {app.exe}
                </button>
                <div class="flex items-center gap-2">
                  <Toggle
                    checked={app.enabled}
                    onchange={(v) => patch((c) => (c.zones.apps[ai].enabled = v))}
                  />
                  <button
                    type="button"
                    onclick={() =>
                      patch((c) => {
                        c.zones.apps.splice(ai, 1);
                        selectedAppIdx = Math.max(0, selectedAppIdx - 1);
                      })}
                    class="text-xs text-zinc-500 hover:text-red-400"
                  >
                    ×
                  </button>
                </div>
              </div>

              {#if ai === selectedAppIdx}
                <div class="mt-2 space-y-1 border-t border-white/7 pt-2">
                  {#each app.items as z, zi}
                    <button
                      type="button"
                      onclick={() => (selectedZoneIdx = zi)}
                      class="flex w-full items-center justify-between rounded px-2 py-1 text-left text-xs {zi ===
                      selectedZoneIdx
                        ? 'bg-[#14B8A6]/20 text-[#2DD4BF]'
                        : 'text-zinc-300 hover:bg-white/5'}"
                    >
                      <span class="truncate">{z.name}</span>
                      <span class="text-[10px] uppercase text-zinc-500">{z.shape}</span>
                    </button>
                  {/each}
                  <button
                    type="button"
                    onclick={addZoneToSelectedApp}
                    class="mt-1 w-full rounded border border-dashed border-white/15 py-1 text-[11px] text-zinc-400 hover:border-[#14B8A6]/50 hover:text-[#2DD4BF]"
                  >
                    + Add Zone
                  </button>
                </div>
              {/if}
            </div>
          {/each}
        </div>
      {/if}
    </div>

    <!-- Right: Selected Zone Properties -->
    <div class="space-y-4 rounded-xl border border-white/7 bg-[#151820] p-4 @xl:col-span-7">
      {#if selectedApp && selectedZone}
        <div class="space-y-3 border-b border-white/7 pb-3">
          <div class="text-xs font-semibold uppercase tracking-wider text-zinc-400">
            App Settings ({selectedApp.exe})
          </div>
          <div class="grid grid-cols-1 gap-3 @sm:grid-cols-2">
            <Slider
              label="Dim Level"
              value={selectedApp.dim_percent}
              min={0}
              max={100}
              onchange={(v) => patch((c) => (c.zones.apps[selectedAppIdx].dim_percent = v))}
            />
            <Slider
              label="Fade Speed"
              value={selectedApp.fade_ms}
              min={0}
              max={2000}
              step={50}
              unit="ms"
              onchange={(v) => patch((c) => (c.zones.apps[selectedAppIdx].fade_ms = v))}
            />
          </div>
        </div>

        <div class="space-y-3">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <input
              type="text"
              value={selectedZone.name}
              oninput={(e) =>
                patch(
                  (c) =>
                    (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].name =
                      (e.currentTarget as HTMLInputElement).value)
                )}
              class="w-48 max-w-full rounded border border-white/10 bg-[#0B0C0F] px-2.5 py-1 text-sm font-medium text-zinc-100"
            />
            <div class="flex items-center gap-2">
              <div class="inline-flex rounded-lg border border-white/10 bg-[#0B0C0F] p-0.5">
                <button
                  type="button"
                  onclick={() =>
                    patch(
                      (c) => (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].shape = 'rect')
                    )}
                  class="rounded px-2.5 py-1 text-xs {selectedZone.shape === 'rect'
                    ? 'bg-[#14B8A6]/20 text-[#2DD4BF]'
                    : 'text-zinc-400'}"
                >
                  Rectangle
                </button>
                <button
                  type="button"
                  onclick={() =>
                    patch((c) => {
                      const z = c.zones.apps[selectedAppIdx].items[selectedZoneIdx];
                      z.shape = 'circle';
                      z.pinned = false;
                    })}
                  class="rounded px-2.5 py-1 text-xs {selectedZone.shape === 'circle'
                    ? 'bg-[#14B8A6]/20 text-[#2DD4BF]'
                    : 'text-zinc-400'}"
                >
                  Circle
                </button>
              </div>
              <button
                type="button"
                onclick={() =>
                  patch((c) => {
                    c.zones.apps[selectedAppIdx].items.splice(selectedZoneIdx, 1);
                    selectedZoneIdx = Math.max(0, selectedZoneIdx - 1);
                  })}
                class="rounded bg-red-500/15 px-2.5 py-1 text-xs text-red-300 hover:bg-red-500/25"
              >
                Delete
              </button>
            </div>
          </div>

          <div class="grid max-w-md grid-cols-2 gap-2 text-xs @sm:grid-cols-4">
            <label class="space-y-1 text-zinc-400">
              <span>X (0..1)</span>
              <input
                type="number"
                step="0.01"
                value={selectedZone.x}
                oninput={(e) =>
                  patch(
                    (c) =>
                      (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].x = Number(
                        (e.currentTarget as HTMLInputElement).value
                      ))
                  )}
                class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2 py-1 tabular-nums text-zinc-100"
              />
            </label>
            <label class="space-y-1 text-zinc-400">
              <span>Y (0..1)</span>
              <input
                type="number"
                step="0.01"
                value={selectedZone.y}
                oninput={(e) =>
                  patch(
                    (c) =>
                      (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].y = Number(
                        (e.currentTarget as HTMLInputElement).value
                      ))
                  )}
                class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2 py-1 tabular-nums text-zinc-100"
              />
            </label>
            <label class="space-y-1 text-zinc-400">
              <span>W (0..1)</span>
              <input
                type="number"
                step="0.01"
                value={selectedZone.w}
                oninput={(e) =>
                  patch(
                    (c) =>
                      (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].w = Number(
                        (e.currentTarget as HTMLInputElement).value
                      ))
                  )}
                class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2 py-1 tabular-nums text-zinc-100"
              />
            </label>
            <label class="space-y-1 text-zinc-400">
              <span>H (0..1)</span>
              <input
                type="number"
                step="0.01"
                value={selectedZone.h}
                oninput={(e) =>
                  patch(
                    (c) =>
                      (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].h = Number(
                        (e.currentTarget as HTMLInputElement).value
                      ))
                  )}
                class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2 py-1 tabular-nums text-zinc-100"
              />
            </label>
          </div>

          <div class="flex items-center justify-between gap-4 pt-1">
            <span class="text-sm text-zinc-200">Invert (dim entire window except this zone)</span>
            <Toggle
              checked={selectedZone.invert}
              onchange={(v) =>
                patch((c) => (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].invert = v))}
            />
          </div>

          {#if selectedZone.shape === 'rect'}
            <div class="space-y-2 border-t border-white/7 pt-2">
              <div class="flex items-center justify-between gap-4">
                <div>
                  <div class="text-sm text-zinc-200">Edge Pinning (100% DPI px)</div>
                  <div class="text-[11px] text-zinc-500">Fixed pixel offsets from window edges</div>
                </div>
                <Toggle
                  checked={selectedZone.pinned}
                  onchange={(v) =>
                    patch((c) => (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].pinned = v))}
                />
              </div>
              {#if selectedZone.pinned}
                <div class="grid max-w-md grid-cols-2 gap-2 text-xs @sm:grid-cols-4">
                  <label class="space-y-1 text-zinc-400">
                    <span>Left</span>
                    <input
                      type="number"
                      value={selectedZone.pin_left}
                      oninput={(e) =>
                        patch(
                          (c) =>
                            (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].pin_left = Number(
                              (e.currentTarget as HTMLInputElement).value
                            ))
                        )}
                      class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2 py-1 tabular-nums text-zinc-100"
                    />
                  </label>
                  <label class="space-y-1 text-zinc-400">
                    <span>Top</span>
                    <input
                      type="number"
                      value={selectedZone.pin_top}
                      oninput={(e) =>
                        patch(
                          (c) =>
                            (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].pin_top = Number(
                              (e.currentTarget as HTMLInputElement).value
                            ))
                        )}
                      class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2 py-1 tabular-nums text-zinc-100"
                    />
                  </label>
                  <label class="space-y-1 text-zinc-400">
                    <span>Right</span>
                    <input
                      type="number"
                      value={selectedZone.pin_right}
                      oninput={(e) =>
                        patch(
                          (c) =>
                            (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].pin_right = Number(
                              (e.currentTarget as HTMLInputElement).value
                            ))
                        )}
                      class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2 py-1 tabular-nums text-zinc-100"
                    />
                  </label>
                  <label class="space-y-1 text-zinc-400">
                    <span>Bottom</span>
                    <input
                      type="number"
                      value={selectedZone.pin_bottom}
                      oninput={(e) =>
                        patch(
                          (c) =>
                            (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].pin_bottom =
                              Number((e.currentTarget as HTMLInputElement).value))
                        )}
                      class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2 py-1 tabular-nums text-zinc-100"
                    />
                  </label>
                </div>
              {/if}
            </div>
          {/if}

          <div class="space-y-1.5 border-t border-white/7 pt-2">
            <div class="text-xs text-zinc-400">Edge Expand (px at 100% DPI)</div>
            <div class="grid max-w-md grid-cols-2 gap-2 text-xs @sm:grid-cols-4">
              <label class="space-y-1 text-zinc-500">
                <span>Left</span>
                <input
                  type="number"
                  value={selectedZone.expand_px.left}
                  oninput={(e) =>
                    patch(
                      (c) =>
                        (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].expand_px.left =
                          Number((e.currentTarget as HTMLInputElement).value))
                    )}
                  class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2 py-1 tabular-nums text-zinc-100"
                />
              </label>
              <label class="space-y-1 text-zinc-500">
                <span>Top</span>
                <input
                  type="number"
                  value={selectedZone.expand_px.top}
                  oninput={(e) =>
                    patch(
                      (c) =>
                        (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].expand_px.top = Number(
                          (e.currentTarget as HTMLInputElement).value
                        ))
                    )}
                  class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2 py-1 tabular-nums text-zinc-100"
                />
              </label>
              <label class="space-y-1 text-zinc-500">
                <span>Right</span>
                <input
                  type="number"
                  value={selectedZone.expand_px.right}
                  oninput={(e) =>
                    patch(
                      (c) =>
                        (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].expand_px.right =
                          Number((e.currentTarget as HTMLInputElement).value))
                    )}
                  class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2 py-1 tabular-nums text-zinc-100"
                />
              </label>
              <label class="space-y-1 text-zinc-500">
                <span>Bottom</span>
                <input
                  type="number"
                  value={selectedZone.expand_px.bottom}
                  oninput={(e) =>
                    patch(
                      (c) =>
                        (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].expand_px.bottom =
                          Number((e.currentTarget as HTMLInputElement).value))
                    )}
                  class="w-full rounded border border-white/10 bg-[#0B0C0F] px-2 py-1 tabular-nums text-zinc-100"
                />
              </label>
            </div>
          </div>

          <div class="flex items-center justify-between gap-4 border-t border-white/7 pt-2">
            <span class="text-sm text-zinc-200">Undim on hover</span>
            <Toggle
              checked={selectedZone.undim_on_hover}
              onchange={(v) =>
                patch(
                  (c) => (c.zones.apps[selectedAppIdx].items[selectedZoneIdx].undim_on_hover = v)
                )}
            />
          </div>

          {#if selectedZone.undim_on_hover}
            <div class="flex items-center justify-between gap-4 text-xs">
              <span class="text-zinc-400">Hover Return Delay (seconds)</span>
              <input
                type="number"
                step="0.5"
                min="0"
                max="60"
                value={selectedZone.hover_return_delay_sec}
                oninput={(e) =>
                  patch(
                    (c) =>
                      (c.zones.apps[selectedAppIdx].items[
                        selectedZoneIdx
                      ].hover_return_delay_sec = Number((e.currentTarget as HTMLInputElement).value))
                  )}
                class="w-24 rounded border border-white/10 bg-[#0B0C0F] px-2.5 py-1 text-right tabular-nums text-zinc-100"
              />
            </div>
          {/if}
        </div>
      {:else}
        <div class="py-12 text-center text-xs text-zinc-500">
          Select an application and zone on the left to edit its geometry and behavior.
        </div>
      {/if}
    </div>
  </div>
</div>

<ProcessPickerModal open={pickerOpen} onpick={addApp} onclose={() => (pickerOpen = false)} />
