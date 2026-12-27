// Worktrees of a git project: list checkouts and branches, open a checkout in Files, start a session
// in a worktree, or remove a worktree with identity-bound confirmation.

import { useEffect, useState } from "preact/hooks";
import type { FileArg, ProjectRow, WorktreeRow } from "../../net/protocol.ts";
import { Badge, Button, Card, Empty, Section } from "../../ui/kit.tsx";
import { usePage, useShown, useViews } from "../app/context.ts";
import { goesBy } from "../store/page.ts";
import { useMayEver } from "../use.ts";
import { named } from "../words.ts";
import { May, Press, Read } from "./look.tsx";

const identityOf = (row: WorktreeRow): string => `${row.path}:${row.git?.branch ?? ""}:${row.git?.commit ?? ""}:${row.can_remove}`;

function summaryOf(row: WorktreeRow): string {
  const parts: string[] = [];
  if (row.git?.commit) parts.push(row.git.commit.slice(0, 8));
  if (row.git?.detached) parts.push("detached");
  if (row.git?.locked) parts.push("locked");
  if (row.git?.missing) parts.push("folder missing");
  if (row.work) {
    if (row.work.changed) parts.push(`${row.work.changed} changed`);
    if (row.work.ahead) parts.push(`${row.work.ahead} ahead`);
    if (row.work.behind) parts.push(`${row.work.behind} behind`);
    if (row.work.merged) parts.push("merged");
  }
  return parts.join(" · ");
}

export function Worktrees({ project }: { project: ProjectRow }) {
  const [refresh, setRefresh] = useState(0);
  return (
    <May command="worktree.list">
      <Section
        title="Worktrees"
        end={<Button intent="ghost" icon="reload" label="Refresh worktrees" onClick={() => setRefresh((n) => n + 1)} />}
      >
        <Read command="worktree.list" args={{ path: project.folder }} since={refresh}>
          {({ root, loading, worktrees, branches, base, problem }) => (
            <div class="flex flex-col gap-3">
              {problem ? <Empty>{problem}</Empty> : null}
              {loading && !worktrees.length ? <Empty>Reading worktrees…</Empty> : null}
              {!loading && !worktrees.length && !problem ? <Empty>No worktrees found.</Empty> : null}
              {worktrees.map((row) => (
                <WorktreeCard
                  key={identityOf(row)}
                  project={project}
                  row={row}
                  filesRoot={root}
                  base={base}
                  onChanged={() => setRefresh((n) => n + 1)}
                />
              ))}
              {branches.length ? (
                <Section title="Branches without a checkout" count={branches.length}>
                  {branches.map((branch) => (
                    <div key={branch.name} class="flex flex-wrap items-center gap-2 border-b border-subtle px-3 py-2">
                      <div class="min-w-0 flex-1">
                        <p class="truncate text-md">{branch.name}</p>
                        {branch.subject ? <p class="truncate text-sm text-muted">{branch.subject}</p> : null}
                      </div>
                      {branch.current ? <Badge tone="info">Current</Badge> : null}
                      {branch.merged ? <Badge tone="success">Merged</Badge> : null}
                    </div>
                  ))}
                </Section>
              ) : null}
            </div>
          )}
        </Read>
      </Section>
    </May>
  );
}

function WorktreeCard({ project, row, filesRoot, base, onChanged }: {
  project: ProjectRow;
  row: WorktreeRow;
  filesRoot: FileArg;
  base?: FileArg;
  onChanged: () => void;
}) {
  const page = usePage();
  const hasFileTree = useViews((views) => views.file_tree !== undefined);
  const currentRoot = useViews((views) => views.file_tree?.root ?? filesRoot);
  const maySetRoot = useMayEver(page.core, "file_tree.set_root");
  const epoch = useShown((it) => it.welcome?.store_epoch);
  const linkNo = useShown((it) => it.link.no);
  const id = identityOf(row);
  const [confirming, setConfirming] = useState(false);

  // Reset confirmation if identity, link, or store changes.
  useEffect(() => setConfirming(false), [id, epoch, linkNo]);

  const title = row.git?.branch || named(row.path) || row.path;
  const sub = summaryOf(row);
  const isInFiles = currentRoot === row.path;

  const startsHere = async () => {
    const startEpoch = page.core.shown.getState().welcome?.store_epoch;
    const ended = await page.run("worktree.session", { project: project.project, path: row.path, size: page.size() });
    if (ended.end !== "ok") return;
    if (page.core.shown.getState().welcome?.store_epoch !== startEpoch) return;
    const { session, tab } = ended.reply;
    if (page.core.can(goesBy(tab))) page.toSession(session, tab ?? null);
  };

  const removes = async () => {
    const ended = await page.run("worktree.remove", { path: row.path });
    setConfirming(false);
    if (ended.end === "ok") onChanged();
  };

  return (
    <Card class="mx-1">
      <div class="flex flex-wrap items-center gap-2">
        <div class="min-w-0 flex-1">
          <p class="truncate text-md font-semibold">{title}</p>
          {sub ? <p class="break-words text-sm text-muted">{sub}</p> : null}
        </div>
        {row.main ? <Badge tone="info">Main</Badge> : null}
        {isInFiles ? <Badge tone="success">In Files</Badge> : null}
        {row.removing ? <Badge tone="warning">{row.removing === "checking" ? "Checking…" : "Removing…"}</Badge> : null}
      </div>
      {row.not_removed ? <p class="break-words text-sm text-danger">{row.not_removed}</p> : null}
      <div class="flex flex-wrap gap-2">
        {hasFileTree && maySetRoot && !isInFiles ? (
          <Press
            key={`files:${row.path}`}
            command="file_tree.set_root"
            does={() => page.run("file_tree.set_root", { path: row.path, ...(base ? { base } : {}) })}
          >
            Open in Files
          </Press>
        ) : null}
        <Press key={`session:${project.project}:${row.path}`} command="worktree.session" intent="primary" icon="plus" does={startsHere}>
          New session here
        </Press>
        {row.can_remove && !row.main && !row.removing ? (
          <May command="worktree.remove">
            {confirming ? (
              <>
                <Button onClick={() => setConfirming(false)}>Keep worktree</Button>
                <Press key={`remove:${id}`} command="worktree.remove" intent="danger" does={removes}>
                  Confirm remove worktree
                </Press>
              </>
            ) : (
              <Button intent="danger" onClick={() => setConfirming(true)}>
                Remove worktree…
              </Button>
            )}
          </May>
        ) : null}
      </div>
    </Card>
  );
}
