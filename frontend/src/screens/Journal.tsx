import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api } from "../api";
import { MdView } from "../md";
import { NeedSession, useHunt, useT } from "../ui";
import { useFileViewer } from "../viewer";

export default function Journal() {
  const { cur, flash, ask } = useHunt();
  const qc = useQueryClient();
  const j = useT<any>(cur, "journal", `/api/sessions/${cur}/journal`);
  const s = useQuery({ queryKey: ["sessions"], queryFn: () => api("/api/sessions") });
  const me = s.data?.sessions?.find((x: any) => x.target === cur);
  const [txt, setTxt] = useState("");
  const [now, setNow] = useState(Date.now());
  useEffect(() => { const i = setInterval(() => setNow(Date.now()), 30000); return () => clearInterval(i); }, []);
  const [openFile, viewer] = useFileViewer();
  if (!cur) return <NeedSession />;
  const add = async () => {
    try { await api(`/api/sessions/${cur}/journal`, { body: { text: txt } }); setTxt(""); qc.invalidateQueries({ queryKey: ["t", cur, "journal"] }); flash("Entry added to the journal."); }
    catch (e: any) { flash(e.message, true); }
  };
  const sitting = async (open: boolean) => {
    if (!open && !(await ask({ title: "Close this sitting?", body: <p>Writes a journal entry with this sitting's duration, the commands sent to the target, and what you decided in the terminal.</p>, ok: "Close sitting" }))) return;
    try { await api(`/api/sessions/${cur}/${open ? "open" : "close"}`, { method: "POST" }); qc.invalidateQueries({ queryKey: ["sessions"] }); qc.invalidateQueries({ queryKey: ["t", cur, "journal"] }); }
    catch (e: any) { flash(e.message, true); }
  };
  const mins = me?.sitting_start ? Math.floor((now / 1000 - me.sitting_start) / 60) : 0;
  return (
    <div className="col">
      <div className="row">
        {me?.sitting_open
          ? <><span className="green">● Sitting open for {Math.floor(mins / 60)}h {String(mins % 60).padStart(2, "0")}m</span><button className="btn" onClick={() => sitting(false)}>Close sitting</button></>
          : <><span className="muted">No sitting open.</span><button className="btn go" onClick={() => sitting(true)}>Start sitting</button></>}
      </div>
      <label className="f">New entry: what you did, noticed, and will do next
        <textarea className="in" rows={4} value={txt} onChange={(e) => setTxt(e.target.value)} placeholder={"Did: …\nNoticed: …\nNext: …"} />
      </label>
      <div><button className="btn pri" disabled={!txt.trim()} onClick={add}>Add entry</button></div>
      <h3>notes/journal.md</h3>
      {j.data ? (j.data.text?.trim() ? <MdView text={j.data.text} base={`50-targets/${cur}/notes/journal.md`} file={openFile} />
                                     : <div className="muted">The journal is empty. Add the first entry above.</div>)
              : <div className="muted">Opening…</div>}
      {viewer}
    </div>
  );
}
