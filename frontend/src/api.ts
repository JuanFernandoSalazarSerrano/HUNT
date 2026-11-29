import { Channel, invoke } from "@tauri-apps/api/core";

declare global {
  interface Window { HUNT_TOKEN?: string; __TAURI_INTERNALS__?: unknown }
}

/** Running inside the HUNT desktop window (Rust core, no HTTP server) rather than a browser tab. */
export const DESKTOP: boolean = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const TOKEN: string = window.HUNT_TOKEN || "";

function apiError(d: unknown, status?: number): Error {
  return new Error(typeof d === "string" ? d : d ? JSON.stringify(d) : `HTTP ${status ?? "error"}`);
}

export async function api<T = any>(path: string, opts: { method?: string; body?: unknown } = {}): Promise<T> {
  const hasBody = opts.body !== undefined;
  const method = opts.method || (hasBody ? "POST" : "GET");
  if (DESKTOP) {
    try {
      return await invoke<T>("api", { method, path, body: hasBody ? opts.body : null });
    } catch (e: any) {
      throw apiError(e && typeof e === "object" ? e.detail : e, e?.status);
    }
  }
  const r = await fetch(path, {
    method,
    headers: { "X-Hunt-Token": TOKEN, ...(hasBody ? { "Content-Type": "application/json" } : {}) },
    body: hasBody ? JSON.stringify(opts.body) : undefined,
  });
  const txt = await r.text();
  let data: any;
  try { data = txt ? JSON.parse(txt) : null; } catch { data = txt; }
  if (!r.ok) {
    const d = data && typeof data === "object" ? data.detail : data;
    if (r.status === 403 && d === "missing or bad token")   // the backend restarted and minted a new token
      throw new Error("The HUNT server restarted. Reload this page to reconnect.");
    throw apiError(d, r.status);
  }
  return data as T;
}

type Msg = { ev: string; id?: number; data: string };

/** The EventSource the screens already use, fed by a Rust stream over a Tauri Channel instead of HTTP. */
class DesktopSource {
  onmessage: ((e: MessageEvent) => void) | null = null;
  private ls: Record<string, ((e: MessageEvent) => void)[]> = {};
  private id: Promise<number>;
  private closed = false;

  constructor(path: string) {
    const [p, qs] = path.split("?");
    const job = p.match(/^\/api\/jobs\/([^/]+)\/stream$/);
    const since = Number(new URLSearchParams(qs || "").get("since") || 0);
    const ch = new Channel<Msg>();
    ch.onmessage = (m) => {
      if (this.closed) return;
      const e = new MessageEvent(m.ev, { data: m.data, lastEventId: m.id ? String(m.id) : "" });
      if (m.ev === "message") this.onmessage?.(e);
      else (this.ls[m.ev] || []).forEach((f) => f(e));
    };
    this.id = invoke<number>("stream_open", job ? { kind: "job", job: decodeURIComponent(job[1]), since, ch } : { kind: "events", job: null, since: 0, ch });
    this.id.catch(() => { /* window closing */ });
  }

  addEventListener(t: string, f: (e: MessageEvent) => void) { (this.ls[t] ||= []).push(f); }
  removeEventListener(t: string, f: (e: MessageEvent) => void) { this.ls[t] = (this.ls[t] || []).filter((x) => x !== f); }
  close() {
    if (this.closed) return;
    this.closed = true;
    this.id.then((id) => invoke("stream_close", { id })).catch(() => { /* already gone */ });
  }
}

export function sse(path: string): EventSource {
  if (DESKTOP) return new DesktopSource(path) as unknown as EventSource;
  return new EventSource(`${path}${path.includes("?") ? "&" : "?"}token=${encodeURIComponent(TOKEN)}`);
}

/** Open a target URL in the person's normal browser (the desktop window never navigates away). */
export async function openExternal(url: string): Promise<void> {
  if (!/^https?:\/\//i.test(url)) throw new Error("only http(s) links can be opened");
  if (DESKTOP) {
    const { openUrl } = await import("@tauri-apps/plugin-opener");
    await openUrl(url);
    return;
  }
  window.open(url, "_blank", "noopener,noreferrer");
}

export const enc = encodeURIComponent;

export function ago(ts?: number | null): string {
  if (!ts) return "never";
  const s = Date.now() / 1000 - ts;
  if (s < 60) return `${Math.max(0, Math.floor(s))}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}

export function hhmm(ts?: number | null): string {
  if (!ts) return "";
  const d = new Date(ts * 1000);
  return d.toLocaleString(undefined, { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" });
}
