// A folder of the project, one level at a time (list_dir), and a file of it read here.

import { useEffect, useState } from "preact/hooks";
import { useClient } from "../app/ctx.ts";
import { useApp } from "../store/hooks.ts";
import { Icon } from "../app/icons.tsx";
import { Badge, Button, Empty, Row } from "../ui/kit.tsx";
import { DocView } from "./Doc.tsx";

interface Entry {
  name: string;
  kind: string; // file | dir | symlink
  git?: string;
}
const TRIES = 8; // a first listing whose git marks are still being read is asked for again

export function Files({ root }: { root: string }) {
  const client = useClient();
  const [dir, setDir] = useState("");
  const [file, setFile] = useState("");
  const [list, setList] = useState<{ entries: Entry[]; error: string } | null>(null);
  const up = useApp((s) => s.connection.phase === "up");
  useEffect(() => {
    setDir("");
    setFile("");
  }, [root]);
  const path = dir ? `${root}/${dir}` : root;
  useEffect(() => {
    if (!up) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    setList(null);
    const read = async (tries: number) => {
      const r = await client.run({ type: "list_dir", path }, { key: "files", quiet: true });
      if (!live) return;
      setList({ entries: r.data?.entries ?? [], error: r.ok ? "" : r.error || "This folder could not be read" });
      if (r.ok && r.data?.git_pending && tries > 0) timer = setTimeout(() => void read(tries - 1), 500);
    };
    void read(TRIES);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [path, up]);
  if (file) return <FilePage path={file} onBack={() => setFile("")} />;
  const parent = dir.split("/").slice(0, -1).join("/");
  return (
    <div class="flex flex-col">
      {dir ? <Row lead={<Icon name="back" class="text-muted" />} title={dir} label={`Back to ${parent || "the project's folder"}`} onClick={() => setDir(parent)} /> : null}
      {!list ? <Empty>Reading…</Empty> : list.error ? <Empty>{list.error}</Empty> : list.entries.length ? null : <Empty>This folder is empty.</Empty>}
      {list?.entries.map((e) => (
        <Row
          key={e.name}
          lead={<Icon name={e.kind === "dir" ? "folder" : "file"} class="text-muted" />}
          title={e.name}
          end={e.git ? <Badge tone="info">{e.git}</Badge> : null}
          onClick={() => (e.kind === "dir" ? setDir(dir ? `${dir}/${e.name}` : e.name) : setFile(`${path}/${e.name}`))}
        />
      ))}
    </div>
  );
}

// One file, read only, with the way to a tab of its own (an editor on a wide page).
export function FilePage({ path, onBack }: { path: string; onBack: () => void }) {
  const client = useClient();
  return (
    <div class="flex min-h-0 flex-1 flex-col">
      <div class="flex items-center gap-1">
        <Button intent="ghost" icon="back" label="Back" onClick={onBack} />
        <span class="min-w-0 flex-1 truncate text-md font-semibold">{path.slice(path.lastIndexOf("/") + 1)}</span>
        <Button busy={`show:${path}`} onClick={() => void client.open({ type: "show_file", path }, `show:${path}`)}>Open in a tab</Button>
      </div>
      <DocView target={{ path }} name={path} />
    </div>
  );
}
