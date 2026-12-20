# Desktop shortcuts and commands

[简体中文](keyboard-shortcuts.zh-CN.md) · [Documentation](../README.md) · [Arranging and reviewing agent activity](../development/studio-ux.md)

**Windows and macOS share 133 built-in commands across 14 categories.** Pick a layout in **Preferences → Keyboard shortcuts** or press `Ctrl+K` / `⌘K` to search. The default humhum Modern layout binds 67 commands. The same key can perform different actions in different panels.

Try [revising the second chorus](../guides/arranging-with-an-agent.md). In the arrangement, use `Ctrl` / `⌘` and click the keyboard and bass track headers. Press `Ctrl+P` / `⌘P`, type `:9-16`, press Enter, then use `Shift+Space` to listen from bar 8. Open the bass clip, select one note, adjust its pitch with the arrow keys and press `Ctrl+Shift+K` / `⇧⌘K` to pin it to the agent draft. Your text and automatic attachment preferences stay intact. You choose when to send.

[Review mode](review-mode/README.md) has a separate design. No keys are assigned or reserved for it. Project transport, selection references and focus protection for existing players remain available.

## Default layout and compatibility

humhum Modern keeps Cubase tool numbers, zoom, snap and quantize shortcuts, borrows selection editing from Live and follows VS Code for command discovery. Four additional layouts map common actions with equivalents in humhum. The table shows Windows keys. Counts show commands with bindings on Windows / macOS. Alternate bindings count once.

| Layout | Bound | Duplicate to right | Quantize notes | Metronome | `F9` in arrangement | Record without keypad |
| --- | --- | --- | --- | --- | --- | --- |
| humhum Modern | 67 / 67 | `Ctrl+D` | `Q` | `C` | Unbound | `R` |
| Cubase | 64 / 64 | `Ctrl+D` | `Q` | `C` | Previous tool | `Alt+R` |
| Ableton Live | 57 / 57 | `Ctrl+D` | `Ctrl+U` | `O` | Record | `F9` or `Alt+R` |
| FL Studio | 58 / 57 | `Ctrl+B` | `Ctrl+Q` | `Ctrl+M` | Mixer | `R` |
| Logic Pro | 59 / 59 | `Ctrl+R` | `Q` | `K` | Unbound | `R` |

