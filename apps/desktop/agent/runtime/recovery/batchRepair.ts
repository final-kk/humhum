type Step = { tool: string; args: Record<string, unknown>; as?: string };
type Batch = { summary?: string; steps: Step[] };
type Replacement = { index: number; args: Record<string,unknown>; tool?: string; as?: string };

export class BatchRepair {
  private rejected = new Map<string, Batch>();

  remember(input: unknown, result: unknown) {
    const value = result as { receipt_id?: string; error?: string; step?: number; committed_version?: unknown };
    const batch = input as Batch;
    if (!value?.receipt_id || !value.error || !value.step || value.committed_version || !batch?.steps?.length) return;
    this.rejected.set(value.receipt_id, batch);
    return value.receipt_id;
  }

  resolve(raw: unknown): { input: unknown; error?: string } {
    const request = raw as { retry_batch?: string; replace_steps?: Replacement[] };
    if (!request?.retry_batch && !request?.replace_steps) return { input: raw };
    const fail = (error: string) => ({ input: raw, error });
    const batch = this.rejected.get(request.retry_batch ?? "");
    if (!batch) return fail("Use a failed batch receipt from this turn.");
    if (Object.keys(request).some(k => k !== "retry_batch" && k !== "replace_steps"))
      return fail("Pass only retry_batch and replace_steps.");
    if (!Array.isArray(request.replace_steps) || !request.replace_steps.length)
      return fail("Provide replacements with one-based index and complete args.");
    const updated = structuredClone(batch);
    const changed = new Set<number>();
    for (const patch of request.replace_steps) {
      const index = patch?.index;
      if (!Number.isSafeInteger(index) || index < 1 || index > batch.steps.length || changed.has(index)
          || !patch.args || Array.isArray(patch.args) || typeof patch.args !== "object")
        return fail("Invalid or duplicate step index, or missing args.");
      const { index: _, ...fields } = patch;
      updated.steps[index - 1] = { ...updated.steps[index - 1], ...fields };
      changed.add(index);
    }
    this.rejected.delete(request.retry_batch!);
    return { input: updated };
  }
}
