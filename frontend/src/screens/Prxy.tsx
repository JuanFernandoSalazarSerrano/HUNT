import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ago, api } from "../api";
import { Err, useHunt } from "../ui";

const STATE: Record<string, [string, string]> = {
  up: ["UP", "green"], starting: ["STARTING", "yellow"], "no-listen": ["NOT LISTENING", "red"],
  outside: ["OUTSIDE HUNT", "cyan"], down: ["DOWN", "muted"],
};

/** Clipboard: the async API when the page may use it, else the old select-and-copy. */
async function copy(text: string): Promise<boolean> {
  try { await navigator.clipboard.writeText(text); return true; } catch { /* fall through */ }
  const ta = document.createElement("textarea");
  ta.value = text; ta.style.position = "fixed"; ta.style.opacity = "0";
  document.body.appendChild(ta); ta.select();
  let ok = false;
  try { ok = document.execCommand("copy"); } catch { ok = false; }
  ta.remove();
  return ok;
}

function dur(s?: number | null) {
  if (s == null) return "";
  if (s < 60) return `${Math.floor(s)}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
  return `${Math.floor(s / 86400)}d ${Math.floor((s % 86400) / 3600)}h`;
}

export default function Prxy() {
  const { flash } = useHunt();
  const qc = useQueryClient();
  const q = useQuery({ queryKey: ["proxies"], queryFn: () => api("/api/proxies"), refetchInterval: 15000 });
  const [sel, setSel] = useState<string | null>(null);
  const [opts, setOpts] = useState<Record<string, Record<string, string>>>({});
  const [busy, setBusy] = useState("");
  const logRef = useRef<HTMLPreElement>(null);
  const rows: any[] = q.data?.proxies || [];
  const r = rows.find((x) => x.name === sel) || rows.find((x) => x.state !== "down" && !x.problems.length) || rows.find((x) => !x.problems.length) || rows[0];
  useEffect(() => { if (logRef.current) logRef.current.scrollTop = logRef.current.scrollHeight; }, [r?.log, r?.name]);

  if (q.data && !q.data.available) return <div className="note">{q.data.why}</div>;

  const act = async (what: "start" | "stop" | "restart", x: any) => {
    setBusy(x.name);
    try {
      if (what !== "start") {
        let st = await api("/api/proxies/stop", { body: { name: x.name } });
        if (what === "restart") {
          for (let i = 0; i < 40 && st.proxies.find((p: any) => p.name === x.name)?.state !== "down"; i++) {
            await new Promise((res) => setTimeout(res, 250));
            st = await api("/api/proxies");
          }
        }
        qc.setQueryData(["proxies"], st);
      }
      if (what !== "stop") {
        const o = { ...Object.fromEntries(x.options.map((op: any) => [op.env, op.default])), ...(opts[x.name] || {}) };
        qc.setQueryData(["proxies"], await api("/api/proxies/start", { body: { name: x.name, options: o } }));
      }
      flash(`${x.title} ${what === "stop" ? "stopping" : what === "start" ? "started" : "restarted"}.`);
      qc.invalidateQueries({ queryKey: ["state"] });
    } catch (e: any) { flash(e.message, true); }
    setBusy("");
  };
  const cp = async (label: string, t: string) => {
    const ok = await copy(t);
    flash(ok ? `Copied ${label}.` : `Couldn't reach the clipboard. Select it and copy by hand: ${t}`, !ok);
  };

  const running = (x: any) => x.pid != null;
  const label = (x: any): [string, string] => (x.state === "down" && x.last?.how === "died" ? ["DIED", "red"] : STATE[x.state] || [x.state, ""]);
  const by = (x: any) => (running(x) ? (x.earlier_window ? "HUNT, earlier window" : "HUNT") : x.state === "outside" ? "outside HUNT" : "");
  const apps: any[] = q.data?.apps || [];

  return (
    <div className="col" style={{ height: "100%" }}>
      <Err e={q.error} />
      {q.data?.stop && <div className="note red">STOP is on. Proxies stay up, so your manual Burp traffic still flows through them. Agents, pipelines and req are halted.</div>}
      <table className="t">
        <thead><tr><th>State</th><th>Proxy</th><th>Listens on</th><th className="n">PID</th><th className="n">Up for</th><th>Started by</th><th /></tr></thead>
        <tbody>
          {rows.map((x) => {
            const [lb, cls] = label(x);
            return (
              <tr key={x.name} className={r?.name === x.name ? "sel" : ""} onClick={() => setSel(x.name)} style={{ cursor: "pointer" }}>
                <td className={cls}>{x.problems.length ? <span className="red">BROKEN</span> : lb}</td>
                <td><b>{x.title}</b> <span className="soft">{x.kind === "oob" ? "OOB listener" : "proxy"}</span></td>
                <td>{x.listen || <span className="muted">no port</span>}{x.exposed && <span className="red"> all interfaces</span>}</td>
                <td className="n">{x.pid ?? ""}</td>
                <td className="n">{dur(x.uptime)}</td>
                <td className="soft">{by(x)}</td>
                <td className="n" onClick={(e) => e.stopPropagation()}>
                  {!x.problems.length && (running(x)
                    ? <><button className="btn sm" disabled={busy === x.name} onClick={() => act("restart", x)}>Restart</button> <button className="btn sm danger" disabled={busy === x.name} onClick={() => act("stop", x)}>Stop</button></>
                    : x.state !== "outside" && <button className="btn sm go" disabled={busy === x.name} onClick={() => act("start", x)}>Start</button>)}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {!q.isLoading && !rows.length && <div className="note">No proxies found. A proxy is a folder under {q.data?.dirs?.join(" or ")} with run.sh, TOOL.md and a proxy.json that declares it.</div>}

      <div className="grid2" style={{ flex: 1, minHeight: 0 }}>
        {r ? (
          <div className="col" style={{ minHeight: 0, overflow: "auto" }}>
            <h3 className="row"><span>{r.title}</span><span className={label(r)[1]}>{label(r)[0]}</span><span className="soft">{r.why}</span></h3>
            {r.purpose && <p className="prose" style={{ margin: 0 }}>{r.purpose}</p>}
            {r.problems.length > 0 && <div className="note red">{r.manifest} has problems, so PRXY won't start it: {r.problems.join("; ")}</div>}
            {r.last?.how === "died" && r.state === "down" && <div className="note red">Died {ago(r.last.ended)} ago ({r.last.detail}). The log below says why.</div>}
            {r.state === "no-listen" && <div className="note red">{r.why}</div>}
            {r.exposed && <div className="note red">It listens on all interfaces, so other machines on your network can use it. Bind it to 127.0.0.1 in its run.sh.</div>}
            {r.show.length > 0 && <div className="kv">
              {r.show.map((s: any) => [
                <span key={s.label + "l"}>{s.label}</span>,
                <span key={s.label + "v"} className="row">
                  {s.value == null || s.value === "" ? <span className="muted">not yet</span> : <b>{String(s.value)}</b>}
                  {s.copy && s.value && <button className="btn sm" onClick={() => cp(s.label.toLowerCase(), String(s.value))}>Copy</button>}
                </span>,
              ])}
            </div>}
            {r.options.length > 0 && <>
              <h3>Options{running(r) ? " (Restart applies them)" : ""}</h3>
              <div className="row" style={{ alignItems: "flex-end" }}>
                {r.options.map((o: any) => {
                  const v = opts[r.name]?.[o.env] ?? (r.options_used?.[o.env] as string) ?? o.default;
                  const set = (val: string) => setOpts({ ...opts, [r.name]: { ...(opts[r.name] || {}), [o.env]: val } });
                  return (
                    <label key={o.env} className="f" title={o.help || o.env}>{o.label}
                      {o.choices.length
                        ? <select className="in" value={v} onChange={(e) => set(e.target.value)}>{o.choices.map((c: string) => <option key={c} value={c}>{c}</option>)}</select>
                        : <input className="in" value={v} onChange={(e) => set(e.target.value)} />}
                    </label>
                  );
                })}
              </div>
              {r.options.some((o: any) => o.help) && <span className="soft">{r.options.filter((o: any) => o.help).map((o: any) => `${o.label}: ${o.help}`).join(". ")}</span>}
            </>}
            {r.setup.length > 0 && <>
              <h3>Use it</h3>
              {r.setup.map((s: string, i: number) => (
                <div key={i} className="row" style={{ alignItems: "flex-start" }}>
                  <span className="prose" style={{ flex: 1 }}>{s}</span>
                  <button className="btn sm ghost" onClick={() => cp("the line", s)}>Copy</button>
                </div>
              ))}
            </>}
            <h3>Files</h3>
            <div className="kv soft">
              <span>Folder</span><span>{r.path}</span>
              <span>Runs</span><span>{r.run || "?"}{r.stop_signal === "SIGINT" ? " (stopped with SIGINT, so it can save its state)" : ""}</span>
              <span>Log</span><span>80-terminal/{r.log_path.replace(/^.*80-terminal\//, "")}</span>
            </div>
          </div>
        ) : <div />}
        <div className="col" style={{ minHeight: 0 }}>
          <h3>Log{r ? `: ${r.name}` : ""}</h3>
          <pre ref={logRef} className="log" style={{ flex: 1, minHeight: 120, overflow: "auto", border: "1px solid var(--rule)", padding: 6 }}>{r?.log || <span className="muted">Nothing logged yet. Start it to see its output here.</span>}</pre>
          <h3>Burp and Caido</h3>
          <table className="t"><tbody>
            {apps.map((a) => (
              <tr key={a.name}>
                <td><b>{a.name}</b></td>
                <td>{a.error ? <span className="red">{a.error}</span>
                  : !a.running ? <span className="muted">not running</span>
                  : a.listen.length ? <>{a.listen.map((l: any) => <span key={l.addr} className={"tag" + (l.all ? " red" : "")} title={l.all ? "reachable from your network" : ""}>{l.addr}</span>)}</>
                  : <span className="yellow">running, no listener</span>}</td>
                <td className="soft">{a.running && a.port && !a.port_ok ? <span className="yellow">not on {a.port}{a.port_taken_by ? `: ${a.port_taken_by} has it` : ""}</span>
                  : a.running && a.port_ok ? <span className="green">proxy on {a.port}</span>
                  : !a.running && a.port_taken_by ? `port ${a.port} held by ${a.port_taken_by}` : ""}</td>
              </tr>
            ))}
          </tbody></table>
          <span className="soft">HUNT only watches these. Start and stop them yourself. The list is <code>watch_apps</code> in 80-terminal/config.json.</span>
          <h3>Recent</h3>
          {(q.data?.events || []).slice(0, 8).map((ev: any, i: number) => (
            <div key={i} className={ev.text.includes(" died") ? "red" : "soft"}>{ago(ev.ts)} ago: {ev.text}</div>
          ))}
          {!(q.data?.events || []).length && <span className="soft">Nothing started or stopped yet.</span>}
        </div>
      </div>
    </div>
  );
}
