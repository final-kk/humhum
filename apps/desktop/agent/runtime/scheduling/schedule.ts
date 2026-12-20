export type Lane = "reads" | "edits" | "instruments" | "parameters" | "prepares" | "tasks" | "single";
const limits: Record<Lane, number> = {
  reads: 16,
  edits: 64,
  instruments: 64,
  parameters: 64,
  prepares: 8,
  tasks: 3,
  single: 1,
};

// A dependency boundary can be an explicit await, an approval or a change of lane.
// Never reorder a read across a write to enlarge a batch.
export function* batches<T, K extends Lane>(
  calls: T[],
  lane: (call: T) => K,
  compatible?: (first: T, next: T) => boolean,
) {
  for (let i = 0; i < calls.length; ) {
    const kind = lane(calls[i]);
    let end = i + 1;
    while (
      end < calls.length &&
      end - i < limits[kind] &&
      lane(calls[end]) === kind &&
      (!compatible || compatible(calls[i], calls[end]))
    )
      end++;
    yield { kind, batch: calls.slice(i, end) };
    i = end;
  }
}

// The desktop serializes approvals and local rendering. Release exports once
// listeners have their first approved PCM, while inference is still in flight.
export async function mediaTasks<T, R>(
  items: T[],
  isExport: (item: T) => boolean,
  run: (item: T, ready: () => void) => Promise<R>,
) {
  const gates = items.map(() => {
    let ready!: () => void;
    const pending = new Promise<void>((resolve) => {
      ready = resolve;
    });
    return { ready, pending };
  });
  let previous = Promise.all(gates.filter((_, i) => !isExport(items[i])).map((g) => g.pending)).then(
    () => {},
  );
  return Promise.all(
    items.map((item, i) => {
      const { ready } = gates[i];
      const launch = async () => {
        try {
          return await run(item, ready);
        } finally {
          ready();
        }
      };
      if (!isExport(item)) return launch();
      const action = previous.then(launch);
      previous = action.then(
        () => {},
        () => {},
      );
      return action;
    }),
  );
}
