<script lang="ts">
  import { onDestroy } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import Icon from "../Icon.svelte";
  import Hint from "../Hint.svelte";
  import { api, DEFAULT_REPORT, type Report, type ReportInfo, type ReportSettings, type ServerEntry } from "../../lib/api";
  import { refreshState, status, t, toast, fail } from "../../lib/store.svelte";
  import type { Key } from "../../lib/i18n";

  let { server }: { server: ServerEntry } = $props();

  let info = $state<ReportInfo | null>(null);
  let form = $state<ReportSettings>({ ...DEFAULT_REPORT, ...(server.report ?? {}) });
  let listText = $state((server.report?.reporter_list ?? []).join(", "));
  let showSettings = $state(!server.report?.enabled);
  let saving = $state(false);

  let fType = $state<"" | Report["type"]>("");
  let fStatus = $state<"" | "open" | Report["status"]>("open");
  let fTarget = $state("");
  let q = $state("");
  let selId = $state("");
  let img = $state<{ id: string; uri: string | null; err: string } | null>(null);
  let note = $state("");

  async function load() {
    try {
      info = await api.reportInfo(server.id);
    } catch (e) {
      fail(e);
    }
  }
  load();
  const timer = setInterval(() => !document.hidden && load(), 10000);
  onDestroy(() => clearInterval(timer));

  async function save() {
    saving = true;
    try {
      form.reporter_list = listText.split(/[,\s]+/).map((x) => x.trim()).filter(Boolean);
      form.cooldown_sec = Math.max(3, Math.min(120, Number(form.cooldown_sec) || 10));
      info = await api.reportSave(server.id, $state.snapshot(form) as ReportSettings);
      await refreshState();
      toast(info.restart_needed ? t("rp.savedRestart") : t("rp.saved"), "ok");
    } catch (e) {
      fail(e);
    } finally {
      saving = false;
    }
  }

  async function retry() {
    try {
      info = await api.reportRetry(server.id);
    } catch (e) {
      fail(e);
    }
  }

  let fSig = $state("");
  let showCtx = $state(false);
  const reports = $derived(info?.reports ?? []);
  // сколько репортов с той же ошибкой в консоли
  const sigCount = $derived(reports.reduce((m, r) => (r.signature ? m.set(r.signature, (m.get(r.signature) ?? 0) + 1) : m), new Map<string, number>()));
  async function toAuthor() {
    if (!sel) return;
    try {
      const l = await api.reportIssue(server.id, sel.id);
      if (!l.github) {
        await navigator.clipboard.writeText(l.body).catch(() => {});
        toast(t("rp.issueCopied"), "info");
      }
      await openUrl(l.url);
    } catch (e) {
      fail(e);
    }
  }
  const targets = $derived([...new Map(reports.filter((r) => r.target).map((r) => [r.target, r.target_name || r.target])).entries()].sort((a, b) => a[1].localeCompare(b[1])));
  const shown = $derived(
    reports.filter((r) => {
      if (fType && r.type !== fType) return false;
      if (fStatus === "open" && (r.status === "done" || r.status === "rejected")) return false;
      if (fStatus && fStatus !== "open" && r.status !== fStatus) return false;
      if (fTarget && r.target !== fTarget) return false;
      if (fSig && r.signature !== fSig) return false;
      if (q && !`${r.text} ${r.player} ${r.target_name}`.toLowerCase().includes(q.toLowerCase())) return false;
      return true;
    }),
  );
  const counts = $derived({
    new: reports.filter((r) => r.status === "new").length,
    bug: reports.filter((r) => r.type === "bug" && r.status !== "done" && r.status !== "rejected").length,
  });
  const sel = $derived(reports.find((r) => r.id === selId) ?? null);

  async function select(r: Report) {
    selId = r.id;
    note = r.note ?? "";
    img = null;
    if (r.has_image || r.image_url) {
      img = { id: r.id, uri: null, err: "" };
      try {
        const uri = await api.reportImage(server.id, r.id);
        if (selId === r.id) img = { id: r.id, uri, err: "" };
      } catch (e) {
        if (selId === r.id) img = { id: r.id, uri: null, err: String(e) };
      }
    }
  }

  async function setStatus(st: Report["status"]) {
    if (!sel) return;
    try {
      await api.reportStatus(server.id, sel.id, st, note);
      await load();
    } catch (e) {
      fail(e);
    }
  }
  async function saveNote() {
    if (!sel) return;
    try {
      await api.reportStatus(server.id, sel.id, sel.status, note);
      await load();
      toast(t("rp.noteSaved"), "ok");
    } catch (e) {
      fail(e);
    }
  }
  async function del() {
    if (!sel || !(await ask(t("rp.confirmDelete"), { kind: "warning" }))) return;
    try {
      await api.reportDelete(server.id, sel.id);
      selId = "";
      await load();
    } catch (e) {
      fail(e);
    }
  }

  const when = (r: Report) => (r.time ? new Date(r.time).toLocaleString([], { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" }) : r.id);
  const typeIcon: Record<string, string> = { bug: "alert", feedback: "file", idea: "rocket" };
  const statusCls: Record<string, string> = { new: "accent", progress: "warn", done: "ok", rejected: "" };
  const running = $derived(status(server.id).status !== "stopped");
</script>

<div class="wrapx">
  <!-- ================= настройки ================= -->
  <section class="panel settings">
    <button class="shead" class:open={showSettings} onclick={() => (showSettings = !showSettings)}>
      <Icon name="chevron" size={13} />
      <h3>{t("rp.settings")}</h3>
      {#if info?.settings.enabled}
        {#if !info.kind}
          <span class="chip warn">{t("rp.notInstalled")}</span>
        {:else if info.restart_needed || !info.installed}
          <span class="chip warn">{t("rp.needRestart")}</span>
        {:else}
          <span class="chip ok">{t("rp.on", { kind: info.kind === "mod" ? t("rp.mod") : t("rp.plugin") })}</span>
          {#if info.active}<span class="chip ok">{t("rp.active")}</span>{/if}
        {/if}
      {:else}
        <span class="chip">{t("rp.off")}</span>
      {/if}
      <span class="grow"></span>
      <span class="muted small">{t("rp.cmds")}</span>
    </button>

    {#if showSettings}
      {#if info && !info.kind}
        <p class="warnline small">{info.unsupported}</p>
        {#if info.can_retry}
          <p><button class="btn small" onclick={retry}>{t("rp.retry")}</button> <Hint text={t("rp.retryHint")} /></p>
        {/if}
      {:else}
        <p class="muted small">{info?.kind === "mod" ? t("rp.aboutMod", { build: info?.build ?? "" }) : t("rp.aboutPlugin")}</p>
        {#if info && info.kind === "mod" && !info.exact}<p class="warnline small">{t("rp.approx", { build: info.build })}</p>{/if}
        {#if info && info.settings.enabled && info.installed && !info.active && status(server.id).status === "running"}<p class="warnline small">{t("rp.notActive")}</p>{/if}
        {#if info && info.kind && !info.embedded}<p class="warnline small">{t("rp.notEmbedded")}</p>{/if}
        <label class="check"><input type="checkbox" bind:checked={form.enabled} />{t("rp.enable")}</label>
        {#if form.enabled}
          <div class="grid2">
            <label class="field">
              <span>{t("rp.who")}<Hint text={t("rp.whoHint")} /></span>
              <select bind:value={form.reporters}>
                <option value="all">{t("rp.who.all")}</option>
                <option value="list">{t("rp.who.list")}</option>
                <option value="ops">{t("rp.who.ops")}</option>
              </select>
            </label>
            {#if form.reporters === "list"}
              <label class="field"><span>{t("rp.list")}</span><input bind:value={listText} placeholder="Steve, Alex" /></label>
            {:else}
              <span></span>
            {/if}
          </div>
          <label class="check"><input type="checkbox" bind:checked={form.quick} />{t("rp.quick")}</label>
          <label class="check"><input type="checkbox" bind:checked={form.reminder} />{t("rp.reminder")}<Hint text={t("rp.reminderHint")} /></label>
          {#if form.reminder}
            <div class="grid2 indent">
              <label class="field">
                <span>{t("rp.cooldown", { s: form.cooldown_sec })}</span>
                <input type="range" min="3" max="120" step="1" bind:value={form.cooldown_sec} />
              </label>
              <label class="field">
                <span>{t("rp.remindTo")}</span>
                <select bind:value={form.reminder_to}>
                  <option value="all">{t("rp.remindTo.all")}</option>
                  <option value="reporters">{t("rp.remindTo.reporters")}</option>
                  <option value="ops">{t("rp.remindTo.ops")}</option>
                </select>
              </label>
              <label class="field span2"><span>{t("rp.text")}</span><input bind:value={form.reminder_text} placeholder={t("rp.textDefault")} maxlength="60" /></label>
            </div>
          {/if}
          <label class="check"><input type="checkbox" bind:checked={form.notify_new} />{t("rp.notify")}</label>
          <label class="check"><input type="checkbox" bind:checked={form.notify_player} />{t("rp.notifyPlayer")}</label>
        {/if}
        <div class="row">
          <button class="btn primary sm" disabled={saving} onclick={save}>{saving ? "…" : t("act.save")}</button>
          {#if running && info?.restart_needed}<span class="muted small">{t("rp.restartHint")}</span>{/if}
        </div>
      {/if}
    {/if}
  </section>

  <!-- ================= репорты ================= -->
  <div class="layout">
    <div class="listcol">
      <div class="filters">
        <div class="search">
          <Icon name="search" size={13} />
          <input placeholder={t("rp.search")} bind:value={q} />
        </div>
        <div class="seg">
          <button class:on={fType === ""} onclick={() => (fType = "")}>{t("rp.all")}</button>
          {#each ["bug", "feedback", "idea"] as const as k}
            <button class:on={fType === k} onclick={() => (fType = k)}>{t(`rp.type.${k}` as Key)}</button>
          {/each}
        </div>
        <div class="row">
          <select bind:value={fStatus}>
            <option value="open">{t("rp.fOpen")}</option>
            <option value="">{t("rp.fAll")}</option>
            {#each ["new", "progress", "done", "rejected"] as s}<option value={s}>{t(`rp.st.${s}` as Key)}</option>{/each}
          </select>
          <select bind:value={fTarget}>
            <option value="">{t("rp.fAnyTarget")}</option>
            {#each targets as [id, name]}<option value={id}>{name}</option>{/each}
          </select>
        </div>
        <p class="muted small">{t("rp.counts", { n: reports.length, new: counts.new, bug: counts.bug })}</p>
        {#if fSig}<p class="small"><span class="chip warn">{t("rp.sameError")}</span> <button class="btn sm ghost" onclick={() => (fSig = "")}>{t("rp.showAll")}</button></p>{/if}
      </div>
      <div class="list scroll">
        {#each shown as r (r.id)}
          <button class="item" class:active={selId === r.id} class:fresh={r.status === "new"} onclick={() => select(r)}>
            <span class="ti t-{r.type}"><Icon name={typeIcon[r.type] ?? "file"} size={13} /></span>
            <span class="txt">
              <span class="line1"><b>{r.player}</b>{#if r.target_name}<span class="muted"> · {r.target_name}</span>{/if}</span>
              <span class="line2">{r.text}</span>
            </span>
            <span class="meta">
              <span class="muted small">{when(r)}</span>
              {#if r.image_url || r.has_image}<Icon name="file" size={11} />{/if}
              {#if r.signature && (sigCount.get(r.signature) ?? 0) > 1}<span class="chip warn tiny" title={r.signature}>×{sigCount.get(r.signature)}</span>{/if}
            </span>
          </button>
        {:else}
          <div class="empty small">{reports.length ? t("rp.noMatch") : t("rp.none")}</div>
        {/each}
      </div>
    </div>

    <div class="detail scroll">
      {#if sel}
        <div class="dhead">
          <span class="chip t-{sel.type}">{t(`rp.type.${sel.type}` as Key)}</span>
          <span class="chip {statusCls[sel.status]}">{t(`rp.st.${sel.status}` as Key)}</span>
          <span class="grow"></span>
          <button class="btn ghost sm icon danger" title={t("rp.delete")} onclick={del}><Icon name="trash" size={14} /></button>
        </div>
        <div class="who">
          <img src={`https://mc-heads.net/avatar/${encodeURIComponent(sel.player)}/40`} alt="" width="40" height="40" onerror={(e) => ((e.currentTarget as HTMLImageElement).style.visibility = "hidden")} />
          <div>
            <b>{sel.player}</b>
            <div class="muted small">{when(sel)} · {sel.source === "quick" ? "/repo" : "/report"}</div>
          </div>
        </div>
        <dl>
          <dt>{t("rp.about")}</dt><dd>{sel.target_name || t("rp.notSet")}</dd>
          <dt>{t("rp.where")}</dt><dd class="mono">{sel.world} {sel.x} {sel.y} {sel.z}</dd>
        </dl>
        <p class="text">{sel.text}</p>
        {#if sel.signature}
          <div class="sig small">
            <span class="muted">{t("rp.error")}</span> <span class="mono">{sel.signature}</span>
            {#if (sigCount.get(sel.signature) ?? 0) > 1}<button class="btn sm" onclick={() => (fSig = sel!.signature)}>{t("rp.similar", { n: sigCount.get(sel.signature) ?? 0 })}</button>{/if}
          </div>
        {/if}
        {#if sel.context}
          <button class="btn sm ghost ctxbtn" onclick={() => (showCtx = !showCtx)}><Icon name="terminal" size={13} />{t("rp.context")}</button>
          {#if showCtx}<pre class="ctx">{sel.context}</pre>{/if}
        {/if}
        {#if img}
          {#if img.uri}
            <a class="shot" href={sel.image_url || undefined} target="_blank" rel="noreferrer"><img src={img.uri} alt="" /></a>
          {:else if img.err}
            <p class="warnline small">{img.err}{#if sel.image_url} — <span class="mono">{sel.image_url}</span>{/if}</p>
          {:else}
            <p class="muted small">{t("rp.loadingImg")}</p>
          {/if}
        {/if}
        <div class="row wrap">
          {#each ["new", "progress", "done", "rejected"] as const as st}
            <button class="btn sm" class:primary={sel.status === st} onclick={() => setStatus(st)}>{t(`rp.st.${st}` as Key)}</button>
          {/each}
        </div>
        <label class="field">
          <span>{t("rp.note")}</span>
          <textarea rows="3" bind:value={note} maxlength="2000" placeholder={t("rp.notePh")}></textarea>
        </label>
        <div class="row wrap">
          <button class="btn sm" disabled={note === (sel.note ?? "")} onclick={saveNote}>{t("rp.saveNote")}</button>
          {#if sel.target && sel.target !== "minecraft"}<button class="btn sm" onclick={toAuthor}><Icon name="link" size={13} />{t("rp.toAuthor")}</button>{/if}
        </div>
        {#if sel.status === "done" || sel.status === "rejected"}
          <p class="muted small">{sel.notified ? t("rp.notified") : info?.settings.notify_player ? t("rp.willNotify") : ""}</p>
        {/if}
      {:else}
        <div class="empty small">{reports.length ? t("rp.pick") : t("rp.howTo")}</div>
      {/if}
    </div>
  </div>
</div>

<style>
  .tiny { font-size: 10px; padding: 0 5px; }
  .sig { display: flex; flex-wrap: wrap; gap: 6px; align-items: center; word-break: break-all; }
  .ctxbtn { justify-self: start; }
  .ctx { font-family: var(--mono); font-size: 11px; background: var(--console); padding: 8px 10px; border-radius: 6px; max-height: 260px; overflow: auto; white-space: pre-wrap; word-break: break-all; margin: 0; }
  .wrapx { flex: 1; min-height: 0; display: flex; flex-direction: column; gap: 12px; padding: 12px 16px 14px; overflow: auto; }
  .settings { padding: 10px 16px; display: grid; gap: 10px; }
  .settings p { margin: 0; }
  .shead { display: flex; align-items: center; gap: 10px; padding: 2px 0; border: 0; background: none; color: inherit; font: inherit; cursor: pointer; text-align: left; }
  .shead h3 { font-size: 0.98em; }
  .shead :global(svg) { transition: transform calc(0.15s * var(--anim-k)); }
  .shead.open :global(svg) { transform: rotate(90deg); }
  .grid2 { display: grid; grid-template-columns: 1fr 1fr; gap: 10px 16px; max-width: 760px; }
  .grid2.indent { margin-left: 26px; }
  .span2 { grid-column: 1 / -1; }
  .small { font-size: 0.85em; }
  .warnline { color: var(--warn); }
  .layout { flex: 1; min-height: 440px; display: grid; grid-template-columns: minmax(300px, 420px) 1fr; gap: 14px; }
  .listcol { min-height: 0; display: flex; flex-direction: column; gap: 8px; }
  .filters { display: grid; gap: 6px; }
  .filters p { margin: 0; }
  .filters select { height: 2em; flex: 1; min-width: 0; }
  .search { position: relative; color: var(--muted); }
  .search :global(svg) { position: absolute; left: 9px; top: 50%; transform: translateY(-50%); }
  .search input { padding-left: 28px; height: 2em; width: 100%; }
  .seg { display: flex; padding: 3px; background: var(--surface-2); border-radius: calc(var(--radius) * 0.8); }
  .seg button { flex: 1; padding: 4px 8px; border: 0; border-radius: calc(var(--radius) * 0.6); background: none; color: var(--muted); font: inherit; font-size: 0.85em; cursor: pointer; }
  .seg button.on { background: var(--surface); color: var(--text); box-shadow: 0 1px 2px rgb(0 0 0 / 0.15); }
  .list { flex: 1; min-height: 0; display: grid; align-content: start; gap: 2px; }
  .item { display: flex; align-items: flex-start; gap: 10px; padding: 8px 10px; border: 1px solid transparent; border-radius: var(--radius); background: none; color: inherit; font: inherit; text-align: left; cursor: pointer; }
  .item:hover { background: var(--surface); }
  .item.active { background: var(--accent-soft); border-color: var(--accent-line); }
  .item.fresh .line1 b::after { content: ""; display: inline-block; width: 6px; height: 6px; margin-left: 6px; border-radius: 50%; background: var(--accent); vertical-align: middle; }
  .ti { flex: none; width: 24px; height: 24px; display: grid; place-items: center; border-radius: 50%; margin-top: 2px; }
  .t-bug { color: var(--err); background: color-mix(in srgb, var(--err) 14%, transparent); }
  .t-feedback { color: var(--warn); background: color-mix(in srgb, var(--warn) 14%, transparent); }
  .t-idea { color: var(--info); background: color-mix(in srgb, var(--info) 14%, transparent); }
  .txt { flex: 1; min-width: 0; display: grid; gap: 2px; }
  .line1 { font-size: 0.9em; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .line2 { font-size: 0.85em; color: var(--muted); display: -webkit-box; -webkit-line-clamp: 2; line-clamp: 2; -webkit-box-orient: vertical; overflow: hidden; }
  .meta { display: grid; justify-items: end; gap: 4px; color: var(--muted); flex: none; }
  .detail { min-height: 0; display: flex; flex-direction: column; gap: 12px; padding: 14px 16px; border: 1px solid var(--line); border-radius: var(--radius); background: var(--surface); }
  .dhead { display: flex; align-items: center; gap: 8px; }
  .who { display: flex; align-items: center; gap: 10px; }
  .who img { border-radius: 6px; image-rendering: pixelated; background: var(--surface-2); }
  dl { display: grid; grid-template-columns: auto 1fr; gap: 4px 14px; margin: 0; font-size: 0.9em; }
  dt { color: var(--muted); }
  dd { margin: 0; }
  .text { margin: 0; white-space: pre-wrap; overflow-wrap: anywhere; user-select: text; line-height: 1.5; }
  .shot img { max-width: 100%; max-height: 420px; border-radius: 8px; border: 1px solid var(--line); display: block; }
  textarea { resize: vertical; }
  @media (max-width: 1000px) { .layout { grid-template-columns: 1fr; } .grid2 { grid-template-columns: 1fr; } }
</style>
