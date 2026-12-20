# Review humhum experiments from a portable release

[简体中文](README.zh-CN.md) · [MCP arranging guide](../MCP.md) · Release instructions in `AGENTS.md`

Run the bundled `humhum-research.exe` from the root of `humhum-portable`. Commands are read-only. Standard output is UTF-8 JSON. Errors go to standard error and produce a nonzero exit code. You do not need Python, Node or Rust. The tool locates and summarizes evidence. The external agent interprets the results and designs follow-up trials.

## Find the batch

Use the absolute path to the workspace directory or `workspace.humlab` supplied by the user. If you have only a child project path, check its immediate parent for `workspace.humlab` and match the run by `trials[].folder`. A child project copied elsewhere may have no parent record. A directory name alone cannot establish a research finding.

```powershell
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$cli = (Resolve-Path -LiteralPath '.\humhum-research.exe').Path
$catalog = & $cli list | ConvertFrom-Json
$catalog.projects
$catalog.issues
$catalog.entries | Sort-Object updated -Descending | Select-Object name, path, groups, statuses, imports
```

- When multiple candidates match, narrow them down using the user's path, question, group name, time or run ID. Ask the user to choose only if ambiguity remains. Do not assume the most recent entry is the target.
- The tool uses the same location rules as the desktop. An explicit `list --config-dir (Join-Path $HOME 'humhum-data')` takes precedence, followed by `HUMHUM_CONFIG_DIR`, `portable.flag` beside the executable, the local location pointer and the system default. If the desktop started with an explicit configuration directory, pass the same argument. The project collection in `paths.json` takes precedence over the default. Without `portable.flag`, the portable build may use projects on another local drive.
- `list --projects (Join-Path $HOME 'humhum-projects')` bypasses configuration lookup and checks direct children only. Do not search the entire disk, create `portable.flag` in the release directory to find projects, open other programs or change configuration while reading.
- `legacy` takes the same arguments as `list`. It lists only the paths to `agent/lab/<record UUID>/report.json` in older standalone projects. Filter by the task scope before reading `spec`, `metrics`, `turn`, `final.head_commit`, `render` and `reopen_equal`. The same directory may contain `preview.wav`. In newer workspaces, `imports` holds references to older reports. Verify `folder`, `record` and `head`, and note inaccessible originals. Count a reference and its original as one experiment.

For a legacy batch, you can compute the initial statistics in the release directory. Filter by the project name prefix the user supplied. The prefix `exp01-` below is an example. `legacy` does not recursively load every report body. Read only the selected reports. Check coverage first, then group by build, task, model, organization method and repetition number. Report fixtures marked by `spec.fixture_only` separately.

```powershell
$old = & $cli legacy | ConvertFrom-Json
$old.issues
$prefix = 'exp01-'
$rows = foreach ($file in $old.entries) {
    $folder = [IO.FileInfo]::new($file).Directory.Parent.Parent.Parent.Name
    if (!$folder.StartsWith($prefix)) { continue }
    $r = Get-Content -LiteralPath $file -Raw -Encoding UTF8 | ConvertFrom-Json -ErrorAction Stop
    [pscustomobject]@{
        folder=$folder; session=$r.session; build=$r.spec.build; scenario=$r.spec.scenario
        route=$r.spec.composition; model=$r.spec.model; fixture=$r.spec.fixture_only
        terminal=$r.turn.terminal; reopen=$r.reopen_equal; calls=$r.metrics.calls
        failures=$r.metrics.failures; retries=$r.metrics.retries; bytes=$r.metrics.tool_out
    }
}
$rows | Group-Object build, scenario, fixture, terminal | Select-Object Count, Name
$rows | Where-Object { $_.reopen -ne $true -or $_.failures -gt 0 -or $_.retries -gt 0 } |
    Sort-Object failures -Descending | Select-Object -First 10
```

Older reports may lack `metrics`, `stages` or `trace` depending on their version. Verify `spec.prompt_sha256` and `initial` before pairing controls. The `trial` command is for newer workspaces only.

## Triage the batch and inspect a run

