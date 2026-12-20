# Your first project

[简体中文](first-project.zh-CN.md) · [Docs](../README.md)

1. Launch the desktop from the complete portable folder. Choose English or Simplified Chinese. Changing the display language later leaves your track names and existing messages intact.
2. Create a blank project. Add an instrument track with a native piano and a MIDI clip. Draw a few notes in the piano roll, or import a short MIDI file that you own.
3. Press Play. Check the track and master meters. If you need to work without an output device, use offline export.
4. Save, create a checkpoint and try another phrase. Use history to compare the two versions. Export the mix when you are ready.
5. To move the project, close it and copy its complete directory, including `project.humhum`, media, blobs and history. External plugins and voicebanks must be installed separately.

For a self-contained test, create an empty `portable.flag` beside the executable before first launch. Keep that copy private after use. Application settings and projects then live in adjacent `data/` and `projects/` directories.

To try a small edit with the desktop assistant, follow [Revising a chorus with an agent](arranging-with-an-agent.md). To try the experiment workflow without a model, see the [local example](../architecture/composition-lab.md).

[Storage](../development/STORAGE.md) · [Build and launch](../development/portable.md) · [MCP guide](../../scripts/release/MCP.md)
