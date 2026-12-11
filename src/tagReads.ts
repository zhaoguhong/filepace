import { call, desktop } from "./bridge";
export type Tags = Record<string, number>;
export type TagItem = { tags: Tags; local: boolean; identity?: string };
const visible = new Map<string, Set<(value: Tags) => void>>();
const pending = new Set<string>();
let timer: ReturnType<typeof setTimeout> | undefined;
let generation = 0;
function queue() {
  if (timer !== undefined) return;
  timer = setTimeout(async () => {
    timer = undefined;
    const batch = [...pending].filter((path) => visible.has(path));
    pending.clear();
    if (!batch.length) return;
    const revision = generation;
    try {
      const items = await call<Record<string, TagItem>>("read_tags", {
        paths: batch,
        editing: false,
      });
      if (revision === generation)
        for (const path of batch) {
          for (const notify of visible.get(path) ?? [])
            notify(items?.[path]?.tags ?? {});
        }
    } catch {
      /* File rows remain usable when their metadata is unavailable. */
    }
  }, 24);
}
export function watchTags(path: string, notify: (value: Tags) => void) {
  if (!desktop) return;
  const listeners = visible.get(path) ?? new Set();
  visible.set(path, listeners);
  listeners.add(notify);
  pending.add(path);
  queue();
  return () => {
    listeners.delete(notify);
    if (!listeners.size) visible.delete(path);
  };
}
export function refreshTagDots() {
  generation++;
  for (const path of visible.keys()) pending.add(path);
  if (pending.size) queue();
}
