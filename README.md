<img src="apps/desktop/src/assets/brand/humhum-logo.svg" width="96" alt="humhum logo">

# humhum

[简体中文](README.zh-CN.md) · [Quick start](#quick-start) · [Desktop](#desktop) · [Headless](#headless) · [Composition lab](#composition-lab) · [Documentation](docs/README.md)

**humhum is an open-source, AI-native local DAW and music composition platform** (Desktop app + Headless MCP engine). Work with AI directly on a real multitrack project—MIDI notes, chords, VST3 plug-ins, virtual singers and mixing—and shape each revision until it is a take you want to keep.

- **Give AI the brief.** Describe the music you have in mind and let the agent arrange a full first draft. Listen and tell it what to keep.
- **Write with an agent.** Play a four-bar melody and ask for bass and drums. Move a few accents yourself, then let the agent build on your edits.
- **Or work by hand.** Use the timeline, piano roll and mixer to shape everything from the first note to the final mix.

> **Platforms**　Windows 11 x64 is supported. humhum is designed for multiple platforms, with macOS support planned.

| Arrange · Traditional DAW | Split · Copilot | Assistant · Chat only |
| :--- | :--- | :--- |
| [![Multitrack timeline and piano roll in Arrange](docs/assets/studio-arrange-en.png)](docs/assets/studio-arrange-en.png) | [![The editor and the assistant side by side in Split](docs/assets/studio-en.png)](docs/assets/studio-en.png) | [![Project conversations and a clip reference in Assistant](docs/assets/studio-assistant-en.png)](docs/assets/studio-assistant-en.png) |
| **Edit by hand.** Write notes, record parts and mix tracks on the timeline. | **Work together.** Select a phrase, discuss it with the agent and edit it together. | **Delegate the arrangement.** Set goals and limits in chat. The agent works within your permissions. |

## Quick start

humhum works in two ways: launch the desktop DAW interface directly, or start the engine from the command line and expose it over MCP. Both options use the same Windows portable build—download and extract the prebuilt portable `.zip` from **Releases**, or [build a portable copy from source](#build-a-portable-copy). Keep the folder together and choose how you want to start.

**Work in the editor · [Desktop](#desktop)**

1. Run `humhum-desktop.exe` and create a blank project. Import MIDI or pick any instrument under **Track → Built-in synth**, add a MIDI clip, draw a few notes and press Play. [Editing by hand](docs/guides/first-project.md) needs no model account.
2. To write with an agent, [set up primary reasoning](docs/guides/agent-models.md). Switch to **Split**, reference a clip with `@` and select **Review proposals**. An external provider receives your messages, project references and tool results. For example, ask the agent: "Keep every note I played. Add a bass track, leave space under the melody and answer it at the end of the phrase."

**Work through an external agent · [Headless](#headless)**

1. Open PowerShell in the portable folder, run `.\humhum-daemon.exe --headless` and leave the terminal open. Skip this step if Desktop is already running from the same folder.
2. Open the portable folder with **Codex, Claude Code, Antigravity, DeepSeek Harness** or any other MCP-capable client. Ask it to read [AGENTS.md](AGENTS.md) and [connect to humhum](#headless). You can then arrange music directly in that client—for example, tell Codex: "Create a project and write four bars on the built-in electric piano. Save the project, export a WAV and tell me where to find it."

## Two ways to use humhum

### Desktop

Inspired by today's coding agents, humhum brings side-by-side collaboration and a chat-only view to a traditional DAW. Switch between **Arrange**, **Split** and **Assistant** in the top right without leaving your project (see the screenshots at the top; click any image to enlarge it).

### Headless

No desktop window or audio device is required — humhum's Headless mode provides the full DAW engine. An external agent can inspect and edit projects, arrange parts, adjust plug-in parameters, render offline and export a mix and stems. The client manages the model, context and approvals.

![Codex, Claude Code, Antigravity and DeepSeek Harness connect through MCP to humhum-mcp. The local humhum-daemon handles project state, audio, plug-ins and vocals.](docs/assets/headless.svg)

Open PowerShell in the portable folder and run one command. If Desktop is already running from this copy, skip this step and connect to its engine.

```powershell
.\humhum-daemon.exe --headless
```

We ship [MCP.md](scripts/release/MCP.md) alongside the executables with configuration and arranging examples. If your agent can edit its local configuration, give it the path to that file and ask it to set up the connection.

> Read MCP.md in this folder. Configure the adjacent humhum-mcp.exe as a stdio server for this client in Script mode. Once connected, call get_workspace and report the active project. Leave the project unchanged.

You can also [configure a client by hand and export a WAV](docs/guides/headless-mcp.md). Clients connected to the same engine share the active project and branch.

<details>
<summary><strong>Compare Desktop and Headless capabilities</strong></summary>

| Task | Desktop | Headless + MCP |
| --- | --- | --- |
| Project | You and the assistant share the timeline, branches and history. | Edit tracks, clips and notes. Work with branches and checkpoints. |
| Audio | Monitor, record, render offline and export a mix and stems. | The command above starts an offline engine for rendering, measurement and export. |
| Sounds | Browse sounds, open plug-in editors and edit notes and lyrics. | Search sounds, control exposed parameters and submit vocal scores using locally installed resources. |
| Approvals | Built-in conversations, project references, proposal review and optional audio models. | Your client controls its own models and approvals. Desktop chat and review settings do not govern external calls. |
| Listening | Send selected excerpts to the main model or a separate listening model on demand. | Measurements are available by default. Audio requires explicit permission and an audio-capable client. |
| Experiments | Design trials, run comparisons and listen blind. | Work in projects using experimental ways of organizing music. Trial design and blind listening use the desktop interface. |

In Tools, add `--allow-project-audio` to the gateway arguments to return up to eight seconds of project audio on request. Vocal audio has a separate `--allow-vocal-audio` flag.

</details>

## Prompts to try

**Write from scratch**

> Write 16 bars for built-in electric piano, bass and drums. Give me a motif I can hum in the first two bars. Bring it back in bar 9, this time letting the bass take the last two notes.

**Revise a chorus together**

> Keep the melody exactly as I played it. Give the keys and bass a more syncopated rhythm in the second chorus. Leave the chords and drums alone.

**Export from the command line**

> Confirm the active project and branch first. Leave the arrangement untouched. Render the last section offline, check for silence or clipping, then export the full mix and stems. List the files you created.

## How the agent works

Suppose you ask for a little more drive in the chorus. The agent can locate the section, read the notes around it and find where the bass and kick land together. It can move just a few accents and render the same passage for comparison. If the result feels rushed, point to the beat you want back. [Revise a chorus with an agent](docs/guides/arranging-with-an-agent.md) walks through two rounds of edits.

| Execution mode | How it works | Example |
| --- | --- | --- |
| **Script (default)** | Express a pattern in TypeScript and preview a group of related edits. | Anticipate the last bass note every other bar, skipping sustained notes that lead into the next phrase. |
| Tools | Inspect specific parts of the project and submit individual or batched edits. | Bring one bass note in early in the second chorus. Keep its velocity and duration. |

The host validates edits in both modes. The desktop assistant can switch between complete steps within a conversation. The default MCP configuration passes `--mode script`. Use `--mode tools` for individual tools. See [execution and review](docs/architecture/agent-harness.md) and the [script API](docs/agent/script.md).

## Five ways to organize music

You played a bass note a little early and liked the push. Now the harmony changes. **How can the project carry that detail into the next revision?** We're exploring five approaches.

| Approach | What the project keeps | How to keep the push |
| --- | --- | --- |
| Score | Notes from this performance | Edit the pitch alone. Keep onset and velocity. |
| Linked | Relationships to chords, sections or phrases | Bind only this note's pitch to the chord bass. Keep timing independent. |
| Procedural | A generator, inputs, parameters and seed | Encode the early onset in a rule. Check manual edits before running it again. |
| Layered | A base performance and named layers of edits | Store the timing offset in a layer and audition it over a new base. |
| Merge | A common base, manual edits and a proposed take | Check the conflicting fields. Preview keeping manual edits or taking the proposal. |

Ordinary projects can work directly with notes. To experiment, pick one approach per project. Each works with both Tools and Script. Switching approaches on desktop creates a separate project from the current performance and preserves the original and its history.

## How models contribute

The desktop assistant needs only a primary reasoning model to start arranging. Assign other roles as needed. A model that meets the requirements for several roles can serve in each.

**Supported protocols and models**

- **Text & reasoning**: **OpenAI Compatible**, **OpenAI Responses**, **Anthropic Messages** and **Google Gemini API**, plus **OpenAI (ChatGPT) subscription auth**.
- **Native listening (audio input)**: currently supported only on **GPT-6.3 Astra** and the **Google Gemini 4 family** (Neon / Carbon / Hydrogen / Helium)—referring to true musical listening, beyond standard speech-to-text (ASR). Note that **OpenAI subscription auth does not support audio input** (even with GPT-6.3 Astra), while the **OpenAI API** has no such restriction.
- **Audio evaluation (Decisions)**: currently supported only on **Google Decision 2** (`gemini-decision-2`).
- **Music generation (text-to-audio)**: supports the **Google Lyria family** (e.g. `lyria-4`, `lyria-3.5`).

| Role | What it does |
| --- | --- |
| Primary reasoning · LLM | Choose a model with streaming and tool calling on a supported connection. Even without audio input, it can arrange parts using notes and local measurements. |
| Listening · Native audio input | **Prefer the main model for listening** is on by default. When supported, `listen` includes the selected audio in the main model’s next request. If this option is off or unavailable, assign a **Listening** model. |
| Audio evaluation · Decisions | `judge_audio` returns choices and probabilities for specific questions such as “Which take cuts off the last note?” |
| Music generation | `generate_music_clip` returns a card with playable audio. Listen and insert it into the timeline if you want to keep it. |

**Recommended setup**

- For the best overall balance, use an **OpenAI subscription (GPT-6.3 Astra for primary reasoning) + Google AI Studio API (Gemini 4 for listening and Decision 2 for audio evaluation)**. Google One Pro and higher plans include monthly API credits that help cover listening and evaluation usage; OpenAI subscriptions also include API credits, so you can alternatively use `gpt-6.3-astra` directly over the API as your primary model.
- Other third-party models have not been widely tested. We tried `deepseek-flash` as the primary reasoning model and found its arranging results underwhelming; we plan to build a dedicated benchmark for broader evaluation.

[Model setup and audio sharing](docs/guides/agent-models.md) also covers local measurements, reference audio and speech synthesis.

## Instruments, vocals and the music knowledge base

### VST3 and adapters

In **Preferences → VST3 plug-ins & instruments**, enable **Scan instruments and presets inside plug-ins**, then select **Save and rescan**. Use **Track → External VST3** for instruments and the mixer's effects rack for effects.

Some vendors use proprietary formats for libraries and snapshots. Place the complete adapter folder under `adapter/` beside the executables and rescan. To develop an adapter, start with the [example](docs/guides/adapter-development.md) and the [adapter protocol](docs/protocols/vst3-adapter.md).

### DiffSinger

humhum currently uses DiffSinger ONNX to turn notes and lyrics into singing locally. Install a compatible voicebank and vocoder separately. Add the folder in **Preferences → Virtual singers (DiffSinger)**, refresh the voicebanks and choose **Track → Virtual singer**. **This is an interim solution. We plan to support other vocal generation methods alongside it.**

### Music knowledge base

Scanning lists local plug-ins and sounds. A knowledge pack adds aliases, descriptions and arranging guidance. **Without a pack, an agent arranging on its own may miss suitable instruments or effects already on your machine.** A request for “a soft pad that leaves room for the vocal” might miss a preset named only by number. You can still search by name, specify a sound and audition it.

We plan to include a Native Instruments (NI) knowledge pack by default in releases. **The model-generated descriptions may be inaccurate. Use them for reference only.** The current source build omits the pack, embedding model and vendor adapters. Import a `.hkb` pack under **Preferences → Music knowledge base** and add the matching embedding model for semantic search.

[Set up instruments, effects and singers](docs/guides/sound-sources.md) · [Link sounds and correct entries](docs/guides/music-knowledge.md)

## Composition lab

**What does AI pick up on in a piece of music?** If you're curious about which clues help an agent understand what matters to you, try the composition lab.

An agent can change chords and rhythms, render a take and revise it. A new bass accent can make a motif hard to recognize even if the melody is untouched. Would an explicit link between the notes and the harmony help the agent preserve the feel?

**The lab is for controlled comparisons only.** For everyday writing, open an ordinary project. Start each trial with the same passage and vary one condition, such as the model, execution mode, musical organization or use of past preferences. Each run has its own project, session and record of edits. Listen to the renders blind. These comparisons show how the agent behaves under different conditions. Its internal reasoning about music remains an open question.

- **Try the workflow.** Create an experiment from the welcome screen. Choose **Load local example · No model needed**, then **Create 2 experiment projects** and **Start group**. A fixed script changes one note's velocity, then the lab verifies and renders the result.
- **Try a musical question.** Select **New experiment group**, name the group and choose the built-in `H04` scenario (chord swap with timing preservation). Use the same reasoning model for the default Score and Linked runs. After the agent changes D minor in bar 3 to E augmented, check that the second bass note still starts 0.04 beats early at velocity 63. Listen blind for the take with more drive.

Record three answers separately. Did the edit meet the request? How long did it take to hear a first pass? Would the author keep it? Which approach works best for a given passage remains an open question.

[Design an experiment](docs/architecture/composition-lab.md) · [How to evaluate a revision](docs/research/arrangement-evaluation.md)

<details>
<summary><strong>Which papers and other sources inspired the lab?</strong></summary>

These papers and preprints helped us choose what to compare. The questions below are our own adaptations for humhum. We have not reproduced the original experiments or scores.

| Papers | What we wanted to find out |
| --- | --- |
| Lu et al., [LLM-Guided Iterative Symbolic Music Creation in a Web DAW](https://arxiv.org/abs/2611.29225) | After revising a section, can the agent still edit the right note after an invalid request, an undo or a redo? |
| Liao et al., [Vibe Composing for Music Creation](https://arxiv.org/abs/2607.24873) | Can the accompaniment change style while the melody and form stay intact? |
| [Structured Interactive Music Scores](https://arxiv.org/abs/1508.05559) | After an extra bar is inserted, should a fill stay at its original beat or move with the chorus? |
| [Using Music Features for Managing Revisions and Variants in Music Notation Software](https://www.tenor-conference.org/proceedings/2021/02_Grunbacher_tenor21.pdf) | Can we match notes across versions after splitting a note or reordering voices? |
| [Bidirectional Evaluation with Direct Manipulation](https://arxiv.org/abs/1809.04209) | Does moving a generated note mean changing this occurrence or the rule behind it? Preview both interpretations. |
| [Evaluating Music Context Preservation](https://arxiv.org/abs/2512.14629) · [SMEBench](https://arxiv.org/abs/2610.36715) | Check the requested change and preservation of unrelated material separately, using MIDI and matching audio renders. |
| [AI Song Contest](https://arxiv.org/abs/2010.05388) ([research notes](https://magenta.tensorflow.org/aisongcontest)) · [Cococo](https://ceur-ws.org/Vol-2848/HAI-GEN-Paper-1.pdf) · [Supporting Creative Ownership through Deep Learning-Based Music Variation](https://papers.nips.cc/paper_files/paper/2025/hash/5e32b6c0640fc56f6d689a1ba155767e-Abstract-Creative_AI_Track.html) | Alongside blind listening, ask the creator about control, effort and whether the result still feels like their own work. |

**A conference talk also shaped Merge.** Romy Dugue and Cecill Etheredge discussed [preserving user edits (slides from page 88)](https://audiodeveloperconference.b-cdn.net/wp-content/uploads/2025/07/Beyond-the-DAW-Romy-Dugue-and-Cecill-Etheredge-ADC2025-Slides.pdf#page=88) at [ADC 2025](https://conference.audio.dev/?p=29559). We asked what happens when you play a note more softly and a new arrangement changes its pitch. Can both edits survive? If both edits change pitch, can you audition the alternatives before choosing?

</details>

## Build a portable copy

Use Windows 11 x64, Visual Studio 2022 with Desktop development with C++ and the Windows SDK, CMake 3.24+, Git, PowerShell 7, stable Rust (MSVC), Node.js 26 with npm and WebView2. Install the Rust target and run the following from the repository root.

```powershell
rustup target add x86_64-pc-windows-msvc
pwsh -File scripts/publish-local.ps1 -SkipAsioSelfTest
```

The first build downloads dependencies including JUCE, MinHook, the ASIO SDK and ONNX Runtime. The script prints a new `local-release/<timestamp>/humhum-portable/` folder. Keep the folder together and run `humhum-desktop.exe`. The switch skips the ASIO device self-test. It still builds the ASIO worker.

## Development

[Architecture and source map](docs/architecture/overview.md) · [Portable package](docs/development/portable.md) · [Build and test](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [Security](SECURITY.md)

## Licensing

humhum’s original code and documentation are available under **`MIT OR Apache-2.0`**. You may choose either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE). Unless marked otherwise, this covers the Rust engine, MCP, Tauri host, [React frontend](apps/desktop/src/), [TypeScript agent](apps/desktop/agent/), protocols, scripts and examples.

Two standalone processes have their own licenses. The [JUCE plug-in host](workers/vst3-juce-worker/LICENSE) uses [AGPLv3](workers/vst3-juce-worker/LICENSE-AGPL) and the [ASIO worker](workers/asio-io-worker/main.cpp) uses [GPL-3.0-only](workers/asio-io-worker/LICENSE-GPL). Third-party dependencies, models, sounds and brand assets have separate rights. Review the [third-party notices](THIRD_PARTY_NOTICES.md) before redistribution.

**Contributors** retain copyright and license their work under the terms of the component they change. Original contributions to the dual-licensed parts must offer both licenses so recipients can choose either. See the [contributor statement](CONTRIBUTING.md#contributor-statement).
