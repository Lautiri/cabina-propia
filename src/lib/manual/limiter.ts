/** Bounded concurrency for IPC-heavy work such as thumbnail fetches while scrolling a large gallery. */

export interface RunOptions {
  /** Checked just before a queued task would start; `true` skips it (its promise resolves to `undefined`). */
  cancelled?: () => boolean;
}

export function createLimiter(max: number) {
  let active = 0;
  const queue: (() => void)[] = [];
  const pump = () => {
    while (active < max && queue.length > 0) queue.shift()?.();
  };
  return {
    run<T>(task: () => Promise<T>, opts: RunOptions = {}): Promise<T | undefined> {
      return new Promise<T | undefined>((resolve, reject) => {
        queue.push(() => {
          if (opts.cancelled?.()) {
            resolve(undefined);
            pump();
            return;
          }
          active++;
          task().then(resolve, reject).finally(() => {
            active--;
            pump();
          });
        });
        pump();
      });
    },
  };
}
