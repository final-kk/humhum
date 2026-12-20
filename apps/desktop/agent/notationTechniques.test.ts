import assert from "node:assert/strict";
import test from "node:test";
import { readers } from "./references/readers.ts";
import type { Source } from "./references/store.ts";

const source = { format: "musicxml" } as Source;
const note = (step: string, notations = "") => `
  <note><pitch><step>${step}</step><octave>4</octave></pitch><duration>1</duration>
  <voice>1</voice><type>quarter</type><notations>${notations}</notations></note>`;
const score = (measures: string) => Buffer.from(`
  <score-partwise version="4.0"><part-list><score-part id="P1"><part-name>Solo</part-name></score-part></part-list>
    <part id="P1">${measures}</part>
  </score-partwise>`);

test("MusicXML preserves tablature and links hammer-ons, pull-offs and slides", async () => {
  const a = note("C", '<technical><string>2</string><fret>1</fret><hammer-on type="start" number="1">H</hammer-on></technical>');
  const b = note("D", '<technical><string>2</string><fret>3</fret><hammer-on type="stop" number="1"/><pull-off type="start" number="1">P</pull-off></technical>');
  const c = note("C", '<slide type="start" number="2"/><technical><string>2</string><fret>1</fret><pull-off type="stop" number="1"/></technical>');
  const d = note("G", '<slide type="stop" number="2"/><technical><string>2</string><fret>8</fret></technical>');
  const {record} = await readers.musicxml.read(source, score(`<measure number="1">${a+b+c+d}</measure>`), "notation", {});
  const notes = record.notes!;
  assert.deepEqual(notes.map(n => n.articulation), [undefined, "hammer_on", "pull_off", "slide"]);
  assert.deepEqual(notes.map(n => n.performance?.fret), [1, 3, 1, 8]);
  assert.deepEqual(notes.slice(1).map(n => n.performance?.transition_from), notes.slice(0, 3).map(n => n.reference_id));
});

test("MusicXML slurs cross measures and do not create dangling excerpt links", async () => {
  const a = note("C", '<slur type="start" number="1"/>');
  const b = note("D");
  const c = note("E", '<slur type="stop" number="1"/>');
  const xml = score(`<measure number="1">${a+b}</measure><measure number="2">${c}</measure>`);
  const whole = await readers.musicxml.read(source, xml, "notation", {});
  const notes = whole.record.notes!;
  assert.equal(notes[1]!.articulation,"legato");
  assert.equal(notes[2]!.performance?.transition_from,notes[1]!.reference_id);
  const tail = await readers.musicxml.read(source, xml, "notation", {start_measure:2,count:1});
  assert.equal(tail.record.notes?.[0]?.performance,undefined);
});
