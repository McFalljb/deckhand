// A document to read: a Markdown file as a page, or any text with the numbers of its lines. What others write in it is there at
// once.

import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import type { Core } from "../../net/core.ts";
import { Chip } from "../../ui/kit.tsx";
import type { Document } from "./document.ts";
import { Markdown } from "./Markdown.tsx";
import { Pictures, type Picture as Loaded } from "./pictures.ts";
import { shown } from "./text.ts";
import { useStore } from "./use.ts";

/** So many lines are drawn at once, and as many more when the user asks. */
const LINES = 2000;

export function Reader({ core, file, path }: { core: Core; file: Document; path: string }) {
  const text = useStore(file.state, (it) => it.layers!.text), isMarkdown = /\.(md|markdown|mdx)$/i.test(path);
  const [isSource, setSource] = useState(false);
  const pictures = useMemo(() => new Pictures(core), [core]), isLive = useStore(core.shown, (it) => it.link.is === "live");
  useEffect(() => void pictures.works(), [pictures, isLive]);
  return (
    <div class="min-h-0 flex-1 overflow-auto">
      {isMarkdown ? (
        <div class="flex gap-2 px-3 py-2" role="group" aria-label="Markdown view">
          <Chip on={!isSource} onClick={() => setSource(false)}>Preview</Chip>
          <Chip on={isSource} onClick={() => setSource(true)}>Source</Chip>
        </div>
      ) : null}
      {isMarkdown && !isSource ? (
        <Markdown src={shown(text)} picture={(source, words) => <Picture key={source} file={file} pictures={pictures} source={source} words={words} />} />
      ) : <Lines text={shown(text)} />}
    </div>
  );
}
function Lines({ text }: { text: string }) {
  const [most, setMost] = useState(LINES), lines = useMemo(() => text.split("\n"), [text]);
  return (
    <>
      <div class="w-max min-w-full px-2 py-1 font-mono text-code">
        {lines.slice(0, most).map((line, n) => (
          <div key={n} class="flex">
            <span class="w-[5ch] shrink-0 select-none pr-2 text-right text-muted" aria-hidden="true">{n + 1}</span>
            <span class="whitespace-pre">{line || " "}</span>
          </div>
        ))}
      </div>
      {lines.length > most ? <Chip onClick={() => setMost(most + LINES)}>Show more of {lines.length} lines</Chip> : null}
    </>
  );
}

function Picture({ file, pictures, source, words }: { file: Document; pictures: Pictures; source: string; words: string }) {
  const place = useRef<HTMLSpanElement>(null), [isSeen, setSeen] = useState(false), [loaded, setLoaded] = useState<Loaded | null>(null);
  useEffect(() => {
    const observer = new IntersectionObserver((all) => setSeen(all[all.length - 1].isIntersecting));
    observer.observe(place.current!);
    return () => observer.disconnect();
  }, []);
  useEffect(() => {
    if (isSeen && !loaded) return pictures.wants(file.doc!, source, setLoaded);
  }, [isSeen, loaded, source]);
  const url = useMemo(() => (loaded?.is === "here" ? URL.createObjectURL(loaded.picture) : null), [loaded]);
  useEffect(() => () => void (url && URL.revokeObjectURL(url)), [url]);
  return (
    <span ref={place} class="text-muted">
      {url ? <img class="max-w-full" src={url} alt={words} /> : <span role="img" aria-label={words}>{[words || source, loaded?.is === "problem" && loaded.words].filter(Boolean).join(": ")}</span>}
    </span>
  );
}
