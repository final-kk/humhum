import assert from "node:assert/strict";
import test from "node:test";
import { candidates, enableModel, type AgentConfig, type ProviderConnection } from "../../../agent/modelCatalog.ts";
import { accountFor, preferenceChanges, replaceAccount, selectModels } from "./connections.ts";
import { defaultExecution, executionModes } from "../Agent/executionMode.ts";

const source: ProviderConnection = { id:"a", name:"个人", source:"google" };
const second: ProviderConnection = { id:"b", name:"工作室", source:"google" };
function setup(): AgentConfig {
  const models = [source,second].flatMap(provider =>
    ["gemini-4-hydrogen","gemini-3.8-flash-tts"].map(slug => enableModel(provider,{slug,label:slug},[])));
  return { providers:[source,second],models,revision:1,facts:[],
    behavior:{preferNativeAudio:true,autoAttachSelection:true,promptScript:"",scriptEnabled:false},
    bindings:{chat:models[0].id,listen:models[2].id,speech:models[1].id,music:null,decision:null} };
}

test("chat and preferences list Script before Tools", () => {
  assert.deepEqual(executionModes().map(mode => mode.value), ["script", "tools"]);
});

test("new chats start in Script unless the user selects Tools", () => {
  const { behavior } = setup();
  assert.equal(defaultExecution(), "script");
  assert.equal(defaultExecution(behavior), "script");
  assert.equal(defaultExecution({ ...behavior, scriptMode: false }), "tools");
  assert.equal(defaultExecution({ ...behavior, scriptMode: true }), "script");
});

test("listening preference saves with model defaults without committing other conversation drafts", () => {
  const saved = setup();
  const draft = structuredClone(saved);
  draft.behavior.preferNativeAudio = false;
  const toggle = preferenceChanges(saved, draft);
  assert.equal(toggle.defaultsDirty, true);
  assert.equal(toggle.conversationDirty, false);
  assert.deepEqual(toggle.defaults.bindings.listen, saved.bindings.listen);
  draft.behavior.scriptMode = false;
  draft.bindings.listen = null;
  const { defaults, conversation } = preferenceChanges(saved, draft);
  assert.deepEqual(defaults.behavior, { ...saved.behavior, preferNativeAudio: false });
  assert.equal(defaults.bindings.listen, null);
  assert.deepEqual(conversation.behavior, { ...saved.behavior, scriptMode: false });
  assert.deepEqual(conversation.bindings.listen, saved.bindings.listen);
  assert.equal(preferenceChanges(defaults, draft).defaultsDirty, false);
  assert.equal(preferenceChanges(defaults, draft).conversationDirty, true);
  assert.equal(preferenceChanges(conversation, draft).defaultsDirty, true);
  assert.equal(preferenceChanges(conversation, draft).conversationDirty, false);
});

test("copy isolates credentials by ID, preserves order and never reassigns defaults",() => {
  const original = setup();
  const copy = accountFor(original,source,true);
  assert.notEqual(copy.provider.id,source.id);
  assert.deepEqual(copy.models.map(m => m.id.slug),original.models.slice(0,2).map(m => m.id.slug));
  copy.models[0].spec.context!.budget = 123;
  assert.notEqual(original.models[0].spec.context!.budget,123);
  const { next,cleared } = replaceAccount(original,copy.provider.id,copy);
  assert.deepEqual(cleared,[]);
  assert.deepEqual(next.bindings,original.bindings);
  assert.equal(candidates(next,"chat").length,3);
  assert.equal(candidates(next,"music").length,0);
});

test("deactivation preserves saved settings and explicit reactivation does not rebind defaults",() => {
  const config = setup();
  config.models[0].spec.context!.budget = 256000;
  const account = accountFor(config,source);
  const speech = account.models[1];
  const draft = selectModels(account,[{slug:speech.id.slug,label:speech.label}],config);
  const { next,cleared } = replaceAccount(config,source.id,draft);
  assert.deepEqual(cleared,["chat"]);
  assert.equal(next.bindings.chat,null);
  assert.equal(candidates(next,"chat").length,1);
  assert.deepEqual(next.bindings.listen,config.bindings.listen);
  assert.equal(next.inactiveModels?.length,1);
  const restored = selectModels(accountFor(next,source),account.models.map(m => ({slug:m.id.slug,label:m.label})),next);
  const saved = replaceAccount(next,source.id,restored).next;
  assert.equal(saved.inactiveModels,undefined);
  assert.equal(saved.bindings.chat,null);
  assert.equal(candidates(saved,"chat")[0].spec.context!.budget,256000);
});

test("deleting an account or removing a capability only affects its exact bindings",() => {
  const config = setup();
  const account = accountFor(config,source);
  account.models[0] = {...account.models[0],spec:{...account.models[0].spec,tools:false}};
  assert.deepEqual(replaceAccount(config,source.id,account).cleared,["chat"]);
  const { next,cleared } = replaceAccount(config,source.id);
  assert.deepEqual(cleared,["chat","speech"]);
  assert.deepEqual(next.bindings,{chat:null,listen:config.bindings.listen,speech:null,music:null,decision:null});
  assert(next.models.every(m => m.id.providerId === second.id));
  assert.equal(config.providers.length,2);
});
