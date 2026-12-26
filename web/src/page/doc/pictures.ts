// The pictures that the text of a document shows. One is asked for at a time, since each can be large, and only while it is in
// sight: one that was scrolled past before its turn came is never asked for.

import type { Core } from "../../net/core.ts";
import type { DocId } from "../../net/protocol.ts";
import { words } from "../words.ts";

export type Picture = { readonly is: "here"; readonly picture: Blob } | { readonly is: "problem"; readonly words: string };
interface Wish {
  readonly doc: DocId;
  readonly source: string;
  readonly done: (picture: Picture) => void;
}

export class Pictures {
  private readonly core: Core;
  private wishes: Wish[] = [];
  private isBusy = false;
  constructor(core: Core) {
    this.core = core;
  }
  /** `source`: as the text names it. What comes back: nobody wants it any more. */
  wants(doc: DocId, source: string, done: (picture: Picture) => void): () => void {
    const wish = { doc, source, done };
    this.wishes.push(wish);
    void this.works();
    return () => void (this.wishes = this.wishes.filter((it) => it !== wish));
  }
  /** Goes on, once there is a link. */
  async works(): Promise<void> {
    if (this.isBusy) return;
    this.isBusy = true;
    // (a link can be gone before it is known to be: the wish waits for the next one)
    for (let wish, lost = -1; (wish = this.wishes[0]); ) {
      const { link } = this.core.shown.getState();
      if (link.is !== "live" || link.no === lost) break;
      const picture = await this.asks(wish, link.no);
      if (!picture) lost = link.no;
      if (!picture || !this.wishes.includes(wish)) continue;
      this.wishes = this.wishes.filter((it) => it !== wish);
      wish.done(picture);
    }
    this.isBusy = false;
  }
  /** `null`: its link was lost. */
  private async asks({ doc, source }: Wish, link: number): Promise<Picture | null> {
    const ended = await this.core.run("doc.image", { doc, source }, { link });
    if (ended.end === "not_run" && (ended.why === "offline" || ended.why === "link_lost")) return null;
    if (ended.end !== "ok") return { is: "problem", words: words(ended) ?? "" };
    const image = await this.core.payload(ended.reply.image);
    if (image.end === "whole") return { is: "here", picture: new Blob([image.bytes as Uint8Array<ArrayBuffer>], { type: `image/${ended.reply.kind}` }) };
    return image.why === "link" ? null : { is: "problem", words: "The picture didn't arrive." };
  }
}
