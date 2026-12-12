// Frontend command invocations the user started (trusted gestures) that are
// still running. A plugin may tie a resource to one of its tabs only during
// such an invocation and only for a URI it received; the broker checks the
// same thing, but asking it is pointless (and noisy) when the shell already
// knows the answer.
//
// Work started during an invocation that needs it to still be open on the
// kernel side (opening a tab's resource grant) is held: the invocation ends
// only after its holds settle.

export interface LiveInvocation {
  readonly plugin: string;
  readonly resources: ReadonlySet<string>;
  /** Keep the invocation open until `work` settles. */
  hold(work: Promise<unknown>): void;
}

interface Entry extends LiveInvocation {
  holds: Set<Promise<unknown>>;
}

export class InvocationTracker {
  private readonly live = new Set<Entry>();

  /** Start tracking; `end` resolves once every hold has settled and the invocation is gone. */
  begin(plugin: string, resources: readonly string[]): { invocation: LiveInvocation; end(): Promise<void> } {
    const holds = new Set<Promise<unknown>>();
    const entry: Entry = {
      plugin,
      resources: new Set(resources),
      holds,
      hold: (work) => {
        const settled = work.then(
          () => {},
          () => {},
        );
        holds.add(settled);
      },
    };
    this.live.add(entry);
    return {
      invocation: entry,
      end: async () => {
        await this.drain(entry);
        this.live.delete(entry);
      },
    };
  }

  /** A live invocation of `plugin` that received `uri`, if any. */
  find(plugin: string, uri: string): LiveInvocation | undefined {
    for (const e of this.live) if (e.plugin === plugin && e.resources.has(uri)) return e;
    return undefined;
  }

  /** Resolves when the holds of every live invocation of `plugin` have settled. */
  async settled(plugin: string): Promise<void> {
    await Promise.all([...this.live].filter((e) => e.plugin === plugin).map((e) => this.drain(e)));
  }

  private async drain(entry: Entry): Promise<void> {
    // Holds may be added while earlier ones settle.
    while (entry.holds.size > 0) {
      const pending = [...entry.holds];
      await Promise.all(pending);
      for (const p of pending) entry.holds.delete(p);
    }
  }
}
