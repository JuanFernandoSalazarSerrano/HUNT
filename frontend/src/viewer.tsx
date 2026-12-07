import { useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { api, enc } from "./api";
import { MdView } from "./md";
import { Err, Modal } from "./ui";

/** Where HUNT reads a workspace path from: a session file or a HITL request ("" = HUNT can't open it). */
function fileUrl(path: string): string {
  const m = /^50-targets\/([^/]+)\/(.+)$/.exec(path);
  if (m) return `/api/sessions/${enc(m[1])}/file?path=${enc(m[2])}`;
  const h = /^00-hitl\/(pending|approved|rejected)\/(.+)$/.exec(path);
  return h ? `/api/hitl/${h[1]}/${enc(h[2])}` : "";
}

/** A file opened from a link: formatted when it's Markdown, as text otherwise. Its own links open in the same dialog. */
export function FileModal({ path, onClose, open }: { path: string; onClose: () => void; open?: (id: string) => void }) {
  const [trail, setTrail] = useState<string[]>([path]);
  const cur = trail[trail.length - 1];
  const url = fileUrl(cur);
  const f = useQuery<{ text: string }>({ queryKey: ["file-view", url], queryFn: () => api(url), enabled: !!url, retry: false });
  return (
    <Modal wide title={cur} onClose={onClose}
      footer={<>
        {trail.length > 1 && <button className="btn" onClick={() => setTrail(trail.slice(0, -1))}>◀ Back</button>}
        <span className="soft">Read-only here. {cur.startsWith("00-hitl/") ? "Decide it in HITL." : "Act on it in its own screen (FIND, HUNT, JRNL…)."}</span>
        <span className="sp" /><button className="btn ghost" onClick={onClose}>Close</button>
      </>}>
      {!url && <div className="note red">HUNT opens files inside a session or a HITL request only.</div>}
      {f.isLoading && <div className="muted">Opening…</div>}
      <Err e={f.error} />
      {f.data && (/\.md$/i.test(cur)
        ? <MdView text={f.data.text} base={cur} open={open} file={(p) => setTrail([...trail, p])} className="md-scroll" />
        : <pre className="qa-pre md-scroll">{f.data.text}</pre>)}
    </Modal>
  );
}

/** For a screen that shows Markdown: the `file` opener its links use, and the dialog to render. */
export function useFileViewer(open?: (id: string) => void): [(path: string) => void, ReactNode] {
  const [path, setPath] = useState<string | null>(null);
  return [setPath, path ? <FileModal key={path} path={path} open={open} onClose={() => setPath(null)} /> : null];
}
