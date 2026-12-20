# Numeric write rules for projects

[简体中文](NUMERIC.zh-CN.md) · [Documentation](../README.md)

Tempo comes from `global.tempo_map`. The transport shows the tempo at the first beat. New projects default to 120 BPM. Editing the first beat in the transport preserves later tempo points. When an agent sets a single tempo with `set_global_context.bpm`, it replaces the entire map. Submit a complete `tempo_map` to preserve tempo changes. MIDI import can calculate tempo from microseconds per quarter note, for example `60_000_000 / 857143`. Fractional BPM values are expected. Ordinary note and mix edits never re-estimate project tempo from the content.

## Write precision

These limits apply when a user or agent explicitly writes a value. The storage type also limits significant digits for floating-point fields.

| Field | Maximum decimal places | Example |
| --- | ---: | --- |
| BPM, range 20 to 300 | 3 | 119.89999 → 119.899 |
| Beat position, duration in beats, displacement, manually entered source start in seconds | 9 | 1/3 → 0.333333333 |
| dB, target LUFS, Hz, milliseconds, cents | 3 | −6.78999 → −6.789 |
| EQ Q factor | 5 | 1.234569 → 1.23456 |
| Compression ratio | 4 | 2.66669 → 2.6666 |
| Continuous controls such as pan, normalized velocity, expression and wet mix | 6 | 0.33333399999 → 0.333333 |

1. Reject non-finite numbers and unsafe integers before JSON encoding. The write decoder repairs small floating-point errors in known integer fields and checks boundaries that narrowing to `f32` could obscure. A pitch of 60.00000000000001 can be restored to 60. A pitch of 60.9 is rejected. IDs, frame numbers and program-defined data are exempt from decimal truncation.
2. Check the range. Allow at most two units in the last place for errors caused by adjacent floating-point values. For nonnegative fields near zero, also allow negative residuals down to minus two times `f64::EPSILON`, covering `0.3 - 0.2 - 0.1`. Keep values already on a valid increment unchanged. Snap to a nearby increment only when the deviation is smaller than one eighth of an increment and comes from floating-point error. Truncate other excess digits toward zero. Normalize negative zero to zero.
3. Validate intervals, ordering and representability using the values that will be written. A duration truncated to zero, coincident start and end positions, or overlapping tempo or automation points cause an error. Half-open intervals include the start and exclude the end. Any invalid step prevents publication of the whole transaction.
4. Compare normalized values when detecting changes. If project content is unchanged, keep the original commit, undo stack and frozen signal. The agent step’s `normalization` can report `repaired`, `truncated` and the first adjusted BPM pair in `tempo`. A preview lists the affected steps under `normalized_steps`. Counts cover fields actually repaired during decoding and command processing. They exclude no-op edits already removed by a script.

## Preserving source precision

- Process only fields touched by this edit. Preserve the source precision of imported MIDI tempos, MIDI velocity encoded as `n/127`, recordings, audio sample positions, warp anchors, take frames, plug-in readbacks and measurements. Opening, querying, saving, jumping through history, undoing and redoing leave existing values intact.
- Preserve a plug-in’s normalized values for continuous VST3 parameters. For discrete parameters, choose the nearest step using the count declared by the plug-in. The worker readback is authoritative. Reject inputs outside 0 to 1.
- For aligned positions, add and subtract in billionths of a beat within the exactly representable range. For consecutive triplets and similar patterns, derive each duration from adjacent absolute subdivision points. Repeatedly adding a truncated 1/3 beat still accumulates error.
- Apply numeric policies only at input and on the control plane. Real-time audio callbacks, DSP sample processing and storage serialization perform no global rounding. Never write formatted display values back to unedited fields.

## Extending and verifying the policy

For each new writable field, choose precision, bounds or a source-preservation policy in the [schema numeric module](../../crates/humhum-schema/src/numeric/mod.rs). Check [input decoding](../../crates/humhum-schema/src/numeric/wire.rs), [real-time controls](../../crates/humhum-schema/src/numeric/controls.rs) and [command processing](../../crates/humhum-state/src/numeric.rs). Exhaustive matching checks new commands. The [schema check](../../crates/humhum-schema/tests/numeric_policy.rs) flags new floating-point field names for classification. Fields sharing a name still need individual semantic checks.

Rust and TypeScript use the [same test vectors](../../crates/humhum-schema/src/numeric/vectors.json). Regression coverage includes repeated writes of valid increments, interval collisions, consistency between previews and batch commits, history replay, original media protection and local edits across 20,000 notes. Run these commands for a quick check.

```powershell
cargo test -p humhum-schema -p humhum-state -p humhum-edit --lib --test numeric_policy --test numeric
node --test apps/desktop/agent/numeric.test.ts
```
