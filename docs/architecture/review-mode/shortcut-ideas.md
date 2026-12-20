# Candidate shortcuts for review mode

[简体中文](shortcut-ideas.zh-CN.md) · [Review mode design](README.md)

**Discussion draft.** This table activates or reserves no keys in the current phase. Its proposals are outside the current default layout, DAW presets and acceptance criteria. Every binding still needs discussion and conflict checks.

Shared keys describe possible local behavior only while a future review surface has focus. Normal transport controls and the editor shortcut for attaching a selection keep their existing behavior. Preferences, review progress, the shortlist and formal approval are separate. No candidate shortcut can approve a proposal directly, commit edits or send messages in the background.

## Find and replay changes

| Candidate keys | Action |
| --- | --- |
| `Ctrl+Alt+B` | Open the list of changes in this turn |
| `F8` / `Shift+F8` | Go to the next or previous change |
| `Alt+F8` | Go to the next unreviewed change |
| `Space` | Play or pause the current preview |
| `Shift+Space` | Replay from the previous bar |
| `←` / `→` | Move back or forward one beat |
| `Shift+←` / `Shift+→` | Move back or forward one bar |
| `[` / `]` | Narrow or widen the listening range |
| `L` | Toggle looping for the preview |
| `Esc` | Exit review and restore the previous editing state |

## Mark moments and add comments

| Candidate keys | Action |
| --- | --- |
| `F` / `Shift+F` | Flag a problem to revisit or mark a moment worth keeping |
| `Ctrl+I` | Add a comment at the current musical position |
| `Alt+←` / `Alt+→` | Go to the previous or next comment |
| `Ctrl+Shift+K` | Collect the selected comments and their references in the agent draft for the user to send |

## Compare versions and record preferences

| Candidate keys | Action |
| --- | --- |
| `1` / `2` | Switch to A or B |
| Hold `\` | Listen to the other version until the key is released |
| `B` / `M` | Toggle blind listening or loudness matching |
| `S` / `Shift+S` | Temporarily solo or exclude the affected tracks |
| `D` / `Z` | Show or hide the detailed changes, or focus on the changed range |
| `Y` / `N` / `U` | Prefer the candidate, prefer the original or leave undecided |
| `V` | Mark as reviewed |

## Browse individual suggestions

| Candidate keys | Action while a suggestion has focus |
| --- | --- |
| `Tab` | Press once to locate the suggestion and again to add it to the shortlist |
| `Space` | Audition the current suggestion |
| `Esc` | Skip the current suggestion |
