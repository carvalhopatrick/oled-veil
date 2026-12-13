<script lang="ts">
  import { api, type RunningAppInfo } from '../api/veil';

  interface Props {
    open: boolean;
    onpick: (exe: string) => void;
    onclose: () => void;
  }
  let { open, onpick, onclose }: Props = $props();

  let apps = $state<RunningAppInfo[]>([]);
  let filter = $state('');
  let loading = $state(false);

  $effect(() => {
    if (open) {
      loading = true;
      api
        .listRunningApps()
        .then((res) => (apps = res))
        .finally(() => (loading = false));
    }
  });

  let filtered = $derived(
    apps.filter(
      (a) =>
        a.exe.toLowerCase().includes(filter.toLowerCase()) ||
        a.title.toLowerCase().includes(filter.toLowerCase())
    )
  );

  async function browseExe() {
    const exe = await api.pickExeFile();
    if (exe) {
      onpick(exe);
      onclose();
    }
  }
</script>

{#if open}
  <div class="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-xs">
    <div class="flex max-h-[80vh] w-full max-w-lg flex-col rounded-xl border border-white/10 bg-[#151820] shadow-2xl">
      <div class="flex items-center justify-between border-b border-white/7 px-4 py-3">
        <h3 class="text-sm font-semibold text-zinc-100">Pick Running Application</h3>
        <button
          type="button"
          onclick={onclose}
          class="rounded px-2 py-0.5 text-zinc-400 hover:bg-white/10 hover:text-zinc-200"
        >
          ×
        </button>
      </div>

      <div class="flex items-center gap-2 border-b border-white/7 p-3">
        <input
          type="text"
          bind:value={filter}
          placeholder="Filter by exe or window title…"
          class="flex-1 rounded-md border border-white/10 bg-[#0B0C0F] px-3 py-1.5 text-xs text-zinc-100 placeholder-zinc-500 focus:border-[#14B8A6] focus:outline-none"
        />
        <button
          type="button"
          onclick={browseExe}
          class="rounded-md border border-white/10 bg-white/5 px-3 py-1.5 text-xs text-zinc-200 hover:bg-white/10"
        >
          Browse .exe…
        </button>
      </div>

      <div class="flex-1 overflow-y-auto p-2">
        {#if loading}
          <div class="py-8 text-center text-xs text-zinc-500">Scanning running windows…</div>
        {:else if filtered.length === 0}
          <div class="py-8 text-center text-xs text-zinc-500">No matching applications found.</div>
        {:else}
          <div class="space-y-1">
            {#each filtered as app}
              <button
                type="button"
                onclick={() => {
                  onpick(app.exe);
                  onclose();
                }}
                class="flex w-full items-center justify-between rounded-lg px-3 py-2 text-left transition hover:bg-[#14B8A6]/15"
              >
                <div class="min-w-0">
                  <div class="font-mono text-xs font-medium text-zinc-100">{app.exe}</div>
                  <div class="truncate text-[11px] text-zinc-500">{app.title || 'Untitled window'}</div>
                </div>
                <span class="ml-3 shrink-0 text-[11px] text-[#2DD4BF]">Add</span>
              </button>
            {/each}
          </div>
        {/if}
      </div>
    </div>
  </div>
{/if}
