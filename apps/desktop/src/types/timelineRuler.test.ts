import assert from "node:assert/strict";
import test from "node:test";
import { buildMeterMap } from "./meter.ts";
import {
  computeRulerTicks,
  formatPosition,
  formatRangeLabel,
  formatSpanDuration,
  minimumSpanBeats,
  snapBeatValue,
  type TimelineContext,
} from "./timelineRuler.ts";

function makeCtx(overrides: Partial<TimelineContext> = {}): TimelineContext {
  return {
    meterMap: buildMeterMap([{ beat: 0, numerator: 4, denominator: 4 }]),
    tempoMap: [{ beat: 0, bpm: 120 }],
    sampleRate: 48000,
    timecodeFps: 30,
    ...overrides,
  };
}

test("bars formatting avoids BAR prefix and respects 4/4, 2/4, 6/8 and meter changes", () => {
  const ctx44 = makeCtx();
  assert.equal(formatPosition(0, "bars", ctx44), "1");
  assert.equal(formatPosition(0, "bars", ctx44, { alwaysIncludeBeat: true }), "1.1");
  assert.equal(formatPosition(1, "bars", ctx44), "1.2");
  assert.equal(formatPosition(1.5, "bars", ctx44), "1.2.3");
  assert.equal(formatPosition(4, "bars", ctx44), "2");
  assert.ok(!formatPosition(80, "bars", ctx44).includes("BAR"));

  const ctx24 = makeCtx({ meterMap: buildMeterMap([{ beat: 0, numerator: 2, denominator: 4 }]) });
  assert.equal(formatPosition(2, "bars", ctx24), "2");
  assert.equal(formatPosition(3, "bars", ctx24), "2.2");

  const ctx68 = makeCtx({ meterMap: buildMeterMap([{ beat: 0, numerator: 6, denominator: 8 }]) });
  assert.equal(formatPosition(0, "bars", ctx68), "1");
  assert.equal(formatPosition(0.5, "bars", ctx68), "1.2");
  assert.equal(formatPosition(2.5, "bars", ctx68), "1.6");
  assert.equal(formatPosition(3, "bars", ctx68), "2");

  // Mid-song meter change from 4/4 at bar 1 to 3/4 at beat 4 (bar 2)
  const ctxMixed = makeCtx({
    meterMap: buildMeterMap([
      { beat: 0, numerator: 4, denominator: 4 },
      { beat: 4, numerator: 3, denominator: 4 },
    ]),
  });
  assert.equal(formatPosition(4, "bars", ctxMixed), "2");
  assert.equal(formatPosition(6, "bars", ctxMixed), "2.3");
  assert.equal(formatPosition(7, "bars", ctxMixed), "3");
});

test("time, timecode, and samples formatting handle tempo changes and sample rates", () => {
  // 120 BPM for first 4 beats (2s), then 60 BPM (1s per beat)
  const ctx = makeCtx({
    tempoMap: [
      { beat: 0, bpm: 120 },
      { beat: 4, bpm: 60 },
    ],
    sampleRate: 44100,
    timecodeFps: 24,
  });

  assert.equal(formatPosition(2, "time", ctx), "00:01.000");
  assert.equal(formatPosition(4, "time", ctx, { compact: true }), "00:02");
  assert.equal(formatPosition(6, "time", ctx), "00:04.000");
  assert.equal(formatPosition(7202, "time", ctx), "02:00:00.000");

  // At 6s (beat 8), 24fps => 144 frames => 6s 00 frames
  assert.equal(formatPosition(8, "timecode", ctx), "00:00:06:00");
  assert.equal(formatPosition(4.5, "timecode", ctx), "00:00:02:12");

  // At 4s (beat 6), 44100 Hz => 176,400 samples
  assert.equal(formatPosition(6, "samples", ctx), "176,400");

  const ctx30 = makeCtx({ timecodeFps: 30, sampleRate: 48000 });
  assert.equal(formatPosition(2, "timecode", ctx30), "00:00:01:00");
  assert.equal(formatPosition(2, "samples", ctx30), "48,000");
  assert.equal(formatRangeLabel(0, 4, "bars", ctx30), "1–2");
  assert.equal(formatSpanDuration(0, 8, "bars", ctx30), "2 小节");
});

