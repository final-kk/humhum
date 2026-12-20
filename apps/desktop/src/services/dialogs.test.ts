import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { confirmUnsavedChanges, createDialogService, dialogs } from "./dialogs.ts";

test("closing and quitting must wait for the user's choice, including cancellation", async () => {
  for (const action of ["close", "quit"] as const) {
    for (const choice of [false, true]) {
      let proceeded = false;
      const result = confirmUnsavedChanges(action, "测试工程").then(ok => { if (ok) proceeded = true; });
      await Promise.resolve();
      assert.equal(proceeded, false);
      const current = dialogs.current()!;
      assert(current.prompt.kind === "confirm" && current.prompt.danger);
      assert.match(current.prompt.message, /测试工程/);
      dialogs.answer(current.id, choice);
      await result;
      assert.equal(proceeded, choice);
    }
  }
});

test("queued prompts resolve in order, ignoring a stale or duplicate click", async () => {
  const service = createDialogService();
  const options = { title:"删除接入？", message:"移除模型", confirmLabel:"删除接入", danger:true };
  const a = service.confirmAction(() => (options));
  const b = service.confirmAction(() => (options));
  const first = service.current()!;
  service.answer(first.id, false);
  const second = service.current()!;
  service.answer(first.id, true);
  assert.equal(service.current(), second);
  assert.equal(await a, false);
  service.answer(second.id, true);
  assert.equal(await b, true);
  assert.equal(service.current(), undefined);
});

test("blocking errors, ordinary notifications, and window teardown are independent", async () => {
  const service = createDialogService();
  const error = service.showBlockingError(() => ({title:"无法保存",message:"重试"}));
  service.notifyError(() => ("无法清理缓存"));
  service.notifyError(() => ("无法清理缓存"));
  assert.equal(service.current()?.prompt.kind, "error");
  const pending = service.confirmAction(() => ({ title:"测试", message:"可能产生费用", confirmLabel:"继续" }));
  service.cancelAll();
  await error;
  assert.equal(await pending, false);
  assert.equal(service.notice(), "无法清理缓存");
  service.dismissNotice();
  assert.equal(service.notice(), undefined);
});

test("desktop UI only uses native dialogs for picking files and directories", () => {
  const root = fileURLToPath(new URL("../", import.meta.url));
  const blocked = new Set(["alert", "confirm", "prompt"]);
  for (const file of readdirSync(root, {recursive:true, encoding:"utf8"})) {
    if (!/\.[jt]sx?$/.test(file) || file.endsWith(".test.ts")) continue;
    const text = readFileSync(join(root, file), "utf8");
    if (!/dialog|alert|confirm|prompt/i.test(text)) continue;
    const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true);
    const visit = (node: ts.Node) => {
      if (ts.isStringLiteral(node)) {
        if (node.text === "@tauri-apps/plugin-dialog") {
          const parent = node.parent;
          assert(ts.isImportDeclaration(parent), file);
          const names = parent.importClause?.namedBindings;
          assert(!parent.importClause?.name && names && ts.isNamedImports(names), file);
          for (const item of names.elements) assert(["open","save"].includes((item.propertyName ?? item.name).text), file);
        }
        assert(!/^plugin:dialog\|(ask|message|confirm)$/.test(node.text), file);
      }
      if (ts.isCallExpression(node) && ts.isIdentifier(node.expression)) {
        assert(!blocked.has(node.expression.text), file);
      }
      if ((ts.isPropertyAccessExpression(node) || ts.isElementAccessExpression(node)) &&
          ["window", "globalThis", "self"].includes(node.expression.getText(source))) {
        const name = ts.isPropertyAccessExpression(node) ? node.name.text : node.argumentExpression.getText(source).replace(/['"]/g,"");
        assert(!blocked.has(name), file);
      }
      ts.forEachChild(node, visit);
    };
    visit(source);
  }
  const { permissions } = JSON.parse(readFileSync(join(root,"../src-tauri/capabilities/default.json"),"utf8"));
  assert.deepEqual(permissions.filter((p:string) => p.startsWith("dialog:")).sort(), ["dialog:allow-open","dialog:allow-save"]);
});