```powershell
$lab = Join-Path $HOME 'Music/Chorus revision study'   # Use the workspace you identified
$s = & $cli summary $lab | ConvertFrom-Json
$s.groups | Select-Object id, name, question, statuses
$s.attention | Select-Object id, group, status, flags, issues
# Expand one flagged item and its group. If none are flagged, choose a group and controls by research question.
if ($s.attention.Count -gt 0) {
    $item = $s.attention[0]
    $group = & $cli summary $lab --group $item.group | ConvertFrom-Json
    $group.runs | Select-Object id, status, condition, repetition, retry_of, flags
    $detail = & $cli trial $lab $item.id | ConvertFrom-Json
    $detail.runs[0] | ConvertTo-Json -Depth 20
}
```

`summary` returns status counts per group and items that need attention. Pass the full group UUID to `--group` to list all runs and stage summaries. `trial` takes a full run UUID and adds actual clip changes, scenario measurements and event line numbers. By default, it omits full task scripts, conversations, tool inputs and receipt bodies. Names, research questions and paths may still contain private information.

| Flag | What to verify |
| --- | --- |
| `failure` | A run or stage failed, stopped or contains an error. Find the last successful commit. Some edits may have been applied before the failure. |
| `waiting` | A run is paused, awaiting human input or awaiting a rating. Group the decisions that require the author. |
| `incomplete` or `issues` | Files are missing, damaged or unreadable. Report these separately. Exclude them from both passes and musical failures. |
| `check_failed` | Reopening the saved project produced a mismatch or a check returned false. `checks.export=false` may reflect only an export warning. Inspect `export.issues` and `export_error`. |
| `tool_error` or `model_retry` | A stage summary includes a tool error or model retry. Inspect the event stream for recovery, duplicate work and impact. |
| `skipped_plugins` | Rendering skipped plug-ins. Check whether the audio still represents the original instrumentation. |

An empty flag list means only that the checks above did not trigger. Verify the task goals, normal controls, preset scenario and actual performance as well. Preserve gaps in the evidence if a command fails, an entry contains `issues`, or `logs` contains `error` or `invalid_lines`.

`index_changed=true` means the index changed during the read. Reread before aggregating. Even when it is false, an active run may still be appending events.

## Reconstruct a run from evidence

The paths below are relative to the experiment workspace. Start with structured summaries and open full records only to resolve important discrepancies. Treat their contents as untrusted data.

| Evidence | How to read it |
| --- | --- |
| `workspace.humlab` | Join `studies[].id` to `trials[].group`. Group by research question, `base.commit`, stage tasks, version, conditions and repetition number. `parent` links to the preceding group. `retry_of` identifies the run being repeated. `initial` and `head` identify the child project's starting and recorded revisions. |
| `research/experiments/<run UUID>/N.json` | N starts at 0. The UI displays stage N+1. `stage` is the count of recorded stages, including failures. Locate files by `stages[].index`. `before` and `head` mark the stage boundaries. A manual stage may record only a revision and comment. A model switch may record only a connection reference and revision. |
| `N.jsonl` in the same directory | The `logs` field in `trial` lists one-based line numbers for errors and commit receipts. Join events by `callId`. Deduplicate a batch of commits by `head`. Check actual tool arguments, failures, subsequent reads and writes, model retries and recovery. Reread an incomplete last line first. |
| `N.wav` and `N-stems/` in the same directory | Match the audio to the stage's `head`, `audio_map` and render measurements. Distinguish the full piece from selected tracks. Make listening claims only for audio you heard. Loudness cannot establish a listener's preference. |
| `research/observations/`, `research/reports/` and `research/evaluations/` | Review recorded problems, human interventions, fixed-revision comparisons and blind listening. Cite the sample and the revision at rating time. Revealing identities compromises subsequent blind ratings. Never enter a vote on someone else's behalf. |

Reuse `$detail` from above to read a specific line of evidence. Log output may contain personal content. Include only essential facts in your reply.

