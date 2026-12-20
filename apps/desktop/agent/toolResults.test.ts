import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { modelToolResult, readToolResult, scriptResult } from "./runtime/receipts/toolResults.ts";

test("replays the missing receipt and guessed telemetry path without hiding failures", async () => {
  const directory = await mkdtemp(join(tmpdir(), "humhum-receipts-"));
  const phrases = Array.from({ length: 35 }, (_, index) => ({
    phrase_id: `phrase-${index}`, status: index < 31 ? "failed" : "ready",
    ...(index < 31 ? { error: `${index} 音素未找到 ${"🎵".repeat(index === 0 ? 900 : 80)}` } : {}),
  }));
  const render_summary = { total: 35, failed: 31, ready: 4, pending: 0 };
  const telemetry = { track_metrics: [{ track_id: "lead", lufs: -20.6 }] };
  const original = { clip: { notes: "x".repeat(8_000) }, phrases, render_summary, telemetry };
  try {
    const compact = await modelToolResult(directory, "render_and_analyze", original, 1200) as {
      receipt_id: string; render_summary: typeof render_summary; failure_count: number;
    };
    const { receipt_id } = compact;
    const restored=await scriptResult(directory,receipt_id);
    assert.equal(restored.tracks[0].id,"lead");
    assert.equal(restored.clip.notes.length,8000);
    await assert.rejects(scriptResult(directory,"../secret"),/Invalid receipt/);
    await assert.rejects(scriptResult(directory,"r_000000000000"),/not found/);
    assert.deepEqual(compact.render_summary, render_summary);
    assert.equal(compact.failure_count, 31);
    const listing = await readToolResult(directory, { tool_name: "render_and_analyze" });
    assert.equal("receipts" in listing && listing.receipts?.[0].receipt_id, receipt_id);

    async function readAll(path: string): Promise<unknown> {
      const items: [string, unknown][] = [];
      let cursor: number | undefined = 0;
      let text = "";
      while (cursor !== undefined) {
        const page = await readToolResult(directory, { receipt_id, path, cursor });
        assert.ok(!("error" in page) || !page.error);
        if ("value" in page) return page.value;
        if ("text" in page && page.text !== undefined) {
          text += page.text;
          if (page.next_cursor === undefined) return text;
        } else if ("items" in page && page.items && "kind" in page) {
          for (const item of page.items)
            items.push([item.key, item.expandable ? await readAll(item.path) : item.value]);
          if (page.next_cursor === undefined)
            return page.kind === "array" ? items.map(([, value]) => value) : Object.fromEntries(items);
        } else {
          throw new Error("Expected a receipt page");
        }
        cursor = "next_cursor" in page ? page.next_cursor : undefined;
      }
    }

    assert.deepEqual(await readAll("/result"), {clip:original.clip,phrases,render_summary,master:{},tracks:[{id:"lead",lufs:-20.6}],masking:[]});
    assert.deepEqual((await readAll("/failures") as { error: string }[]).map(({ error }) => error),
      phrases.slice(0, 31).map(({ error }) => error));
    const missing = await readToolResult(directory, { receipt_id: "r_000000000000" });
    assert.equal(missing.error_code, "receipt_not_found");
    assert.ok(!JSON.stringify(missing).includes(directory));
    const guessed = await readToolResult(directory, { receipt_id, path: "/result/per_track" });
    assert.equal(guessed.error_code, "receipt_field_not_found");
    assert.ok("items" in guessed && guessed.items?.some((entry) => entry.path === "/result/tracks"));
    const invalid = await readToolResult(directory, { receipt_id: "../other-session" });
    assert.equal(invalid.error_code, "bad_receipt_id");
  } finally {
    await rm(directory, { force: true, recursive: true });
  }
});

test("small FFT measurements keep their values and expose the same archived receipt", async () => {
  const directory = await mkdtemp(join(tmpdir(), "humhum-spectrum-"));
  try {
    const telemetry = { spectrum_bands: [{ center_hz: 440, magnitude_db: -22 }] };
    const result = await modelToolResult(directory, "export_audio", { telemetry }, 4096) as {receipt_id: string; spectrum: typeof telemetry.spectrum_bands};
    assert.deepEqual(result.spectrum, telemetry.spectrum_bands);
    const archived = await readToolResult(directory, { receipt_id: result.receipt_id, path: "/result/spectrum/0/magnitude_db" });
    assert.equal("value" in archived && archived.value, -22);
  } finally { await rm(directory, { force: true, recursive: true }); }
});
