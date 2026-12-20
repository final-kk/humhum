import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { createInterface } from "node:readline";
import { dirname, join } from "node:path";
import { isSea } from "node:sea";
import type { Row, Invoke } from "../../runtime/receipts/data.ts";
import { randomInt } from "node:crypto";

export function runtimeLocation() {
  const base = dirname(isSea() ? process.execPath : process.argv[1]!);
  return join(base, "agent-readers", "script");
}
export class Executor {
  private child?: ChildProcessWithoutNullStreams;
  private job?: { receive: (value: Row) => void; fail: (e: Error) => void };
  private base?: string;
  constructor(base?: string) {
    this.base = base;
  }
  close() {
    this.child?.kill();
    this.child = undefined;
  }
  private worker() {
    if (this.child) return this.child;
    this.base ??= runtimeLocation();
    const binary = isSea()
      ? join(dirname(this.base), process.platform === "win32" ? "node.exe" : "node")
      : process.execPath;
    const child = (this.child = spawn(
      binary,
      [
        "--permission",
        "--allow-fs-read=" + this.base,
        "--max-old-space-size=320",
        "--disable-proto=throw",
        join(this.base, "worker.cjs"),
      ],
      { cwd: this.base, env: {}, windowsHide: true },
    ));
    const lines = createInterface({ input: child.stdout, crlfDelay: Infinity });
    let reason = "";
    child.stderr.on("data", (chunk) => {
      reason = (reason + String(chunk)).slice(-800);
    });
    const fail = (error: Error) => {
      if (child !== this.child) return;
      this.close();
      this.job?.fail(error);
    };
    child.once("exit", () => fail(Error("Script worker stopped. " + reason)));
    child.on("error", fail);
    child.stdin.on("error", fail);
    lines.on("line", (line) => {
      if (child !== this.child) return;
      try {
        this.job?.receive(JSON.parse(line));
      } catch {
        fail(Error("Invalid script protocol"));
      }
    });
    return child;
  }
  async run(
    code: string,
    methods: string[],
    view: Row,
    invoke: Invoke,
    check = false,
    seed = randomInt(0x7fffffff),
    signatures?: ReturnType<typeof import("./schemaTypes.ts").argumentTypes>,
    generator = false,
  ) {
    if (this.job) throw Error("Script executor busy");
    const child = this.worker();
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      return await new Promise<Row>((resolve, reject) => {
        const send = (payload: Row) => {
          if (this.child !== child) return;
          timer = setTimeout(() => {
            this.close();
            reject(Error("Script CPU limit exceeded"));
          }, 15000);
          child.stdin.write(JSON.stringify(payload) + "\n");
        };
        let compileMs = 0, active = 0, waiting = false;
        const replies:Row[][]=[];
        const deliver=()=>{
          if (!waiting || !replies.length || this.job?.fail!==reject) return;
          waiting=false;
          send({kind:"reply",answers:replies.shift()});
        };
        this.job = {
          fail: reject,
          receive: (value) => {
            if (value.compileMs !== undefined) {
              compileMs = value.compileMs;
              return;
            }
            clearTimeout(timer);
            if (value.error) {
              reject(Error(String(value.error)));
              return;
            }
            if (value.calls) {
              // Host operations may require human approval. Only the VM itself has a CPU deadline.
              const calls = value.calls as Row[];
              waiting = true;
              const invokeOne = async (c:Row) => {
                try {
                  if (!methods.includes(c.method)) throw Error("Unknown method " + c.method);
                  const result = await invoke(c.method,c.args);
                  if (c.method!=="result" && result?.ok===false && result?.error) throw Error(result.error);
                  return {id:c.id,value:result};
                } catch(e) {
                  return {id:c.id,failure:e instanceof Error ? e.message : String(e)};
                }
              };
              // Only independent listening bypasses the batch barrier. An edit batch must
              // finish as a unit before a dependent call can observe its new revision.
              const groups=calls.every(c=>c.method==="listen") ? calls.map(c=>[c]) : calls.length?[calls]:[];
              for(const group of groups){
                active++;
                Promise.all(group.map(invokeOne)).then(answers=>{
                  active--;
                  replies.push(answers);
                  deliver();
                },reject);
              }
              if(!active && !replies.length) return reject(Error("Unresolved host promise"));
              deliver();
            } else resolve({ ...value, compileMs, seed });
          },
        };
        send({ kind: "start", view, code, check, seed, methods, signatures, generator });
      });
    } finally {
      clearTimeout(timer);
      this.job = undefined;
    }
  }
}
