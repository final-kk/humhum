import { createHash } from "node:crypto";

export interface Limits {
  steps?: number;
  minutes?: number;
  cost?: number;
  inputRate?: number;
  outputRate?: number;
  cacheRate?: number;
}
interface Usage {
  inputTokens?: number;
  outputTokens?: number;
  inputTokenDetails?: { cacheReadTokens?: number };
}
export class TurnBudget {
  private start: number;
  private spent = 0;
  private steps = 0;
  private calls = 0;
  private missing = false;
  private repeated = new Map<string, number>();
  warning?: string;
  private limits: Limits;
  private now: () => number;
  constructor(limits: Limits = {}, now = Date.now) {
    this.limits = limits;
    this.now = now;
    this.start = now();
    for (const n of Object.values(limits))
      if (!Number.isFinite(n) || n < 0) throw Error("预算参数须为非负数。");
    if (limits.steps && !Number.isInteger(limits.steps)) throw Error("工具步数需为整数。");
    if (limits.cost && !(limits.inputRate && limits.outputRate)) throw Error("费用上限需要输入、输出单价。");
  }
  reason() {
    const b = this.limits;
    if (b.steps && this.steps >= b.steps) return "已达到工具步数上限";
    if (b.minutes && this.now() - this.start >= b.minutes * 60000) return "已达到本轮时间上限";
    if (b.cost && this.missing) return "模型未提供完整用量，无法继续核算费用";
    if (b.cost && this.spent >= b.cost) return "已达到本轮主模型估算费用上限";
  }
  charge(u: Usage) {
    const b = this.limits;
    if (u.inputTokens == null || u.outputTokens == null) this.missing = true;
    const input = u.inputTokens ?? 0,
      cached = Math.min(input, u.inputTokenDetails?.cacheReadTokens ?? 0);
    this.spent +=
      ((input - cached) * (b.inputRate ?? 0) +
        cached * (b.cacheRate ?? b.inputRate ?? 0) +
        (u.outputTokens ?? 0) * (b.outputRate ?? 0)) /
      1e6;
  }
  batch(n: number) {
    if (n > 0) {
      this.steps++;
      this.calls += n;
    }
  }
  observe(name: string, input: unknown, head: string, error?: string, read = false) {
    if (!error && !read) return;
    const key = createHash("sha256")
      .update(JSON.stringify([head, name, error ?? input]))
      .digest("hex");
    const n = 1 + (this.repeated.get(key) ?? 0);
    this.repeated.set(key, n);
    if (n === 3 || n % 5 === 0)
      this.warning =
        name +
        " 在相同版本" +
        (error ? "重复失败" : "重复查询") +
        " " +
        n +
        " 次。请检查已有回执，改用其他依据或说明阻塞。";
  }
  status() {
    return {
      steps: this.steps,
      calls: this.calls,
      ms: this.now() - this.start,
      cost: !this.missing && this.limits.inputRate && this.limits.outputRate ? this.spent : undefined,
      warning: this.warning,
    };
  }
}
