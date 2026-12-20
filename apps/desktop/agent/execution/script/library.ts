import ts from "typescript";
import { join } from "node:path";
import { digest, directory, load, storeFile, type Row } from "../../runtime/receipts/data.ts";
import { attributes, changed, type Form, type Dependency } from "../../composition/shared/form.ts";
export type Revision = { id: string; form?: Form; deleted: boolean };
type Library = {
  scripts: Record<string, string>;
  forms?: Record<string, Form>;
  revisions?: Record<string, Revision[]>;
};
export async function library(
  book: Library,
  base: string,
  args: Row,
  currentForm: (keys: Dependency[]) => Promise<Form>,
): Promise<Row> {
  const { key, value, patch, restore, history, expectedVersion, dependsOn } = args;
  const writes = [value, patch, restore].filter((v) => v !== undefined).length;
  if (!writes && dependsOn !== undefined) throw Error("Set dependsOn when saving a library entry");
  if (key === undefined && !writes && !history)
    return {
      keys: Object.keys(book.scripts),
      formSpecific: Object.keys(book.forms ?? {}),
      entries: Object.keys(book.revisions ?? {}),
    };
  if (typeof key !== "string" || !key.trim() || Object.hasOwn(Object.prototype, key))
    throw Error("Invalid library key");
  const index = (book.revisions ??= {});
  const versions = index[key] ?? [];
  if (writes > 1 || (writes && history)) throw Error("Select one of value, patch, restore or history");
  if (history)
    return {
      key,
      versions: versions.map((v, i) => ({
        version: i + 1,
        deleted: v.deleted,
        dependsOn: Object.keys(v.form ?? {}),
      })),
    };
  if (!writes)
    return {
      key,
      value: book.scripts[key] ?? null,
      version: versions.length,
      dependsOn: Object.keys(book.forms?.[key] ?? {}),
      ...(book.forms?.[key] && {
        changed: changed(book.forms[key], await currentForm(Object.keys(book.forms[key]) as Dependency[])),
      }),
    };
  if (expectedVersion !== undefined && versions.length !== expectedVersion)
    throw Error("Stale library version. Current version " + versions.length);
  const dir = await directory(join(base, "script", "library"));
  let source = value;
  let form = book.forms?.[key];
  if (patch !== undefined) {
    const previous = book.scripts[key];
    if (!previous || !patch || typeof patch.replace !== "string" ||
        [patch.find,patch.symbol,patch.lines].filter(v=>v!==undefined).length!==1)
      throw Error("Choose find, symbol or lines, with replace");
    if (patch.find!==undefined) {
      if (typeof patch.find!=="string" || !patch.find || previous.indexOf(patch.find) < 0 || previous.indexOf(patch.find) !== previous.lastIndexOf(patch.find))
        throw Error("Patch must match exactly once. Use expectedVersion with symbol or lines:[first,last].");
      source = previous.replace(patch.find, () => patch.replace);
    } else {
      if(expectedVersion===undefined) throw Error("Use expectedVersion "+versions.length+" for a symbol or line patch");
      if(patch.symbol!==undefined){
        const ast=ts.createSourceFile(key+".ts",previous,ts.ScriptTarget.Latest,true);
        const matches=ast.statements.filter(n=>(ts.isFunctionDeclaration(n)||ts.isClassDeclaration(n)) && n.name?.text===patch.symbol ||
          ts.isVariableStatement(n) && n.declarationList.declarations.length===1 && n.declarationList.declarations[0].name.getText(ast)===patch.symbol);
        if(matches.length!==1) throw Error("Expected one top-level function, class or variable named "+patch.symbol);
        source=previous.slice(0,matches[0].getStart(ast))+patch.replace+previous.slice(matches[0].end);
      } else {
        const lines=previous.split(/\r?\n/);
        if(!Array.isArray(patch.lines)||patch.lines.length!==2||!patch.lines.every(Number.isSafeInteger)||
           patch.lines[0]<1||patch.lines[1]<patch.lines[0]||patch.lines[1]>lines.length)
          throw Error("Use inclusive lines [1.."+lines.length+"]");
        lines.splice(patch.lines[0]-1,patch.lines[1]-patch.lines[0]+1,...(patch.replace?[patch.replace]:[]));
        source=lines.join(previous.includes("\r\n")?"\r\n":"\n");
      }
    }
  } else if (restore !== undefined) {
    const revision = versions[restore - 1];
    if (!Number.isInteger(restore) || !revision || !/^[a-f0-9]{64}$/.test(revision.id))
      throw Error("Unknown library revision");
    source = await load<string | null>(join(dir, revision.id + ".json"), null);
    if (typeof source !== "string" || digest(source) !== revision.id)
      throw Error("Library revision missing or corrupt");
    form = revision.form;
  }
  if (typeof source !== "string") throw Error("Provide TypeScript source");
  if (dependsOn !== undefined) {
    if (
      !Array.isArray(dependsOn) ||
      dependsOn.some((k) => typeof k !== "string" || !Object.hasOwn(attributes, k))
    )
      throw Error("dependsOn must contain only " + Object.keys(attributes).join(", "));
    form = dependsOn.length ? await currentForm(dependsOn) : undefined;
  } else if (form && restore === undefined) form = await currentForm(Object.keys(form) as Dependency[]);
  if (!source) form = undefined;
  const id = digest(source);
  await storeFile(join(dir, id + ".json"), source);
  if (form) (book.forms ??= {})[key] = form;
  else if (book.forms) delete book.forms[key];
  if (source) book.scripts[key] = source;
  else delete book.scripts[key];
  index[key] = [...versions, { id, form, deleted: !source }];
  return { key, saved: !!source, version: versions.length + 1 };
}