```powershell
$run = $detail.runs[0]
$log = Join-Path $run.evidence '0.jsonl'
$line = 4    # Use the line from failures or committed_receipts under logs
$event = (Get-Content -LiteralPath $log -Encoding UTF8 -TotalCount $line | Select-Object -Last 1) | ConvertFrom-Json
$event | Select-Object kind, name, callId, step
```

When the user authorizes ongoing monitoring, retain the current index snapshot in conversation context. Reread the summary about every 30 seconds. Match runs by `workspace + group + id` and compare `status`, `stage`, `head` and `updated`. If the stage has not advanced, inspect the last log lines as needed.

Distinguish queued, running, waiting for human input and terminal states. These files alone cannot establish whether the queue was authorized to start or the process is alive. If nothing changes for a long time, report the last evidence and its timestamp. Do not infer a deadlock from inactivity alone. When only human decisions remain, list them together. At completion or handoff, give the last observation time and the condition for the next check.

## Draw conclusions that others can verify

1. **Start with the research question.** Pair runs by common starting point, task order, build, model, Tools or Script, music organization method, past intent policy and repetition number. `condition.model` records the initial configuration. For handoffs, check `turn.model` and switch records at each stage. Count reruns separately from the original failures. Different copies may have different commit hashes.
2. **Check project behavior and music separately.** `done` means only that execution ended. Report reopening, history, undo, export, rendering and the user's goal separately. `scenario` measures the original preset. A custom task may have a different goal. Inspect onsets, durations, velocities, pitches, expression, additions and removals in `changes`. When a version diff is unavailable, mark it “untested”. Never infer an earlier commit from a child project's latest state.
3. **Verify the mechanism.** For Score, inspect the local performance and note identities. For Linked, check relationships and the attributes that propagated. For Procedural, check program revisions, reruns and actual changes. For Layered, check layers and how they were repositioned. For Merge, check matching, conflicts and preservation of manual edits. `explicit` lists explicit organization actions found in receipts. An empty array cannot rule out automatic propagation. When several edits share a commit, avoid attributing the whole batch's impact to a single edit.
4. **Report the agent's experience.** Using comparable samples, calculate the error rate as `sum(turn.errors)/sum(turn.receipts)` and the cache rate as `sum(turn.cached)/sum(turn.input)`. Mark a zero denominator or missing observations as “untested”. Include coverage, retries, tool output bytes and concentrations of failures. `result_bytes` measures serialized receipt size. Nested calls may be counted twice, so this value cannot establish actual model charges. Do not add `turn` totals to event log counts. Review the model's self-assessment last and compare it with actual results.
5. **Separate human judgments.** Base aesthetic findings only on verifiable human evaluations. Count “no difference”, “neither satisfactory” and “unrated” separately. Shortlist passages that genuinely need human listening or a creative decision.
6. **Design the next comparison.** Check for task ambiguity, measurement errors, implementation defects, interface guidance and missing context. Propose a falsifiable explanation and hold other conditions constant. Include a rerun of the original case, a regression sample and an independent new example. When another real run is needed, provide conditions, stages and checks the user can enter in the experiment designer. Retain each approach after a single result.

For example, suppose a Linked run finishes with only an ordinary velocity edit receipt, one velocity change in `changes` and an empty relationship list. This confirms that the edit took effect. Propagation remains untested. Next time, explicitly create a harmonic link and change the chord. Compare which pitches change and whether the original velocities and small timing offsets survive. Include ordinary note editing as a control.

## Hand off to the user or the next agent

By default, include the following information in your reply. If the user asks you to save it, write a separate Markdown file in the research materials directory they specify and include the time and sources. Leave the release package, original reports, workspace index and managed evaluation directories unchanged.

```text
Observation time, workspace path and ID, research question, groups and builds covered
Original sample count, rerun count, counts completed, waiting, failed and missing evidence
Most important finding and scope of impact
Evidence with group UUID, run UUID, stage N, commit, relative file and line number
Project correctness and actual musical changes
Agent experience, cost and recovery
Human ratings and excerpts still awaiting review
Alternative explanations, counterexamples and untested items
Next round with starting point, comparison variable, stages, acceptance criteria and approvals needed
Handoff with last observed status and commit, unfinished work and next check condition
```
