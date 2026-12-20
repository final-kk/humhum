# Music knowledge and sound search

[简体中文](music-knowledge.zh-CN.md) · [Documentation](../README.md)

`humhum-knowledge` manages offline knowledge packs, search indexes and local corrections in the application configuration directory. Without a pack, projects still open and play, and sound searches can still match the local scan catalog. Without aliases, descriptions or guidance on arranging, an agent working independently may miss a suitable instrument, effect or preset that is already installed.

We plan to include a Native Instruments (NI) knowledge pack by default in releases. An AI model compiled the descriptions. They may be inaccurate and are for reference only. The current build from source includes neither the pack nor its companion text embedding model. The pack supplies reference material. Local installations and scan results determine which sounds are available. Install plug-ins, sound libraries and any required vendor adapters separately as described in the [sound sources guide](sound-sources.md).

## Using the knowledge base

Open **Preferences → Music knowledge base**. To install or update a pack manually, choose **Import knowledge pack**, select the `.hkb` file and review counts for additions, updates, matching sounds and conflicts. A pack alone supports full-text search.

For semantic search, choose **Import model folder** and select the matching directory containing `model.json`, `model.onnx` and `tokenizer.json`. During installation, the desktop app verifies the model and tokenizer fingerprints and runs an inference self-test. You can install and remove the model and pack independently.

- Filter entries by type, local changes or missing sound links. Select an entry to inspect its source, observed version, vendor identifier, parent instrument and all knowledge fields.
- Edit names, tags, aliases, categories, roles or descriptions. Saving updates the local index immediately. To share edits, choose **Export corrections**. The new file contains only the changed fields for each UUID. Review the text and sources before merging into the source repository.
- Under **Local sounds**, choose **Find on this device** to select a matching instrument, preset or snapshot from the same component. Manual links stay on this computer. You can restore automatic matching.
- Pack updates perform a three-way comparison for each field. If local and upstream edits differ on the same field, choose which to keep for each conflict or in bulk. You can retain locally edited entries removed upstream. Clearing the last local correction deletes a withdrawn entry. Resolve local corrections before uninstalling a modified pack.

## Data ownership and identity

[schema.sql](../../crates/humhum-knowledge/src/schema.sql) creates the database. A pack is a ZIP archive with three fixed files. The host reads only the manifest, JSON Lines text and little-endian float32 vectors. Before importing, it checks package size, entry limits, UUIDs, parent references, model compatibility, content digests and vector validity. The pack contains no executable SQL. A preview ticket binds the manifest digest and the local revision generation. On commit, the host checks the pack again and merges it in a SQLite transaction.

| Table | Contents |
| --- | --- |
| `packs` | Pack name, version, manifest, fingerprint and import time |
| `entries` | Persistent UUID, pack name, type, original text and upstream removal status |
| `embeddings` | Persistent UUID, vector space, model SHA-256 and vector. The first version uses the text space. |
| `overrides` | User edits, corresponding vectors and timestamps. Without the model, the full-text index updates first. Installing the model fills in the missing vectors. |
| `bindings` | Manual links from a local `i_…` identifier to a knowledge UUID |
| `words` | FTS5 titles, aliases, tags and categories, libraries and plug-ins, descriptions and roles |

Knowledge UUIDs, vendor IDs, local installation IDs and local sound IDs are distinct. Sound matching uses the VST3 class ID, entry type and an opaque key supplied by the adapter. Multiple matches require user confirmation. Keeping several historical keys can accommodate library migrations. Plug-in and library versions record the observed environment only. For each scan generation the host caches the local-to-knowledge mapping in immutable entry order. It rebuilds the mapping when that component is rescanned or the knowledge base changes. Search cursors are also bound to the scan and knowledge base generations.

## Queries

- `search_instruments` first filters by local component and category. Only scanned catalog entries can return loadable IDs. Specify the corresponding plug-in to find effect presets. Personal sounds without links still match the original catalog.
- `search_knowledge` searches by question, entry type and musical role. It also accepts an existing sound’s `i_…` ID for an exact reverse lookup. Results include sources. Knowledge UUIDs cannot load sounds. The host exposes separate interfaces for administrative operations.
- Text search uses [SQLite FTS5 BM25](https://www.sqlite.org/fts5.html#the_bm25_function), adds overlapping CJK bigrams, weights fields and selects the top 768 eligible results. Semantic search runs a pinned version of [multilingual-e5-small](https://huggingface.co/intfloat/multilingual-e5-small) on the local CPU. Text vectors are pre-normalized. The search computes cosine similarity within the available scope and keeps up to 128 results subject to relative and absolute thresholds. Weighted reciprocal rank fusion combines both lists. Exact names, categories, instrument families and playing characteristics further refine the ranking.
- If the embedding model is disabled or missing, a notice indicates that full-text search remains available. If the knowledge base is unavailable, sound search reports the cause and uses the original catalog. Within a process, text embedding, singing synthesis and humming recognition share an ONNX environment. Each model has its own session. The control plane loads vectors into memory on demand without a separate vector server.

## Limits of automatic instrument selection

Use the project's sections, harmony, pitch ranges, rhythmic density and vocal placement to identify what each part needs. Look up references with `kind=guide` and `role`, then search for installed sounds and check their descriptions by short ID. Audition candidates with the same phrase at similar loudness and compare them in the actual mix. Verify characteristics such as slow attacks when the description gives no explicit evidence. Reference text cannot initiate actions. A `profile_hint` only suggests an existing performance profile to check.

Embeddings currently cover text. Future audio features from authorized audition clips can use separate vector spaces and model fingerprints. Audio and text should be searched independently and their results fused. Measured ranges, articulations, velocities, latency and control mappings must be tied to verified profiles for specific components and library versions. Instrument changes and arrangement edits still go through the existing tool permissions, typed commands, version checks and commit process.

## Local verification

- `cargo test -p humhum-knowledge` covers imports, three-way merges, deletion, conflicts, restarts, missing models and link isolation.
- `cargo build --release --target x86_64-pc-windows-msvc -p humhum-mcp --example knowledge_replay` builds an isolated verification tool. Follow the README in the knowledge base source repository to run `tools.benchmark`. It copies only the cache, calls agent tools with a temporary configuration and leaves user projects closed.
- For a first installation, you can also build `cargo build --release --target x86_64-pc-windows-msvc -p humhum-knowledge --example initial_import`. Supply absolute paths for `--app-root`, `--pack` and `--model` and pass `--probe "三角钢琴"`. Optionally set `--config-dir` to an isolated configuration directory. The tool runs only when the knowledge directory does not yet exist. After verifying that reopening and search succeed, it moves the staged directory into place in a single operation. For existing data, use the desktop preview to resolve conflicts.
