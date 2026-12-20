import assert from "node:assert/strict";
import { mkdtemp, mkdir, readFile, readdir, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test, { type TestContext } from "node:test";
import { listenFixture } from "./listenFixture.ts";
import { testWav } from "./manage.ts";
import { readListenInput } from "./media/listenFiles.ts";

async function session(t: TestContext) {
  const root = await mkdtemp(join(tmpdir(), "hh-listen-"));
  t.after(() => rm(root, { recursive: true, force: true }));
  const renders = join(root, "listen-renders");
  const input = {
    query: "比较",
    comparison: true,
    transcription: false,
    samples: [
      { index: 7, label: "A", start: 0, end: 1, inputLufs: -12.5, targetLufs: -15, matchGainDb: -2.5, wav: testWav() },
      { index: 2, label: "B", start: 0, end: 1, liveProject: true, wav: testWav() },
    ],
  };
  const transfer = await listenFixture(root, input);
  const folder = join(renders, "listen-" + transfer.transferId);
  return { input, transfer, root, renders, folder };
}

test("listening control frames carry digests and preserve the approved window ordering", async t => {
  const { input, transfer, root, renders } = await session(t);
  assert.ok(!JSON.stringify(transfer).includes(input.samples[0].wav));
  assert.ok(!JSON.stringify(transfer).includes(root));
  assert.deepEqual(await readListenInput(root, transfer), input);
  assert.deepEqual(await readdir(renders), []);
  await assert.rejects(readListenInput(root, transfer), /ENOENT/);
  await assert.rejects(readListenInput(root, input), /引用/);
});

test("changed or missing audio cannot leave a partial batch behind", async t => {
  const { input, transfer, root, renders, folder } = await session(t);
  const changed = Buffer.from(input.samples[0].wav, "base64");
  changed[50] ^= 1;
  await writeFile(join(folder, "1.wav"), changed);
  await assert.rejects(readListenInput(root, transfer), /校验失败/);
  assert.deepEqual(await readdir(renders), []);
  const next = await listenFixture(root, input);
  await rm(join(renders, "listen-" + next.transferId, "0.wav"));
  await assert.rejects(readListenInput(root, next), /ENOENT/);
  assert.deepEqual(await readdir(renders), []);
});

test("invalid or linked transfer roots cannot address other session assets", async t => {
  const { transfer, root, folder } = await session(t);
  await assert.rejects(readListenInput(root, { ...transfer, transferId: "../external" }), /引用/);
  const target = join(root, "external");
  await mkdir(target);
  const asset = join(target, "0.wav");
  await writeFile(asset, "untouched");
  await rm(folder, { recursive: true });
  await symlink(target, folder, process.platform === "win32" ? "junction" : "dir");
  await assert.rejects(readListenInput(root, transfer), /链接/);
  assert.equal(await readFile(asset, "utf8"), "untouched");
});
