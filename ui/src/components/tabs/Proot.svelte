<script lang="ts">
  import { tick } from "svelte";
  import Icon from "../Icon.svelte";
  import { api, type ProotView, type ServerEntry } from "../../lib/api";
  import type { Key } from "../../lib/i18n";
  import { app, t, fail } from "../../lib/store.svelte";

  let { server }: { server: ServerEntry } = $props();

  let v = $state<ProotView | null>(null);
  let input = $state("");
  let sending = $state(false);
  let list: HTMLDivElement | undefined = $state();

  async function load() {
    v = await api.prootView(server.id);
    await scroll();
  }
  $effect(() => {
    server.id;
    load();
  });

  async function scroll() {
    await tick();
    list?.scrollTo({ top: list.scrollHeight, behavior: "smooth" });
  }

  async function run(p: Promise<ProotView>) {
    sending = true;
    app.prootProgress[server.id] = "";
    try {
      v = await p;
    } catch (e) {
      fail(e);
      v = await api.prootView(server.id);
    } finally {
      sending = false;
      await scroll();
    }
  }

  async function send(text?: string) {
    const q = (text ?? input).trim();
    if (!q || sending) return;
    input = "";
    // вопрос сразу виден в чате, не дожидаясь ответа
    if (v) v.view = [...v.view, { kind: "user", text: q, status: "", detail: "" }];
    await scroll();
    await run(api.prootAsk(server.id, q));
  }

  const decide = (approve: boolean) => run(api.prootDecide(server.id, approve));

  async function reset() {
    v = await api.prootReset(server.id);
  }

  function key(e: KeyboardEvent) {
    if (e.key === "Enter" && !e.shiftKey) {
      e.preventDefault();
      send();
    }
  }

  const suggestions = $derived(
    [t("pr.q1"), t("pr.q2"), t("pr.q3"), t("pr.q4")].filter(Boolean),
  );

  // Простой и безопасный Markdown: сначала экранируем, потом размечаем.
  function md(src: string): string {
    const esc = src.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
    const blocks = esc.split(/```/);
    return blocks
      .map((b, i) => {
        if (i % 2 === 1) return `<pre>${b.replace(/^[a-z]*\n/, "")}</pre>`;
        const lines = b.split("\n");
        let html = "";
        let inList = "";
        for (const raw of lines) {
          const line = raw.trimEnd();
          const ul = line.match(/^\s*[-*•]\s+(.*)$/);
          const ol = line.match(/^\s*\d+[.)]\s+(.*)$/);
          const kind = ul ? "ul" : ol ? "ol" : "";
          if (kind !== inList) {
            if (inList) html += `</${inList}>`;
            if (kind) html += `<${kind}>`;
            inList = kind;
          }
          const body = inline(ul ? ul[1] : ol ? ol[1] : line);
          if (kind) html += `<li>${body}</li>`;
          else if (/^#{1,4}\s/.test(line)) html += `<p class="h">${inline(line.replace(/^#+\s/, ""))}</p>`;
          else if (line.trim()) html += `<p>${body}</p>`;
        }
        if (inList) html += `</${inList}>`;
        return html;
      })
      .join("");
  }
  function inline(s: string): string {
    return s
      .replace(/`([^`]+)`/g, "<code>$1</code>")
      .replace(/\*\*([^*]+)\*\*/g, "<b>$1</b>")
      .replace(/(^|[^*])\*([^*\s][^*]*)\*/g, "$1<i>$2</i>");
  }

  const busy = $derived(sending || v?.busy);
  const progress = $derived(app.prootProgress[server.id] || t("pr.thinking"));
</script>

<div class="wrap">
  {#if v?.unavailable}
    <div class="panel intro">
      <div class="logo"><Icon name="spark" size={26} /></div>
      <h3>{t("pr.title")}</h3>
      <p class="muted">{t("pr.about")}</p>
      <p class="warnline small">{v.unavailable}</p>
      <div><button class="btn primary" onclick={() => (app.view = "settings")}><Icon name="settings" size={14} />{t("pr.setup")}</button></div>
    </div>
  {:else if v}
    <div class="chat panel">
      <div class="head">
        <span class="who"><Icon name="spark" size={16} /> Proot</span>
        <span class="muted small">{t("pr.scope", { name: server.name })}</span>
        <span class="grow"></span>
        {#if v.no_tools}<span class="chip warn" title={t("pr.noToolsHint")}>{t("pr.noTools")}</span>{/if}
        <button class="btn sm ghost" disabled={busy || !v.view.length} onclick={reset}><Icon name="trash" size={13} />{t("pr.new")}</button>
      </div>

      <div class="list" bind:this={list}>
        {#if !v.view.length}
          <div class="hello">
            <div class="logo"><Icon name="spark" size={22} /></div>
            <p>{t("pr.hello")}</p>
            <div class="sugg">
              {#each suggestions as s}
                <button class="btn sm" onclick={() => send(s)}>{s}</button>
              {/each}
            </div>
          </div>
        {/if}
        {#each v.view as m, i (i)}
          {#if m.kind === "user"}
            <div class="msg user">{m.text}</div>
          {:else if m.kind === "assistant"}
            <div class="msg bot">{@html md(m.text)}</div>
          {:else if m.kind === "step"}
            <div class="step"><Icon name="search" size={12} />{m.text}</div>
          {:else if m.kind === "action"}
            <div class="action" class:pending={m.status === "pending"}>
              <div class="atitle"><Icon name="sliders" size={14} />{t("pr.proposes")}</div>
              <div class="mono atext">{m.text}</div>
              {#if m.status === "pending"}
                <div class="row">
                  <button class="btn primary sm" disabled={busy} onclick={() => decide(true)}><Icon name="check" size={13} />{t("pr.apply")}</button>
                  <button class="btn sm" disabled={busy} onclick={() => decide(false)}><Icon name="x" size={13} />{t("pr.decline")}</button>
                </div>
              {:else}
                <span class="chip {m.status === 'done' ? 'ok' : m.status === 'failed' ? 'err' : ''}">{t(("pr.st." + m.status) as Key)}</span>
                {#if m.detail && m.status === "failed"}<div class="muted small">{m.detail}</div>{/if}
              {/if}
            </div>
          {:else}
            <div class="msg err">{m.text}</div>
          {/if}
        {/each}
        {#if busy}
          <div class="step live"><span class="dot"></span>{progress}</div>
        {/if}
      </div>

      <div class="input">
        <textarea rows="1" bind:value={input} onkeydown={key} placeholder={t("pr.placeholder")} disabled={!!v.pending}></textarea>
        {#if busy}
          <button class="btn" onclick={() => api.prootStop(server.id)}><Icon name="stop" size={14} /></button>
        {:else}
          <button class="btn primary" disabled={!input.trim() || !!v.pending} onclick={() => send()}><Icon name="send" size={15} /></button>
        {/if}
      </div>
      <p class="muted small note">{t("pr.privacy")}</p>
    </div>
  {/if}
</div>

<style>
  .wrap { height: 100%; display: flex; flex-direction: column; min-height: 0; padding: 14px 16px 16px; box-sizing: border-box; }
  .intro { max-width: 640px; margin: 24px auto; padding: 28px; display: grid; gap: 10px; justify-items: start; }
  .intro h3 { margin: 0; }
  .logo { width: 44px; height: 44px; border-radius: 50%; display: grid; place-items: center; background: var(--accent-soft); color: var(--accent); }
  .chat { flex: 1; min-height: 0; display: flex; flex-direction: column; padding: 0; overflow: hidden; }
  .head { display: flex; align-items: center; gap: 10px; padding: 10px 14px; border-bottom: 1px solid var(--line); }
  .who { display: inline-flex; align-items: center; gap: 6px; font-weight: 600; color: var(--accent); }
  .list { flex: 1; overflow-y: auto; padding: 16px; display: flex; flex-direction: column; gap: 10px; }
  .hello { margin: auto; text-align: center; display: grid; gap: 12px; justify-items: center; max-width: 560px; }
  .hello p { margin: 0; color: var(--muted); }
  .sugg { display: flex; flex-wrap: wrap; gap: 8px; justify-content: center; }
  .msg { max-width: 82%; padding: 9px 13px; border-radius: 14px; line-height: 1.45; white-space: pre-wrap; word-break: break-word; }
  .msg.user { align-self: flex-end; background: var(--accent); color: white; border-bottom-right-radius: 4px; }
  .msg.bot { align-self: flex-start; background: var(--surface-2); border-bottom-left-radius: 4px; white-space: normal; }
  .msg.err { align-self: flex-start; background: color-mix(in srgb, var(--err) 14%, transparent); color: var(--err); }
  .msg.bot :global(p) { margin: 0 0 6px; }
  .msg.bot :global(p:last-child) { margin-bottom: 0; }
  .msg.bot :global(p.h) { font-weight: 700; }
  .msg.bot :global(ul), .msg.bot :global(ol) { margin: 2px 0 6px; padding-left: 20px; }
  .msg.bot :global(code) { font-family: var(--mono); font-size: 0.92em; background: var(--console); padding: 1px 5px; border-radius: 4px; }
  .msg.bot :global(pre) { font-family: var(--mono); font-size: 0.9em; background: var(--console); padding: 8px 10px; border-radius: 6px; overflow-x: auto; white-space: pre; margin: 4px 0; }
  .step { align-self: flex-start; display: inline-flex; align-items: center; gap: 6px; font-size: 12px; color: var(--muted); padding-left: 4px; }
  .step.live { color: var(--accent); }
  .dot { width: 8px; height: 8px; border-radius: 50%; background: var(--accent); animation: pulse 1s infinite ease-in-out; }
  @keyframes pulse { 0%, 100% { opacity: 0.3; transform: scale(0.8); } 50% { opacity: 1; transform: scale(1); } }
  .action { align-self: flex-start; max-width: 82%; border: 1px solid var(--line); border-radius: 12px; padding: 10px 12px; display: grid; gap: 8px; background: var(--surface); }
  .action.pending { border-color: var(--accent-line); box-shadow: 0 0 0 3px var(--accent-soft); }
  .atitle { display: inline-flex; gap: 6px; align-items: center; font-size: 12px; font-weight: 600; color: var(--muted); }
  .atext { font-size: 13px; word-break: break-word; }
  .action .chip { justify-self: start; }
  .input { display: flex; gap: 8px; padding: 10px 12px 4px; border-top: 1px solid var(--line); align-items: flex-end; }
  .input textarea { flex: 1; resize: none; min-height: 38px; max-height: 140px; field-sizing: content; padding: 9px 12px; border-radius: var(--radius); border: 1px solid var(--line); background: var(--surface-2); color: var(--text); font: inherit; }
  .note { margin: 0; padding: 2px 14px 10px; }
</style>