- `Ctrl+D` / `⌘D` deselects in FL Studio and is unbound in Logic Pro. Neither inherits the Modern duplicate binding.
- In Logic Pro, press `T` followed by `T`, `P`, `R`, `I` or `E` for pointer, pencil, range, scissors or eraser. `M` selects mute in the arrangement. Click a suggestion to use it. Press `Esc`, move focus or wait 2.3 seconds to cancel.
- Choosing scissors, splitting at the edit cursor and splitting at the playhead are distinct commands. Modern and Live use `Ctrl+E`, Cubase uses `Alt+X` and FL uses `Insert` for the edit cursor. Logic uses `Ctrl+T` for the playhead. The split point must be inside a selected clip.
- All five layouts use `Ctrl+K` / `⌘K` for the command palette. This takes over the [Cubase Repeat dialog](https://www.steinberg.help/r/cubase-pro/15.0/en/cubase_nuendo/topics/key_commands/key_commands_edit_category_c.html), [Live Key Map Mode](https://www.ableton.com/en/live-manual/12/live-keyboard-shortcuts/), [FL Graph Editor](https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/basics_shortcuts.htm) and [Logic Musical Typing](https://support.apple.com/en-ae/guide/logicpro/lgcp02bf31b6/mac) shortcuts. All layouts use `Ctrl+Shift+K` / `⇧⌘K` to pin references. Unbound commands remain searchable and customizable.

### macOS differences

In the Modern tables below, use Command `⌘` for primary `Ctrl` shortcuts and Option `⌥` for `Alt`. Shift appears as `⇧`. The interface displays keys for the active platform and shows actual Control as `⌃`.

| Action | macOS |
| --- | --- |
| Redo, preferences, open clip | `⇧⌘Z`, `⌘,`, `Return` |
| Delete | `⌫` or forward delete `⌦`. FL also uses `⌫` for deletion, leaving snap unbound on Mac |
| Song start | `Home` or `⌘←`. Logic uses `Home` or keypad Enter and keeps `⌘←` / `⌘→` for zoom |
| FL quick quantize and metronome | [Quick quantize](https://forum.image-line.com/viewtopic.php?t=336258) uses `⌥⌘Q`. Metronome uses `⌃M`. Quit and minimize stay available |
| Logic mute clip | `⌃M`, distinct from `⌘M` |
| Laptops | Function keys may require Fn or 🌐 depending on system settings. Use `Fn+←` for Home or search for split if Insert is missing. Cubase and Live support `⌥R` for recording |

[System shortcuts](https://support.apple.com/en-us/102650) take priority. Settings reject common reserved combinations including `⌘Q`, `⌘Space` and `Alt+F4`. If the system or an input method captures another key, run the command from the palette and rebind it.

## Commands, bindings and context

Menus, toolbars, the command palette, shortcut help, the main window and detached windows share one command registry. Each command has a stable ID, localized names and aliases, one primary category, a target type, availability conditions, reasons for being disabled, a risk level and a key repeat policy. Each binding separately records the platform, key combination or sequence, scope and activation conditions. The interface shows the effective binding.

For example, `editor.duplicateSelection` requires a focused editor and a selection that can be duplicated. It targets clips in the arrangement and notes in the piano roll. Opening the command palette preserves the source window and selection. Before execution, revalidate the project instance, branch, version read and target. If any are stale, prompt for a refresh. Never silently substitute a new selection.

### Finding shortcuts in the interface

Right-click a clip, note, track header or toolbar to see bindings along the right edge of the menu. Check marks appear to the left of the bindings. Hover over a tool, zoom slider, mixer fader or panel tab to see the active shortcuts. Saving a change updates the main window and detached panels. Removing a binding clears the key hint and keeps the control description.

Hints depend on the action and its target. For example, Modern uses `F2` to rename a track, so Rename in a clip menu has no key hint. Right-click a note and open **Timing, length and velocity** to find fine adjustments. Text fields keep the system editing keys. Even if you reassign Copy in the arrangement, `Ctrl+C` / `⌘C` still copies text in a field.

### Command categories

| Category | Count | Commands |
| --- | --- | --- |
| Project | 17 | Create, open, save, save as, import and export, handoff and lab projects |
| Edit | 6 | Undo, redo, cut, copy, paste and duplicate to the right |
| Transport | 9 | Play, stop, start of song, record, loop, metronome, pre-roll, locators and panic |
| Selection | 5 | Select all, invert, clear, same pitch and range from clips |
| Navigation | 11 | Pan, page, zoom, fit, follow, return to previous view and jump within project |
| Tools | 10 | Select, range, scissors, erase, mute, draw, cycle tools and snap |
| Arrangement | 5 | Split at cursor or playhead, mute, open and delete clips |
| Piano Roll | 17 | Move, transpose, length, velocity, quantize, grid, humanize, audition and delete |
| Track | 10 | Add piano track, rename, batch rename, duplicate settings, duplication options, mute, solo, arm, monitor and open plug-in editor |
| Mixer | 9 | Fader, pan, switch strips, clear mute or solo and temporary monitoring |
| Automation | 1 | Open the automation panel |
| Workspace | 26 | Palette, shortcuts, preferences, panels, creation tools, theme, connection and resources |
| Agent | 4 | Pin selection, focus draft, confirm stopping a task and open music generation |
| History | 3 | Project history, branches and create checkpoint |

Each command has one category. Scope determines which panel can use it. For example, deleting notes and deleting clips share a key but have separate IDs and targets. The [shared catalog](../../resources/shortcuts.json) defines commands and preset bindings. Opening a panel gives access to its existing controls. A shortcut for opening automation does not assign keys to individual curve points.

### Focus and conflicts

One keypress triggers at most one action. Identify the window and control that own the input, then match bindings within the permitted scopes. Scope is independent of command category.

1. Respect shortcuts owned by the operating system, native plug-in windows, input method composition, text fields and native controls for editing and activation. Spaces, undo, delete, copy and paste stay inside the focused text field.
2. The topmost dialog or menu limits the active scope. Text fields inside it still take priority. Auditioning and Jam take over their keys only when explicitly active. On focus loss, closure or a project switch, cancel pending key sequences and release held notes.
3. The focused panel, such as the arrangement, piano roll, mixer or agent, resolves the command by target type. If the scope owns the key but has no valid target, stop there. Pressing `Delete` with no notes selected must never delete a clip behind the piano roll.
4. Only unclaimed keys permitted to pass through can reach the transport, project and application scopes. Detached windows follow the same rules. The command palette retains the context of the window that opened it.

Within a scope, user overrides take precedence over the active preset and shared defaults. Explicitly unbinding a key blocks fallback. Mutually exclusive contexts can reuse keys. Report overlapping bindings and conflicts between a shortcut and a sequence prefix in settings. Component registration order must never decide the outcome. Show possible completions for two-step sequences and let `Esc` cancel them. Keep `Ctrl+K` immediate.

Settings support lookup by command or by pressing a key. The list shows the matching scope, binding source and conflicts. Open it from the palette for reasons tied to your selection. Support reassignment, clearing, restoring defaults, import and export. The host stores shortcuts in application preferences separately from the project under the [storage rules](../development/STORAGE.md). Validate command IDs, keys and conflicts before import and report invalid entries. Diagnostics must never record typed content.

### Action risks

| Type | Handling |
| --- | --- |
| Navigation | Allow key repeat. Keep view history independent of project undo. |
| Audition | Control only the current audio source and temporary monitoring. Preserve the project and history position. |
| Ordinary edit | Support undo. Commit each atomic edit once and group continuous adjustments into one undo step per gesture. |
| High-impact edit | Show the target when deleting tracks, restoring versions or making similar changes. Disable key repeat and always confirm history jumps. |
| External action | Opening music generation leaves submission to the user. Keep approval, version and billing choices. No shortcuts send or approve requests. |

Shortcuts express intent. Project writes still use typed commands and state validation under the [engineering guidelines](../development/engineering.md), [agent approval rules](agent-harness.md) and [tool contract](../agent/tools.md). Macros follow the same atomic edit and approval rules. Keep keyboard handling out of the audio callback.

## humhum Modern shortcuts

### Project and transport

| Keys | Action |
| --- | --- |
| `Space` | Play or pause the project |
| `Shift+Space` | Listen from one bar before the selection, starting no earlier than the beginning of the song |
| `Home` | Return to the start of the song |
| `R` / `Num *` | Start recording if a track is armed, or stop an active recording |
| `L` / `Num /` | Toggle looping |
| `P` | Set the loop boundaries to the selection |
| `C` | Toggle the metronome |
| `Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` | New, open, save, save as |
| `Ctrl+Z` / `Ctrl+Y` or `Ctrl+Shift+Z` | Undo, redo |
| `Ctrl+,` | Open preferences |
| `Esc` | Cancel the current action or exit the topmost layer |

### Editing and arrangement

| Keys | Action |
| --- | --- |
| `1` / `2` / `3` / `5` / `7` / `8` | Select, range, scissors, erase, mute clip, draw. Show only tools supported by the current editor. |
| `G` / `H` / `J` | Zoom out horizontally, zoom in horizontally, toggle snapping |
| `Ctrl+A` / `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Select all, copy, cut, paste within the current editing scope |
| `Ctrl` / `⌘` and click | Toggle an individual clip, track header or note in a multiple selection |
| `Ctrl+D` | Duplicate selected track headers or a mixer channel. Repeat selected clips or notes to the right |
| `Ctrl+Shift+D` | Choose track contents, placement and copies per track |
| `Ctrl+E` / `0` | Split at the edit cursor, toggle mute on selected clips |
| `F2` / `Shift+F2` | Rename a track, rename tracks in bulk |
| `Delete` | Delete only explicitly selected objects in the focused editor. Auto-loading a clip into the piano roll does not select it in the arrangement |
| `Enter` | Open the selected clip in its editor |
| `M` / `S` | Mute or solo the current track. During temporary monitoring, change only the monitoring state. |
| `Z` | Fit the selection. Press again to restore the previous view. |

### Piano roll

| Keys | Action with notes selected |
| --- | --- |
| `←` / `→`, `↑` / `↓` | Move by one grid step, transpose by one semitone. With no selection, scroll the view. |
| `Shift+↑` / `Shift+↓` | Transpose up or down one octave |
| `Shift+←` / `Shift+→` | Shorten or lengthen notes |
| `Alt+←` / `Alt+→`, `Alt+↑` / `Alt+↓` | Fine-tune position, raise or lower velocity |
| `Q` / `Shift+Q` | Quantize, open quantization settings |
| `Delete` / `Backspace`, `Esc` | Delete selected notes, clear the selection |

General editing shortcuts still apply. Changes to pitch, duration, position and velocity follow the [numeric write rules](../development/NUMERIC.md).

### Search and collaboration

| Keys | Action |
| --- | --- |
| `Ctrl+K`, also `Ctrl+Shift+P` in the default layout | Open the command palette. Search in English or Chinese, by pinyin initials, aliases, terms from other DAWs or assigned keys. Show recent commands and reasons for disabled actions. |
| `Ctrl+P` | Jump within the project. Search for objects by name, use `:32` for a bar, `:32-48` for a range, `@Piano` for a track, `#Chorus` for a section, `>Quantize` for a command, `!` for recent changes and `~` for history and checkpoints. |
| `Ctrl+Shift+K` | Pin the selection as a reference and focus the agent draft. Preserve the existing text, leave the draft unsent and keep automatic attachment preferences unchanged. |

## Duplicating tracks

Right-click a track header to duplicate it or choose **Duplicate track settings (empty)**. A single copy appears below its source. Multiple tracks stay in project order after the last selected track. Options also allow inserting below each original or at the project end, with 1–32 copies per track. Each group reconnects its own buses and sidechains. External bus targets stay unchanged. Undo removes all copies in one step.

Editor preferences control contents, placement, selection and whether to always show options. **Use these defaults** saves contents and the current single or multiple placement. The count always starts at one. Sync native plug-in edits before duplicating. Copies use independent instances and start without solo, record arm, monitoring or frozen caches.

## Customization, macros and verification

In **Preferences → Keyboard shortcuts**, select a preset and search by name, alias or combination. To look up a physical key, choose **Find by key** and press it. Click a binding to replace it, use the plus button to add one, the cross to unbind or the reset arrow to restore defaults. The recorder supports two-step sequences. Finish with **Save and apply**. A command can have up to four bindings. Mutually exclusive panels may reuse a key. Overlapping shortcuts and single keys that block a sequence prefix prevent saving.

Main and detached windows read preferences for this platform and preset. JSON export contains only the overrides and macros for one layout on one platform. Import checks fields, commands, keys, platform and conflicts. After confirmation, it replaces that layout's draft. Save to apply it. An empty array explicitly unbinds a command. Removing the override restores its preset bindings. See [storage](../development/STORAGE.md).

Each profile holds up to 32 macros with 1–16 composable selected-note operations each. For example, create “Bass lift”, add a semitone up and a length increase, then assign an unused shortcut. The editor computes one change from the original selection and commits it once. A no-op creates no edit. Macros cannot send messages, approve requests, run external programs or switch projects. Copied notes and clips stay in the same window, project instance, session and branch.

### Verification

Use the environment in the [contributing guide](../../CONTRIBUTING.md) and run these commands from `apps/desktop`.

- `node --test "src/shortcuts/*.test.ts"` checks collisions, key representation, explicit unbinding, platform isolation, meter changes, precision and macros.
- After `npm run build`, run `node shortcut-smoke.mjs`. Edge tests events for both platforms. With Playwright WebKit installed, `node shortcut-smoke.mjs --webkit` tests Mac events in WebKit.
- On Windows, build the Agent, host and desktop app with the desktop `custom-protocol` feature. Run `node shortcut-desktop-smoke.mjs` and `node context-menu-smoke.mjs`. Temporary instances exercise multi-track duplicate and undo, range references, renaming, import, restart, detached windows and menu hints.
- A physical Mac still needs checks for system menus, input methods, `⌘` and `⌃`, the Fn row, plug-in focus and detached windows. Synthetic events cannot test interception by the operating system.

## Design references

Survey leaders depend on the audience. In the [2026 Sleepfreaks survey](https://sleepfreaks-dtm.com/dtm-materials/daw-ranking-2025/), 36.1% of 2,226 respondents used Cubase as their main DAW. [Production Expert's 2025 survey](https://www.production-expert.com/production-expert-1/2025-daw-survey-the-results) allowed multiple answers and received over 2,500 responses. Pro Tools led in this community, which grew out of a Pro Tools publication. Neither survey measures global installations or paid market share.

We used sequencing as a proxy for hands-on arranging and reanalyzed the [University of Milan dataset, V2](https://dataverse.unimi.it/dataset.xhtml?persistentId=doi%3A10.13130%2FRD_UNIMI%2FYNQHKI). In `2023_daw_survey.json`, a single `UseCases` record had to list Windows or Mac as `OS`, include `Sequencing and Programming` in `Task` and end in 2023 or 2024 (`End`). We counted each respondent once per platform and tallied `PersonalData.DAW`, the [questionnaire's single preferred DAW](https://avanzini.di.unimi.it/downloads/publications/avanzini_smc25.pdf).

| Use case | Respondents | Four most frequent choices |
| --- | --- | --- |
| Windows sequencing and programming | 170 | Live 57, REAPER 31, Cubase 26, FL Studio 19 |
| Mac sequencing and programming | 223 | Live 79, Logic 48, REAPER 28, Pro Tools 25 |
| Both platforms combined, deduplicated | 386 | Live 134, REAPER 58, Logic 48, Cubase 36 |

Seven respondents qualified for both groups. A person's preferred DAW can differ from the DAW in a usage record. The survey did not specifically recruit AI-assisted arrangers. We combine Live editing and Cubase tools by default, support the Logic workflow on Mac and include FL for piano-roll users. REAPER ranked highly in both groups and merits further user research. The actual distribution among humhum users is unknown.

See [VS Code shortcuts and contexts](https://code.visualstudio.com/docs/configure/keybindings), [Studio Pro mapping schemes](https://fenderstudiopromanual.fender.com/en/Content/Fundamentals_Topics/Key_Commands.htm) and the command references for [Cubase editing](https://www.steinberg.help/r/cubase-pro/15.0/en/cubase_nuendo/topics/key_commands/key_commands_edit_category_c.html), [Live](https://www.ableton.com/en/live-manual/12/live-keyboard-shortcuts/), [FL Studio](https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/basics_shortcuts.htm) and [Logic Pro](https://support.apple.com/en-az/guide/logicpro/lgcpe8314fe2/mac).