test("computeRulerTicks prevents label overlap at low zoom in 2/4 and generates sub-ticks when zoomed in", () => {
  const ctx24 = makeCtx({ meterMap: buildMeterMap([{ beat: 0, numerator: 2, denominator: 4 }]) });
  const lowZoom = computeRulerTicks(0, 64, 10, "bars", "auto", ctx24);
  const labeled = lowZoom.ticks.filter((t) => t.label);
  assert.ok(labeled.length >= 2);
  for (let i = 1; i < labeled.length; i++) {
    const pxGap = (labeled[i].beat - labeled[i - 1].beat) * 10;
    assert.ok(pxGap >= 46 - 1e-6, `Expected >=46px gap, got ${pxGap}`);
  }
  assert.ok(labeled.every((t) => !t.label!.includes("BAR")));

  const highZoom = computeRulerTicks(0, 8, 96, "bars", "1/16", ctx24);
  assert.ok(highZoom.ticks.some((t) => t.tier === "major" && t.label === "1"));
  assert.ok(highZoom.ticks.some((t) => t.tier === "minor" && t.label === "1.2"));
  assert.ok(highZoom.ticks.some((t) => t.tier === "sub"));

  const timeTicks = computeRulerTicks(0, 32, 24, "time", "auto", makeCtx());
  assert.ok(timeTicks.ticks.some((t) => t.label === "00:00"));
});

test("snapBeatValue supports smart, grid, events, grid_events, playhead, relative, and bypass", () => {
  const ctx = makeCtx();
  const baseCfg = {
    enabled: true,
    mode: "grid" as const,
    reference: "absolute" as const,
    unit: "bars" as const,
    division: "1/4" as const,
    pxPerBeat: 24,
  };

  assert.equal(snapBeatValue(1.37, baseCfg, ctx), 1);
  assert.equal(snapBeatValue(1.37, { ...baseCfg, division: "1/8" }, ctx), 1.5);
  assert.equal(snapBeatValue(1.37, { ...baseCfg, bypass: true }, ctx), 1.37);
  assert.equal(snapBeatValue(1.37, { ...baseCfg, enabled: false }, ctx), 1.37);

  // Relative snap preserves sub-beat offset
  assert.equal(snapBeatValue(2.13, { ...baseCfg, reference: "relative" }, ctx, undefined, 0.12), 2.12);

  // Events snap
  assert.equal(
    snapBeatValue(3.38, { ...baseCfg, mode: "events" }, ctx, { eventBeats: [3.5] }),
    3.5
  );
  // Outside threshold (11 / 24 = 0.458 beats) stays free in events-only mode
  assert.equal(
    snapBeatValue(2.8, { ...baseCfg, mode: "events" }, ctx, { eventBeats: [3.5] }),
    2.8
  );

  // Playhead snap
  assert.equal(
    snapBeatValue(5.1, { ...baseCfg, mode: "playhead" }, ctx, { playheadBeat: 5.23 }),
    5.23
  );

  // Grid + events prefers closer magnetic event over grid
  assert.equal(
    snapBeatValue(3.41, { ...baseCfg, mode: "grid_events" }, ctx, { eventBeats: [3.43] }),
    3.43
  );

  // Time snap at 120 BPM (1s = 2 beats)
  assert.equal(
    snapBeatValue(1.85, { ...baseCfg, unit: "time", division: "1s" }, ctx),
    2
  );

  // Meter-change alignment (bar 2 starts at beat 3 in 3/4, bar 3 at beat 6)
  const mixedCtx = makeCtx({
    meterMap: buildMeterMap([
      { beat: 0, numerator: 3, denominator: 4 },
      { beat: 3, numerator: 4, denominator: 4 },
    ]),
  });
  assert.equal(
    snapBeatValue(5.8, { ...baseCfg, division: "bar" }, mixedCtx),
    7
  );
  assert.ok(minimumSpanBeats(baseCfg, ctx) >= 1);
});

test("long arrangements cover the entire ruler at true subpixel scale",()=>{
  for(const px of [0.02,0.001,0.6,1.02]){
    for(const unit of ["bars","time","timecode","samples"] as const){
      const {ticks}=computeRulerTicks(0,1100/px,px,unit,"auto",makeCtx());
      assert.ok(ticks.length<1000);
      assert.ok(ticks.at(-1)!.beat*px>950,unit+" "+px);
      const labels=ticks.filter(t=>t.label);
      assert.ok(labels.length>1,unit+" "+px);
      for(let i=1;i<labels.length;i++)assert.ok((labels[i].beat-labels[i-1].beat)*px>=45);
    }
  }
});
