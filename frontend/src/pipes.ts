import { useQuery } from "@tanstack/react-query";
import { api } from "./api";

/** The free pipelines HUNT may start come from 30-automation/pipelines/pipelines.conf, the file you edit (RECN →
 *  Edit pipelines, or any editor). The core reads it on every start, so this list is only what the screens show:
 *  RECN's table, HOME's buttons and labels, and the command line's RUN. It refetches when the file changes. */
export type Pipe = { name: string; label: string; tier: "T0" | "T1" | "T2"; what: string; flags: string[]; exists: boolean };
export type PipeErr = { line: number; text: string; why: string };
export type Pipes = { file: string; text: string; pipelines: Pipe[]; errors: PipeErr[] };

export function usePipes() {
  return useQuery<Pipes>({ queryKey: ["pipelines"], queryFn: () => api<Pipes>("/api/pipelines"), staleTime: 60_000 });
}

export function pipeLabels(p?: Pipes): Record<string, string> {
  return Object.fromEntries((p?.pipelines || []).map((x) => [x.name, x.label]));
}
