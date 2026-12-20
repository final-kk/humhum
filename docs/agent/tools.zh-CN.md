# humhum 协同助手

[English](tools.md) · [文档索引](../README.zh-CN.md) · [首页](../../README.zh-CN.md) · [脚本接口](script.zh-CN.md)

桌面通过 Tauri 启动 TypeScript Agent。Agent 通过私有 JSON Lines 管道向宿主请求工程快照和工具，宿主通过有类型的 daemon 接口执行操作。消息、工程引用与工具结果会发送给用户选择的模型。

[聊天试听](#聊天试听与工程交接) · [配置模型](#接入与用途) · [听辨方式](#听辨方式) · [工具目录](#工具目录与边界) · [批量编辑](#单步与批量编辑) · [调用迁移](#工具迁移与回执) · [版本与检查点](#工程版本图与检查点) · [参考资料](#参考资料)

## 编曲与实验

新建工程默认进入编曲。可勾选实验性音乐组织方式。在「工程设置 → 音乐组织」更换路线时，先固化当前演奏，再创建并打开独立新工程。原工程及历史保留。

从欢迎页新建实验项目，或通过命令中心从当前工程创建实验项目。简化设计默认比较两条路线。需要其他组合、重复试验、人工修改或模型交接时展开多阶段设计。无需模型即可用本机示例验证。在工程列表选择结果，对照、盲听、写研究笔记或创建后续实验。详见[编曲与实验工作空间](../architecture/composition-lab.zh-CN.md)。

助手工具栏可以直接管理创作记忆和查看当前会话用量。应用 Agent 设置可管理用户记忆和跨工程用量，无需打开实验项目。

- **Script（默认）** 使用 [TypeScript](script.zh-CN.md) 操作当前工程，**Tools** 通过工具参数表达意图。可在会话中切换。两种入口共享审核、回执、恢复记录与历史。可单独选择模型。
- **Score、Linked、Procedural、Layered、Merge** 分别表达直接乐谱、显式关联、生成程序、人工编辑层、三方合并。`inspect_composition` 查询，`edit_composition` 执行当前路线支持的操作。`run_generator` 由桌面 Agent 在 Procedural 工程提供。生成程序不会因打开工程或播放自动执行。普通 MIDI 编辑仍可用。`bake` 解除该片段的组织关系并保留当前结果。
- **Off** 不注入历史创作偏好。**Context** 按范围加载文字。**Active** 还会对当前版本的响度匹配候选反馈提示预览或复核。评价不是授权。只想保留一次决定可以写带到期时间的文字。锁定单独操作。删除记忆不删除已有聊天、操作历史或用户明确写在其它位置的同一句话。
- **用量** 展示实际调用和估算。模型设置中选择币种与费率或明确引用同模型计费来源。未配价格按零估算，未知用量单独标记。估算不代表账单。日常创作不设任务预算。上下文容量、请求超时和实验夹具的终止条件分别记录。

见[实验工作空间](../architecture/composition-lab.zh-CN.md)。实验结果按路线独立跟踪。先检查请求是否明确，再比较工程断言、运行过程、模型说明和作者反馈。

## 聊天试听与工程交接

工具和脚本遵循[工程数值写入规则](../development/NUMERIC.zh-CN.md)。手工速度保留三位小数，拍位和时长保留九位。多余位向零截断。只改音符时省略速度字段。`set_global_context.bpm` 会把整张速度表替换为单一速度，变速工程请使用完整的 `tempo_map`。可在预览的 `normalized_steps` 和提交步骤的 `normalization` 中查看修正。

1. 请助手给同一段旋律写几个版本。在回复里点原版或任一版本即可循环试听。播放中切换会从同一位置接着听，音量自动匹配。想隐藏版本名时，在「更多试听选项」中选择「打乱顺序盲听」。无需投票。
2. 想在 B 上继续改，先听 B，再点「提修改意见…」。在卡片里写下想保留和调整的地方，例如“保留 B 的上扬，句尾参考 A，最后一个音短一点”。这时切到 A 对照，修改对象仍是 B。点「标记当前播放位置」会在光标处插入正在听的版本和时间，可以加多处、点击回听或逐个删除。
3. 点「发给助手」或按 Enter 发送，Shift+Enter 换行。意见和试听引用一起出现在对话里，点引用或时间标记可以回听。新一组以上轮选中的 B 为对照，可以继续提意见。主输入框里的草稿和附件会保留。若助手还在回复，意见会等这一轮结束后再发送，等待期间可以取消。
4. 满意后点「采用这版」。多轮累计的音符改动一次写入，可以一次撤销。临时歌手、音量与静音设置只用于试听。只调整音色或混音的版本仅供试听。采用时会保留无关的编辑。原音符有冲突或重新打开工程后，请先用当前工程重新试听。若原片段或音符已删除，仍可回听旧音频，请重新选择目标乐句。
5. 在「工程与文件」选择「导出工程交接包」或附干轨的版本。按包内 README.md 和 manifest.json 对照同一起点的参考混音、分轨、MIDI、DAWproject、音源依赖与转换限制。替换插件或重建路由后请对照参考混音复核。

采用版本、提交对这组试听的回答或进入下一轮对话后，原聊天卡片只供回听。仍可切换版本和盲听。要继续调整，请在聊天框里说明想改哪一版、怎么改。

右键单击钢琴卷帘中选中的音符或编曲区的音符片段，选择「试听变奏」手动生成版本或回听最近一次试听。通过「助手编辑保护」限制可改的音符和属性，或锁定要保留的内容。在编曲区空白处右键也能解除保护。保护按分支保存。

在 Tools 中使用 `create_note_candidates`，在 Script 中使用 `studio.createNoteCandidates`。区间使用工程拍。按起点、音高和 ID 排序后，为每个选中音符提供一个音高。整组从同一提交生成，宿主自动加入原版。若各旋律版本的临时混音一致，对照原版也使用相同的试听混音。卡片自动出现在对话中，无需另发提问。继续修改时，用 `read_note_candidates` 或 `studio.readNoteCandidates` 查询完整组号或当前分支内唯一的前 8 位。历史方案不能代替编辑前对当前音符的读取。

从卡片发出的意见只允许生成试听。宿主在 `audition.target` 中给出修改对象，按 `marks` 的顺序把文字里的 `[mark 1]` 等标记对应到各版音频、试听秒数和工程拍位。继续使用同一轨道、片段和 `selection_range`。宿主自动绑定 `parent`，在内存中应用上一版的音符改动，再生成新版本。填写 `pitches` 时按所选版本的 `pitch_order` 排列，列表未完整提供时先查询整组。新组的第 0 项用于回听上一版。通过普通对话指定已有版本时，可显式传入 `parent: {candidate_id, index}`，使用完整组号，索引从 0 开始。试听过程不会创建或切换工程分支。

### 两种模式共用的执行约定

- 首次修改已有音符前读取目标。只改几个字段用 `patch_notes`，整段替换需要同一工程实例、分支、版本和完整读取。遇到其他人改了同一字段，先重读再规划。预览会列出实际影响，审批后版本变动要重新检查。
- 需要一次提交的一组编辑用 `apply_project_edits`。跨重试用相同 `operation_id` 和内容查原回执。返回 `replayed` 时看当前版本和原提交的区别。结果待核对时先查历史和目标，不能换键重投。已完成的建轨或加载要复用。
- `ask_user` 每组 1 至 12 题，每题最多 4 个选项，支持自填和跳过。可附选区或回执。用 `candidate_id` 关联音符变奏组，或用 `audio_id` 关联本会话 `render_and_analyze` 的渲染音频。提问和试听保留在对话中的原位置。提交后待答表单收起，回答按提交顺序显示在右侧。助手会在当前任务中继续处理。需要补充时，可直接在聊天框发消息。
- 助手提问后会停下来等你。提案审批和会话授权都没有倒计时，试听、切换版本或输入文字都不会结束等待。逐题回答或点「跳过」，然后提交，也可以直接跳过整组。只有完全授权有 60 秒倒计时。点击当前聊天区或输入文字即可停止计时，之后可以慢慢试听。若一直没有互动，到期后助手收到未响应通知（`unanswered`）再继续。回答、跳过和未响应都不授予额外权限。
- 超长返回用 `read_tool_result` 续读。脚本用 `studio.page({receiptId, view:"printed"})`，其他视图为 `issues`、`failures`、`windows`、`text`。按 nextCursor 续页。用 `studio.result({receiptId,outcome:true})` 读取失败详情。修改脚本库的顶层符号或行区间需提供 expectedVersion，行号从 1 开始，含末行。
- 循环听辨前核对时间单位。乐谱和渲染使用工程拍，录音切片使用秒，音素偏移使用毫秒，两种模式的 MIDI 音符力度使用整数 1 至 127，底层音符使用归一化值。比较组要在同一请求完整发送。独立窗口失败时查看已完成观察和缺口，保留同一版本、问题和窗口以便恢复。无提示听写用 transcription。候选听过不等于当前混音已验证。
- 预检歌声用 `compile_vocal_phrase` 或 `vocal.compile`。用 `words(文字, 第几次)` 区分重复歌词。效果链按目的使用 appendFx、replaceFx、updateFx、removeFx、clearFx。
- 正常创作统计用量，不按任务总步数、时间或金额停止。点击「本步后暂停」等待在途操作完成，再按回执继续。受控实验可独立规定步数和时长。
- 从已结束的一轮点「从本轮另开对话」。沿用当前工程不会移动 HEAD。明确选择创建分支才会从当时提交切换。新对话需要重读工程和重新审批。

## 接入与用途

在「偏好设置中心 → 应用设置 → Agent 设置与模型配置」中，「Agent 设置」管理选区自动同步和提示词脚本。「模型接入」分别保存接入信息和默认模型。

1. 点击「添加接入」，输入名称，选择 AI SDK 类型和接入方式。同一类型可添加多个账号。点击「复制」会带上模型、排序和规格，密钥及订阅授权需单独配置。
2. 点击「同步模型目录」，在「配置启用模型」中搜索、勾选并应用选择。自定义地址也支持手动输入模型 ID。同步只更新目录。停用已保存的模型会保留其规格，重新启用后恢复。
3. 点击已启用模型的整行可调整推理强度、输入预算、顺序或测试请求。进入「模型规格」可先选来源接入，再选兼容模型复制参数。内置的 [模型规格](../../apps/desktop/agent/models.json) 带来源和核实日期，可独立导入导出。未知模型请核对上下文和调用能力。
4. 「保存接入」后返回列表。在「默认配置」中为各用途依次选择接入和模型，点击「保存默认配置」。只显示兼容的已启用模型。删除接入或修改能力会在确认后清除受影响的分配。主模型支持原生听辨且开启相应选项时，可不分配独立听辨模型。聊天输入区可以按会话覆盖主推理模型和推理强度。

| AI SDK 类型 | 官方接入 | 请求协议 |
|---|---|---|
| openai-response | OpenAI API、ChatGPT 订阅 | Responses，OpenAI API 还可配置 Speech |
| openai-compatible | 自定义地址 | OpenAI 兼容的 Chat Completions |
| anthropic | Anthropic API | [Messages](https://ai-sdk.dev/providers/ai-sdk-providers/anthropic) |
| google | Google AI Studio | Gemini、Gemini TTS、Gemini Decisions 和 Lyria |
| deepseek | DeepSeek API | [DeepSeek Chat](https://ai-sdk.dev/providers/ai-sdk-providers/deepseek) |

官方地址固定。五种 SDK 均可配置自定义 HTTPS 或本机回环 HTTP 地址，并选择是否需要密钥。订阅仅支持官方地址。授权和注销立即生效。使用草稿测试会实际调用所选来源，可能产生费用，需要用户确认。保存本身不发起计费测试。

| 用途 | 要求 |
|---|---|
| 主推理 | 支持工具调用和流式文本的 Responses、Chat Completions、Gemini、Anthropic Messages 或 DeepSeek Chat |
| 听辨 | Gemini 音频输入或 [OpenAI Responses 的 `input_audio`](https://developers.openai.com/api/docs/guides/audio-understanding) |
| 语音合成 | Gemini TTS 或 OpenAI Speech |
| 音乐生成 | Lyria Interactions |
| 音频判断 | Gemini Decisions |

ChatGPT 订阅通过系统浏览器、PKCE、回环回调和 OIDC 验签完成授权，要求 `chatgpt.tokens.use.direct`。账号目录只展示可见模型。按 [SIWC 的限制](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations)，订阅只开放主推理。授权并配置模型后即可对话。「测试主推理」可用于排查工具调用和结果回传问题，清除测试记录后仍可直接使用。请求强制流式且不在服务端保存。切换订阅账号时新建接入，按接入独立刷新和注销。

聊天区初始使用模型设置中的推理强度。点击右上角的重置图标可退出持续模式，将当前对话的推理强度恢复为「默认」，请求时省略推理强度参数。滑轨只显示映射到字符串或 Gemini 数值预算（包括 0）的档位，「默认」不占刻度。只有一档时显示按钮，没有可调档位时隐藏滑轨。参考 [GPT-6.3 Astra](https://developers.openai.com/api/docs/models/gpt-6.3-astra) 与 [Google Thinking](https://aistudio.google.com/docs/thinking)。输出预留独立于推理强度。

聊天区的 ∞ 单独开启[持续模式](https://developers.openai.com/api/docs/guides/persistent-reasoning)，只作用于本轮主推理，可能增加用量和费用。当前只对内置目录中明确标记的 OpenAI API GPT-6.3 Astra 开放。开启时省略固定推理档位，使用托管 `clock` 和 `24h` 截止时间，工具调用续轮保留原截止时间。下一轮恢复原档位。该功能需要应用持续在线，关闭应用不会转为后台任务。[第三方 ChatGPT 订阅接入](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations)尚未确认支持所需的托管工具，因此不显示该开关。

## 配置、权限和会话

接入、用途和凭据统一位于 `<应用数据>/agent/`。API Key 明文写入限制当前用户访问的 `credentials.json`。常规界面读取脱敏状态。密钥绑定接入 ID、来源、协议和地址，改变端点需重新填入。模型请求禁用重定向。模型网络支持系统、直连、HTTP 和 SOCKS5 代理。系统模式读取代理环境变量，Windows 无环境代理时读取系统手动代理及绕过列表。需要 PAC 的网络请显式配置代理。

配置导出可选择加入明文 API Key 和脚本，默认不含二者。导入前预览变更，确认后整体替换，脚本保持禁用。OAuth 会话不随包导出。验收时使用 `--config-dir` 或 `HUMHUM_CONFIG_DIR` 隔离应用数据，并显式指定工程目标。完整规则见 [存储说明](../development/STORAGE.zh-CN.md)。

当前工程的 `agent/sessions/` 保存会话，`agent/attachments/`、`agent/audio/`、`agent/tool-results/` 保存附件、生成音频和回执证据。工程分支共享会话，复制工程或切换工程按实例隔离。自动审批授权只在本次运行中生效。另存可以不带会话，已插入工程的音频继续引用正式媒体。聊天输入框可以选择、粘贴或拖入参考资料。已发送的附件可在同一会话跨轮读取，在输入框的「会话资料」中固定或解除固定。

### 可选的生成与判断工具

在模型接入中启用相应模型，再到默认配置分别指定「音乐生成」和「音频判断」。选择「无」并保存后，相应工具会从下一次主模型请求的工具列表、脚本方法和查询结果中消失。运行中可以配置、删除或更换接入。已经发出的主模型请求及其整批工具调用继续使用发出时的配置，重试主模型请求时重新读取。既有对话回执和本地音频继续可用。模型测试会发起外部请求，可能计费。

`synthesize_speech` 使用独立 TTS 模型。`generate_music_clip` 使用音乐生成绑定，返回试听卡，Agent 无权直接插入。文字生成只需要 `prompt`。模型规格决定是否能提供一个参考音频、请求 WAV、保存服务端版本和接续。示例中的 ID 使用当前工程或回执提供的值。

```json
{"prompt":"保留三拍律动，改用钢片琴和大提琴","music":{"reference_id":"@c2","instrumental":true,"wav":true}}
```

- 参考 ID 可以是项目音乐资产或音频片段。片段会离线渲染当前剪辑并存为独立参考资产，不包含轨道及母带效果。桌面从本机选的 WAV / MP3 先复制到工程，本机原文件不会被移动或改写。移除参考仅取消本次选用。器乐限定需用户确认，不支持带唱、哼唱、说话的参考。参考无法保证原旋律全程不变。
- 默认 `store:false`。获得明确许可才可启用 `music.store:true`，保存交互便于接续。后续用 `{"prompt":"保留开头，重写尾声","music":{"continue_from":"@a3","store":true}}`。传原始素材或片段 ID，由宿主读取对应的接续 ID。接续和上传参考互斥。原接入、模型和协议须匹配。每次接续返回一首完整新曲并单独计费。可从旧版本分别生成多个版本。过期、拒绝或结果未知时不自动重发。
- 时间轴右键可以按当前片段参考生成、查看原生成信息或接续云端原始版本。移动、切分、变速和淡化不影响原始版本。替换源文件会清除其生成关联。桌面可以先试听、在光标插入或替换来源片段。替换保留片段 ID、原轨位置、名称和静音，以新音频全长重置剪辑效果。通过 daemon 一次提交，可撤销。工程版本变化会阻止自动插入，候选仍保存在原工程中。

`judge_audio` 使用独立的 Decisions 接入。可以按 [Decisions 请求结构](https://aistudio.google.com/docs/decisions-api#request) 提交文本、单一内容或任意顺序的内容数组和多道问题。可省略 `model`，填写时必须匹配绑定。音频用 `sample` 引用与听辨工具相同的 ID 和时间窗。图片、视频、PDF 使用本会话附件 `source_id`。宿主校验授权及素材，模型参数不收路径、外部 URL、原始字节或密钥。

```json
{
  "input":[{"type":"text","text":"A"},{"type":"audio","sample":{"id":"@c1","bars":[1,2]}},{"type":"text","text":"B"},{"type":"audio","sample":{"id":"@a2","start_seconds":0,"end_seconds":4}}],
  "questions":{
    "same_motif":{"type":"noul","instructions":"两段的开头动机是否一致？"},
    "tail":{"type":"choice","instructions":"哪段的尾音有明显截断？","criteria":{"A":"仅 A","B":"仅 B","other":"均有或均无"}},
    "space":{"type":"score","instructions":"B 的混响有多明显？","criteria":["干声","略有空间感","明显长混响"]}
  }
}
```

问题键、选项说明和评分档位由主模型构造。返回原始 `answers`、概率和用量。对短窗旋律、明显混响与截尾较有帮助。复杂配器、和声、整曲定位和审美排序不可靠，必要时自行交换 A/B 复核。需解释时用 `listen`，需定量测量时用 `compare_audio`。不会自动选优、改工程或串联调用生成模型。

## 提示词与消息组织

系统提示词依次包含角色描述、编曲操作指引和宿主规则。编辑以已绑定的实体和精确拍范围为准。分析应引用工具证据，写入前先生成预览并遵循授权，结束以实际回执为准。Markdown 是默认回复格式。音频图表通过有类型的工具生成，在界面上绘制为 SVG。

长任务按乐句、段落或轨道分成小批次，核对每批结果后继续。Agent run 没有固定工具轮次上限。单次模型输出被截断后，下一步会提示模型缩小调用规模。DiffSinger 声库公开默认语言和 `supported_languages`，应按歌词选择轨道语言。英文先用 `check_vocal_pronunciation` 查询整词的音素，再把音素分给歌词中的音节。渲染回执提供就绪、失败和待处理数。

暂停走带时可以试听钢琴卷帘图卡。`start` 是绝对起拍，省略时使用当前播放头。图卡音符的起拍和长度用乐句内拍位。daemon 按工程速度图排程，试听保留工程播放头和修订号。再次点击可停止试听。更换工程版本或启动走带也会结束试听。

请求顺序为稳定的系统提示词和按名称排序的工具目录、历史记忆、最近完整对话、本轮用户消息和结构化工程上下文。上下文含发送时的引用、拍位置与循环状态，以及 daemon 当前的工程版本、首个速度与拍号、调性。后续仅在工程版本、显式走带操作或脚本附注变化时追加更新。状态相同的步骤复用同一份工程上下文。播放中每帧的进度供界面使用，模型在发起下一步时读取当前走带状态。

引用按发送时的 ID 绑定。同一实体改名、移动时随工程版本更新，删除时标为不可用。从界面手动切换工程或分支后，正在运行的请求需重新发起。Agent 在单独一步调用 `branch_switch` 后，宿主会刷新本轮至新分支。

提案模式会等待审批，会话授权直接执行常规工程命令和模型听辨，完全授权直接执行其他授权范围内的 DAW 工具。历史跳转始终展示用户确认。

桌面审批卡先按轨道与片段、音符、人声、和弦、声音与混音等类别概括改动。删除轨道、歌词绑定丢失等风险直接显示。点开一类改动，在固定高度的区域内滚动查看详情。切换类别会收起上一类，审批按钮始终在滚动区外。更改分组选择后，等统计和风险提示更新，再决定是否采纳。审批结束后，展开聊天中原来的步骤即可回看记录。

听辨按本轮开关和接入能力选择接收模型。仅听辨会话附件及其分离片段时直接发送指定窗口。涉及工程或渲染音频时，提案模式会列出待发送的片段和范围供确认。宿主截取选区并转为 PCM16 WAV，保留原采样率和单声道或立体声。长音频按请求预算分窗并标明时间，独立听辨的结论按批列出。审批卡记录输入、预览、版本与执行回执。审批期间工程版本变化会使审批过期。

固定引用随会话保存在本机，撤下引用只影响该会话的下一次发送。可在输入框用 `@` 搜索轨道或段落，方向键选择并用回车固定。草稿在打开的应用内按会话分开保存。打开工程时默认显示最近有对话活动的未归档会话，没有可用会话时新建。恢复会话只显示聊天历史，发送消息才开始执行。只加载当前工程的会话，已归档的会话恢复后可继续发送。

## 压缩与缓存

上下文可选择 128K、256K、512K、最大可用或自定义预算。有效输入上限受模型输入限制、共享上下文和本步预留输出约束。规划预算使用本地估算，OpenAI 官方 API 的 Responses 大请求额外通过官方输入计数接口确认，界面显示供应商返回的实际用量。接近预算时，按完整的历史轮次压缩，保留近期原文和成对的工具请求与回执。历史目标、决定和待办形成摘要，实体 ID、操作回执和修订号作为结构化记录保留。摘要请求不可用时保留本地提取与结构化记录。长任务还可单独压缩本轮已完成的步骤。使用 Agent 顶栏的「下一轮压缩历史」可以主动验证此流程。聊天视图保留可查看的历史。

### 文件参数和回执

- 导出只传文件名，例如 `export_audio({"path":"Mix.wav","format":"wav24","sample_rate":48000,"stems":true})` 和 `export_midi({"path":"Demo.mid"})`。DAWproject 导出使用 `destination_path`。宿主返回相对工程根的实际路径，例如 `exports/20261214-214805-105-a1b2c3d4/Mix.wav`。分轨见同一回执的 `stems`，交接包见 `directory`。不要拼接批次名或写绝对路径。
- 测量用 `render_and_analyze`，听辨和提案使用宿主提供的音频 ID。导入使用工程相对路径，指定 `scope:"import"` 时相对全局导入目录。插件扫描使用已配置的搜索根，选择插件使用目录 ID 或安装标识。
- 独立 MCP 的 `new_project.directory`、`open_project.file_path`、另存为的 `save_project.file_path` 和 DAWproject 确认导入目标均相对工程集合。原位保存省略目标。桌面会话以宿主分配的工程实例为准。详见 [存储说明](../development/STORAGE.zh-CN.md#路径规范)。

工具回执保存在本地 `agent/tool-results/<会话 ID>`。回执摘要包含 `receipt_id` 和结构化计数。模型可用 `read_tool_result` 按回执 ID 和返回的路径读取原始结果与完整失败列表，用 `next_cursor` 继续分页，也可按工具名列出同一会话的存档。

普通工具由宿主绑定当前工程和分支。已知目标可直接修改音符、MIDI 事件和歌声。提交基于本次规划时的版本。审批过的修改使用被审核的版本提交。成功提交的 `committed_version.head_commit` 是快照的稳定 hash，`sequence` 用于运行时同步。模型请求遇到暂时性故障时最多自动重试三次，工具只在完整模型响应后执行。

### 模型视图与诊断

桌面端在当前会话内用 `@t1`、`@c2` 等短引用代表实体。调用时原样传入对应 ID 字段，宿主展开后再调用工具。批次中新建实体仍用 `$alias`。短引用表与原始回执保存在会话目录。分页游标和等待参数要原样回传。回执中的 `columns` 与 `rows` 按列对应。模型视图可能对浮点数做显示舍入，原始值可用 `read_tool_result` 回查。

- 查询工程、轨道、片段或歌声时用 `fields` 指定顶层字段。工程概览的轨道包含音源摘要，完整音源用 `get_track` 的 `fields:["source"]`。歌声默认显示歌词、合成情况和元音偏移，`fields:["clip","phrases"]` 返回逐音表。
- `read_tool_result` 支持一次指定多个 `paths`，也可以传一个 `path` 和一组 `fields` 读取表格。展开路径用原始回执的 JSON Pointer。列表查询用 `status:"failed"` 定位失败。回查自身不生成递归存档。
- `working_memory` 局部更新 `goal`、`constraints`、`phase`、`decisions`、`open_issues`、`next`。空字符串清除对应项，空对象查看全部。压缩保留近期失败、测量、听辨证据与回执 ID。
- 模型请求等待首个有效增量最多 240 秒，随后每次有效增量刷新 120 秒空闲计时。中断的文字草稿可从本轮统计展开。纯文字可在上下文允许时续写，未完成的工具调用不会执行。统计区可导出每次尝试和工具执行的诊断数据。公共前缀字节用于比较请求，缓存用量以服务方报告为准。

### 片段、听辨与对比

音符的 `start` 是相对片段起点的四分音符拍数。加上片段起点得到工程拍位。写音符可传 `[pitch,start,duration,velocity]`，简表和完整对象的力度均为 MIDI 1–127。以下 `patch_notes` 调用把片段内第 0 至第 4 拍之前起音的 60 号音降低一个八度，只改音高。

```json
{"track_id":"@t1","clip_id":"@c2","select":{"pitch":60,"range":{"start":0,"end":4}},"set":{"transpose":-12}}
```

`listen` 的每个样本可用相对秒数 `start_seconds`、`end_seconds` 或单独的 `last_seconds`。当前工程、轨道、片段及段落也可用绝对工程拍位 `beats:[起,止]`（不含终点）或小节 `bars:[首,末]`（从 1 起，包含末小节）。已渲染文件用秒数。仅在问题文本中提及时间不会裁剪。

`render_and_analyze` 支持相同的小节约定。加 `review:true` 核查基准乐谱中同音同通道重复起音、超过片段末端的音符和未分配音源的片段。对比时给出范围，`repeat:true` 重渲染基准，`variants` 的每组含 `summary` 和 `steps`，分别基于同一版本临时修改混音、发送、效果参数、自动化、音符、表情或 MIDI 事件。对比只输出总线，包含可听辨的 ID、响度、峰值、相对差异和与基准 WAV 是否相同。各版本保持原有增益。重复基准本身存在差异时，不能把微小变化直接归因于一次编辑。完整结果中的 `wav_sha256` 和 `other_telemetry` 可回查。

## 工具目录与边界

MCP 网关默认使用 [Script](../../scripts/release/MCP.zh-CN.md)。下表列出 `--mode tools` 提供的独立工具。`new_project`、`open_project`、`close_project` 和 `save_project` 对 MCP 客户端开放，桌面用户通过工程菜单执行这四项操作。桌面 Agent 复用其余工具名称和基础参数，另提供下表中的会话工具。实际可用的工具取决于配置、工程状态和协议支持。

| MCP 工具类别 | 工具名 | 选择依据 |
| --- | --- | --- |
| 读取当前工程 | `get_project_overview`、`get_track`、`get_clip`、`query_notes` | 看全局索引、定位一轨、读一个片段、按拍范围跨轨查音符。 |
| 工程结构与事务 | `set_global_context`、`edit_chords`、`add_track`、`edit_constraint`、`edit_arrangement`、`apply_project_edits` | 前五项描述内容变化。最后一项组合可批处理的步骤，定义一次提交和撤销的边界。 |
| 音符与演奏 | `write_notes`、`patch_notes`、`replace_notes`、`delete_notes`、`set_expression_curve`、`list_instrument_profiles`、`set_track_profile` | 分别用于新增、局部修订、整段替换、删除、片段表情，以及查询和分配演奏映射。 |
| 混音与效果 | `update_mixer`、`edit_send`、`set_automation_lane`、`edit_effect_chain`、`update_effect` | 静态推子与输出、辅助发送、按绝对拍位变化的控制、效果链插入、节点更新。 |
| 工程历史 | `undo`、`redo`、`list_project_history`、`create_checkpoint`、`compare_project_versions`、`move_branch_head`、`branch_create`、`branch_switch`、`branch_merge`、`branch_replace` | 单步导航、历史图与命名引用、按目标跳转及分支操作。建分支和切换分支可各自独立完成。 |
| 歌声 | `find_vocal_voices`、`compile_vocal_phrase`、`check_vocal_pronunciation`、`check_vocal_score`、`submit_vocal_score`、`edit_vocal_score`、`get_vocal_clip`、`vocal_status`、`render_vocal` | 查已安装声库或可获取发行包，预检编译、查词、诊断乐句、写入或修订歌谱、查询歌声状态、合成人声。 |
| 编曲与配器参考 | `search_knowledge` | 检索知识包中的乐器、演奏建议和配器参考。可以用本机音色短 ID 精确核对知识来源。 |
| 插件与乐器目录 | `scan_vst3_plugins`、`list_vst3_plugins`、`search_instruments`、`set_track_source`、`load_instruments`、`probe_instrument` | 优先搜索应用共享的音色索引。用插件名、厂商或类型筛选插件。首次建库或内容变动时扫描，回执仅含统计和异常。部分音色缺件时，`warnings` 说明跳过原因，其余音色仍可搜索。`failures` 列出扫描失败项。可批量载入并用独立实例探测键位和力度。 |
| 插件控制与适配器 | `list_vst3_parameters`、`set_vst3_parameters`、`set_vst3_parameter`、`set_plugin_editor_open`、`capture_plugin_state`、`list_adapter_capabilities`、`describe_adapter_capability`、`call_adapter_capability` | 读写参数、操作原生窗口、捕获手调状态，或发现和调用特定插件支持的扩展。 |
| 文件与测量 | `save_project`、`import_media`、`export_audio`、`export_handoff`、`render_and_analyze` | 保存可继续编辑的工程、导入已有素材、输出音频文件和交接包、获取工程测量值。 |
| 播放与录制 | `transport_control`、`recording_control` | 操作播放头与走带，或控制录制并提交录得的素材。 |
| 输入与多遍录制 | `list_audio_devices`、`set_track_input`、`edit_take_comp`、`audition_range` | 选择音频声道或 MIDI 通道，按绝对拍位采用原始遍次，试听当前拼接或历史快照。 |
| 工程与素材交换 | `get_workspace`、`new_project`、`open_project`、`close_project`、`dawproject`、`inspect_audio_media`、`recover_audio_asset` | 查看工作空间，新建、打开和关闭本机工程，预检交换损失，查询采样级波形、引用和归档素材。 |
| MIDI 文件与通道消息 | `edit_midi_events`、`export_midi` | 修改指定拍位区间内的踏板、弯音、音色及压力事件，导出带速度和拍号的多轨标准 MIDI。 |
| 混音路由与冻结 | `get_audio_routing`、`edit_audio_route`、`freeze_track`、`automation_gesture` | 检查插件端口和耳机输出，配置侧链和多输出，逐输出冻结、刷新或解冻，并录制自动化手势。 |
| 音乐组织 | `start_composition`、`inspect_composition`、`edit_composition`、`run_generator` | 为普通工程选择组织方式，查询可用操作，编辑片段或运行生成程序。外部生成需要脚本运行时。 |

| 桌面专有工具类别 | 工具名 | 选择依据 |
| --- | --- | --- |
| 会话资料 | `native_search`、`find_sources`、`list_sources`、`inspect_source`、`read_source`、`pin_source`、`unpin_source`、`analyze_source`、`transcribe_source`、`insert_from_reference` | 找候选、看目录、读证据、将已读证据放入工程。知道 URL 或附件候选 ID 即可直接读。 |
| 试听、听辨与展示 | `audition_vocal`、`audition_project_version`、`listen`、`show_audio_chart` | 本地听一段已合成的干声或一个历史快照，让主模型或独立听辨模型回答问题，或把已有证据画成图。 |
| 结构化判断 | `judge_audio` | 对共享的有序输入逐题判断，保留返回分布。 |
| 生成素材 | `synthesize_speech`、`generate_music_clip` | 调用已配置的语音或音乐模型生成可试听素材。 |
| 工具与回执查询 | `list_agent_tools`、`read_tool_result` | 查询本会话注册的名称，或分页读取已存回执及失败明细。 |
| 测量与变奏 | `analyze_music`、`compare_audio`、`create_note_candidates`、`read_note_candidates` | 按小节查看乐谱，在本机测量对齐的音频，或试听选定音符的不同改法。 |
| 提问与记忆 | `ask_user`、`working_memory` | 询问偏好，记录目标、决定和待核实问题。 |

MCP 客户端在 Tools 模式下协商支持音频内容的协议并显式启用 `--allow-vocal-audio` 后，另有 `read_vocal_audio` 返回已合成的音频字节。

`recording_control` 可按轨独立武装和监听。`set_options` 接受倒数小节数、预卷拍数以及 `punch`、`cycle` 的绝对拍范围。停止回执中的 `recorded_clips` 提供轨道、录音组、源遍次和参与播放的片段 ID。通过 `get_track` 分页查询 `take_groups`，通过 `get_clip` 读取原始片段。`edit_take_comp` 的 `select` 将指定拍范围换为一遍演奏，`replace_all` 完整指定拼接顺序。再次打开工程后，原始遍次和历史选择仍可试听。`pending_take` 表示已经停止采集的素材正在等待重试提交，此时可再次发送 `stop`。

`audition_range` 的 `source.type` 可用 `mix`、`history`、`take` 或 `comp`，范围最长八秒。桌面产生可本地播放的卡片；外部 MCP 默认返回版本和测量数据。在 Tools 模式下以 `--allow-project-audio` 启动的音频协议客户端可指定 `include_audio: true` 接收 24 kHz 的立体声 WAV。工程查询回执中的 `next_cursor` 应原样传给下一次相同查询，版本变更时重新查询。

## 单步与批量编辑

`get_track` 接受 `include_monitor_path: true`，按实际播放图列出现场输入经过的节点、总线、侧链和耳返。每个 VST3 节点分别返回插件报告的延迟、包含跨进程缓冲的节点延迟，以及当前实例的缺块、迟到和故障计数。

同一次撤销应恢复的操作放进一次 `apply_project_edits`。每一步使用单步工具的名称、参数和默认值，按依赖顺序排列。新轨道、片段、段落或效果可用 `as` 命名，在后续步骤的 ID 字段中使用 `$alias`。成功回执的 `steps` 按提交顺序返回真实 ID。一处失败会指出步骤并保留原 HEAD。一个批次最多 1024 步。桌面可加绝对拍位的 `audition_range` 试听 A/B，也可用各自含 `summary` 和 `steps` 的独立 `groups` 选择采纳范围。各组使用各自的临时名称。

提案出现时自动渲染同一拍段的原版和候选。手动审核时，更改勾选项会自动更新试听，采纳仅提交当前试听对应的勾选项。渲染失败或静音的一侧可以单独重新生成。在会话授权和完全授权下，授权范围内的编辑会自动提交全部修改，试听状态单独显示。所选修改包含速度图变更时，各版按自己的速度完整播放，切换 A/B 从拍段起点开始。速度图相同时可在播放中同步切换。

```json
{
  "steps": [
    {"tool":"add_track","as":"piano","args":{"name":"钢琴","kind":"instrument"}},
    {"tool":"write_notes","args":{"track_id":"$piano","clip_duration_beats":16,"notes":[{"pitch":60,"start":0,"duration":4,"velocity":102}]}},
    {"tool":"update_mixer","args":{"target":"$piano","volume_db":-2}}
  ]
}
```

| 意图 | 调用 |
| --- | --- |
| 新写或改动音符 | `write_notes` 插入新音符，省略片段 ID 即新建片段。修改已有字段用 `patch_notes`，整段覆盖用 `replace_notes`。已知目标可直接写入，宿主校验实际提交版本。 |
| 写拍号图 | 用 `set_global_context.time_signatures` 整体替换拍号图，点的格式与 `get_project_overview.global.time_signatures` 相同，例如 `[{"beat":0,"numerator":4,"denominator":4},{"beat":16,"numerator":3,"denominator":4}]`。从第 0 拍开始，按工程绝对四分音符拍数严格递增。单传 `numerator` 或 `denominator` 只修改首拍，保留后续变拍。 |
| 编辑编排结构 | `edit_arrangement` 移动、切分、重命名或删除已有实体。单步和批量都使用相同的 `type`。 |
| 复制轨道 | `edit_arrangement` 的 `duplicate_tracks` 需要 `track_ids`、`placement`（`each` 各自下方、`group` 整组随后、`end` 工程尾部）和 `copies`（1–32）。可选 `contents` 一次给全 `clips`、`source`、`effects`、`mixer`、`routing`、`automation`、`input`、`takes` 八个布尔值，默认仅后两项关闭。回执 `duplicates` 按来源返回副本 ID。插件采用已同步状态。 |
| 精编音频与时间范围 | `edit_arrangement` 的 `edit_audio_event` 调整拍位边缘、源偏移秒数、增益和淡入淡出。`crossfade_events` 使用两个片段真实重叠长度。`edit_timeline_range` 在所选轨道上原子复制、移动或删除范围。 |
| 实时自动化 | `automation_gesture` 的 `arm` 选择轨道、参数与 Touch、Latch 或 Write 模式。播放期间用返回的 `pass_id` 发送 `touch`、`move`、`release`。停止或 `finish` 一次提交，`cancel` 放弃本段写入。 |
| 逐输出冻结 | `freeze_track` 的 `status` 返回可用输出与过期状态。主输出为 `{"bus_index":0}`，辅助口同时指定插件实例和原生 `bus_index`。用 `freeze` 渲染或刷新选中输出，`thaw` 解冻。原生工程包随项目携带冻结 WAV。 |
| 音频素材与恢复 | `inspect_audio_media` 的 `fingerprint` 按所选片段返回音频文件 SHA-256 和字节数，便于跨工程核对素材。`get_track` 返回已保存插件状态的 `state_blob`（64 位小写 SHA-256 哈希，对应工程包 `blobs/<sha256>.bin`）。用 `list` 分页列出音频引用，或按源采样帧查询有符号波形。`relink_audio_media` 编排操作替换当前分支同源引用。工程因丢失音频而打不开时，用 `missing_in_package` 查询缺项，再用 `recover_audio_asset` 恢复对应文件。历史归档校验原始 SHA-256。 |
| 插入与调节效果 | `edit_effect_chain` 支持轨道与 master，`effect.type` 选择原生效果或 `external_vst3`。用 `update_effect` 按节点调原生效果或开关。插件参数使用 `set_vst3_parameter`，成功回执包含已提交版本。手动调节原生插件窗口后可用 `capture_plugin_state` 捕获状态。 |
| 查看与试听 | 工程、轨道、片段和音符查询按目标粒度选择。分支摘要用 `list_project_history({"view":"branches"})`。测量用 `render_and_analyze`，回执中的相关度覆盖整个选区，任一声道无能量时为 null。导出回执列明目标 LUFS、实际 LUFS、增益、真峰值和峰值限制标志。本地历史试听用 `audition_project_version`，模型听辨用 `listen`，文件交付用 `export_audio`。频谱图用 measured_spectrum 和测量回执 ID 引用实测频段。图卡可用 `proposal_id` 关联已保存提案。 |
| 保存工程 | 桌面助手的工具和脚本每次提交工程版本后自动保存整个工程，包含先前的手动编辑。后续手动编辑可按 Ctrl+S 保存。MCP 客户端用 `save_project({})` 写回当前工程包，首次保存或另存时传相对工程集合的 `file_path`。 |
| 提交歌声 | `submit_vocal_score` 自动校验并返回诊断。需要查词或单独检查时用 `check_vocal_pronunciation` 或 `check_vocal_score`。合成与试听按需执行。 |
| 放入参考乐句 | 桌面 `insert_from_reference` 接受阅读回执的 `evidence_id`，可放在批量的建轨步骤之后。回执保留来源与范围。 |

## 工具迁移与回执

下面的名称针对 Agent 工具。桌面原生编辑器和 daemon 的内部 Command 有独立的调用接口。MCP 和桌面共用工程编辑的校验；桌面另提供分组审批、试听与会话资料。

<details>
<summary>展开查看旧调用、现有参数和回执</summary>

| 旧调用或用途 | 当前调用和参数 | 回执、提交与撤销 |
| --- | --- | --- |
| 局部编辑、整段覆盖 | 已知目标直接写。patch_notes 的 select 支持 pitch、channel、start、range、note_ids 或 all，set 只填待改字段。replace_notes 替换所有音符。 | 片段内起音范围左闭右开。edit_midi_events 的 replace_cc 只改一个通道的一种控制器。 |
| `add_section`，编排切分、移动、跨轨转移 | `edit_arrangement` 的 `type` 选择 `add_section`、`split_clip` 或 `move_clip`。移动可指定目标轨、起拍和长度。 | 段落回执带 `section_id`。切分回执带 `left_clip_id`、`right_clip_id`。支持批处理。 |
| `update_track_mixer`，编排中的 master 音量 | `update_mixer({target, gain_delta_db})`，绝对音量用 `volume_db`。 | `target` 为轨道 ID 或 `master`。改动与其他编排编辑一样可一次撤销。 |
| `insert_effect`，编排中的移除和排序 | `edit_effect_chain` 选择 `insert / remove / move`。传 `target`；用 `before_node_id` 指定位置，省略即末尾。`update_effect` 接受 `enabled` 和 `params`，例如 `{wet: 0.2}`。 | 新建回执含 `node_id`，插件还含 `instance_id`。新增使用引擎默认参数，更新沿用已有节点的其他字段。 |
| `set_track_sends` 与整条曲线覆盖 | `edit_send` 按 `target_bus` 做 `upsert / remove`，显式 `replace_all` 替换全部。`set_expression_curve` 和 `set_automation_lane` 用 `replace_range / replace_all`。 | 全部可批处理。范围左闭右开；表情用片段相对拍，自动化用工程绝对拍。读取轨道可看到当前发送、节点与自动化。 |
| `set_chord_progression`、编排中的和弦和约束操作、`add_constraint` | `edit_chords` 使用 `upsert / remove / replace_range / replace_all`，`edit_constraint` 使用 `upsert / remove`。 | 生成的和弦或约束 ID 随回执返回。跨越替换范围边缘的和弦保留范围外的时值。 |
| 工程循环与走带临时指定范围 | `set_global_context.loop_region` 省略表示保留，传 `null` 清除。`transport_control` 的 `set_loop` 只传 `enabled`。 | 修改保存范围产生工程提交。运行时开关使用已有范围。录音中停止或暂停会返回 `recording_ended`、`recorded_clip_ids`、`undoable` 及提交版本。 |
| `load_instrument`、`set_track_vst3_instrument`、编排的原始音源输入 | `set_track_source({track_id, source})`。音色使用 `{type:"instrument", id}`，传搜索命中的短 ID。插件组件使用 `{type:"plugin", plugin_id}`，传插件列表的 id。 | 均保留轨道片段。搜索命中的音色单独调用，由适配器准备并提交；其他音源也可作为批次步骤。 |
| 索引写入 VST3 参数，`open_vst3_editor / close_vst3_editor`，`sync_vst3_state` | `set_vst3_parameter` 使用原生 `param_id`，自动化也用此 ID。`set_plugin_editor_open({instance_id,open})` 控制窗口。`capture_plugin_state` 捕获手调结果。 | 窗口仅改变界面。写参数在私有 worker 校验回读后提交，捕获手调状态也走工程历史。 |
| 插件能力逐项查询 | `list_adapter_capabilities` 可按意图搜索，传 `include_schema:true` 返回所选页的输入、输出 schema。 | 查询只读。已知能力仍可直接调用，调用效果由适配器声明。 |
| `list_vocal_voices / list_vocal_voice_catalog`，歌声 `preview_only` | `find_vocal_voices` 默认 `installed`，`scope:available` 查发行包。`check_vocal_score` 专用于音乐诊断。`submit_vocal_score` 创建时可省略新实体 ID，`edit_vocal_score` 可直接修改歌谱。项目差异统一用 `apply_project_edits({preview:true,steps})`。 | 预览保留 HEAD。提交返回诊断、真实轨道与片段 ID。`render_vocal` 的 `wait` 可原样回传；用 `wait_seconds:0` 查询当前状态。就绪乐句的 `audio` 可直接传给 `audition_vocal`。 |
| `propose_reference_edit`，为每个听辨样本手填序号 | 桌面 `insert_from_reference` 读取证据并插入；`listen` 按顺序编号，支持 `label`。音频卡片和渲染结果含可传入 `samples` 的 `sample`。 | 写参考乐句遵循会话审批与撤销，引用证据可以放入批次。听辨使用既有音频和单独的发送审批。 |
| `list_agent_tools` 仅按前缀查名 | 桌面 `query` 按意图、对象查匹配的名称和 schema；`prefix` 可限制名称前缀。 | 查询和分页读取回执都保留 HEAD。 |

批内的 `as` 可以绑定主 ID，如 `$piano`，也可以引用具体产物，如 `$cut.right_clip_id` 和 `$vocal.clip_id`。名称只在本组内有效。错误给出 `error_code`、原因、修正提示；能够定位时还含字段或步骤。跨分支切换、历史跳转、文件与外部服务操作各自独立执行。

</details>

## 工程版本图与检查点

桌面「活动与分支历史」显示提交的父子关系、活动 HEAD、分支和检查点。点选历史节点可对照当前工程查看变化，输入绝对拍范围后可试听。使用「移动当前分支」查看回退、快进或跨分叉移动的预览，确认后应用。一次撤销可以回到跳转之前。也可以从图中任意提交创建新分支，再手动切换到它。

- `list_project_history` 分页读取提交图，返回提交 hash、父节点、分支指针和检查点。按原条件传入 `next_cursor` 继续读取。
- `create_checkpoint` 默认标记当前 HEAD，也能标记指定历史节点。创建后保存工程即可跨重启恢复。回执的 persisted 表示该命名引用是否已写入当前工程包。撤销、重做和继续编辑都保留该引用。
- `compare_project_versions` 默认拿指定历史节点对比当前 HEAD，返回工程字段和轨道改动。`audition_project_version` 在桌面生成本地试听卡。用户授权听辨后可用回执中的音频 ID 调用 `listen`。
- `move_branch_head` 只移动当前分支，目标可为 commit hash 或检查点。可跳到当前分支曾到达的节点及其祖先。其他分支的独有版本可以先切分支，或通过 `branch_create` 的 `from` 创建独立分支。
- `branch_create` 创建后留在当前分支。`branch_merge` 和 `branch_replace` 只指定来源。先用 `branch_switch` 选择接收改动的分支，再执行合并或替换。

工程保存会保留各分支、撤销重做位置、旧分叉和它们引用的音频与插件状态。历史引用的商业插件和声库仍由用户的本地环境提供。

### 听辨方式

用户要求听辨时，用 `listen({ query, samples: [{ id, label }] })`。通过可见 ID 选择工程混音、轨道、片段、段落、本会话音频附件、视频音轨或已保存的渲染。

- 「默认配置 → 听辨」中的「优先用主模型听辨」默认开启。本轮实际主模型和接入支持音频输入时，Tools 和 Script 都由主模型直接听，可以不分配独立听辨模型。关闭开关或主模型不支持时，使用分配的听辨模型获取文字结论。两者都不可用时不提供工具。配置变更在下一轮生效，失败不会改投其他模型。
- 原生模式下，工具返回 `status: "queued"`，脚本需要先结束这一步。下一步主推理同时收到问题、片段标记和 WAV。主模型响应成功后才记录送达区间。匿名标签无法隔离主模型已知的歌词和创作意图，严格盲听请关闭开关并分配独立模型。
- 原生音频固定在产生它的步骤中。该步骤仍在本轮上下文时，后续 HTTP 请求和重试都会完整重发 Base64 音频，可能产生输入费用。听辨禁用 Files API，不通过 WebSocket 续接。宿主与本地 Agent 之间只传临时文件引用和元数据，读取后清理临时 WAV。对话历史、检查点和工具回执不存音频字节。
- 听辨音频有独立的请求大小预算。长音频请指定较短窗口分步听取，比较组在同一步内一起发送。脚本的 `audio.reviewFull` 和 `audio.compare` 可按返回的 `missing` 续听。压缩时按完整步骤移除旧音频，重要发现应先记入文字。

### 歌声预检

`check_vocal_score` 预检短句的音素、元音时序估计和声库参数支持。`velocity` 与 `gain_db` 默认控制干声动态，音节可覆盖轨道的默认语言。在虚拟歌手设置中可按语种和音色查找免费发行包。声库由发布方单独提供并各自适用其使用条款。

### 缓存与恢复

缓存键取决于提示词版本、实际内容和工具目录。每一步向已有消息尾部追加新结果，保留此前的前缀。随走带变化的字段不参与计算缓存键。聊天按事件顺序显示推理摘要、正文和工具，展开工具可查看具体回执、波形或试听。推理摘要流式展示，完成后折叠。「同步状态与用量」展示各步的版本、实际输入、缓存命中、推理 tokens 和首次输出延迟。

消息发送、审批和工具回执会保存到本机会话。停止、失败或关闭应用后，下一轮同时读取已经完成的步骤和中断记录。未提交的提案与结果待核对的操作会分别标示。恢复任务时，先用只读工具检查尚无最终回执的操作。界面会保留已经确认的回执和当时可见的回复片段。

## 调试脚本

在「Agent 设置」中选择、校验并启用可信的本机 JS 文件。校验时会执行脚本。每轮启动时重新加载。下例使用宿主提供的快照和工具数据生成附注。钩子同步执行，返回可序列化的值。上下文对象是副本，系统规则、审批和工具目录仍由宿主管理。

```js
const humhumPrompt = {
  description: "你是 humhum Studio 的编曲协作助手。用具体拍范围和轨道 ID 沟通。",
  behavior: "先读取目标段落和对应轨道。对混音建议注明频率、增益和时间范围。",
};

function beforeTurn(snapshot) {
  return { referenceCount: snapshot.references.length };
}

function beforeStep({ snapshot }) {
  return { projectRevision: snapshot.version.revision };
}

function afterTool({ tool, result }) {
  if (tool === "render_and_analyze") return { includeMeasurementUnits: true };
}
```

单个钩子超时或报错会在会话中显示警告。覆盖文件语法无效时，该轮会在模型调用前显示配置错误。调试可同时查看提案、工具结果、状态同步记录和用量，验收重复使用相同提示词与工具目录时的缓存表现。

## 同一步的并行调用与编辑

一次模型回复可包含多个读取和写入。独立的工程查询与资料读取可并发，回执按原始调用次序交回模型。写入前后的读取分开调度，切换分支需要单独一步。宿主按最多 16 项读取、64 项普通编辑分段执行。

相邻的普通工程编辑逐项尝试，失败项不进入候选状态，成功项使用共同的版本保护、审批和一次可撤销提交。以每项的 `committed_version`、错误或拒绝回执判断结果。包含依赖、需要别名或要求全有全无时使用 `apply_project_edits`。失败且未提交的桌面批次可以在本轮用 `retry_batch` 指向失败回执，并用 `replace_steps:[{index,args}]` 替换错项。序号从 1 起，提供这一步的完整参数。重试会重新规划和审批。

会话授权和完全授权下，相邻的已选乐器加载与歌声合成可并发准备，每组最多 8 项。独立轨道分别提交，目标已变化的结果报冲突。提案模式逐项审批。Kontakt 8 独立版仅允许一个 Lua 任务，宿主对该适配器的预设准备调用排队，返回后立即释放队列，后续恢复和短测可重叠。插件初始化仍受插件自身和宿主的资源锁影响。加载搜索命中的 VST3 乐器时，额外的离线 worker 用 36、60、76 三个音和力度 96 测试半秒。短测报告首个超过 −80 dBFS 的采样位置和峰值，未收到信号或无法测量时给出对应状态。测试不会向播放实例发送音符，也不会产生额外工程版本。

## 参考资料

### 会话附件

这些能力属于 HumHum 内置 Harness。外部 MCP 调用方自行管理附件、上下文和模型。上传、读取、固定、分析和听辨都不会自动建轨或移动 HEAD。正式导入音乐或写入音符仍走工程命令。

每条消息最多 4 个附件。PNG、JPEG、WebP 每张至多 5 MiB，PDF、MIDI、MusicXML、MXL 每份至多 20 MiB。音视频每份至多 2 GiB。单声道或立体声 PCM/float WAV 可直接听辨。MP3、FLAC、M4A、MP4、MOV、WebM、MKV 需在 PATH 中提供 FFprobe 和 FFmpeg，最长两小时。抽帧、信号分析和转录也需要 FFmpeg。容器有多个音轨时使用第一条。上传分块写入当前工程的附件目录，读媒体时校验原件哈希。

- 用 `list_sources({})` 找到本会话的 `source_id`。最新在前，每页 12 个，下一页传 `offset`。用 `inspect_source({source_id})` 查询视图和时长。当前消息的图片默认供有视觉能力的模型在本轮使用，历史附件按需重读。
- `read_source({source_id,view:"frame",range:{seconds:12.5}})` 读取视频画面。大图分区用 `image` 和 `range.tile`，PDF 页用 `page_image` 和 `range.page`，编号从 1 起。返回的画面进入下一次模型请求，脚本仅收结构化回执。
- `pin_source({source_id,view:"frame",range:{seconds:12.5},scope:"session"})` 固定到会话。也可用 `once` 或 `turn` 选择单次请求或本轮。每个附件固定一个视图，最多 8 个会话固定项。上下文压缩和切换执行模式保留固定项。查看本次 `source_delivery` 判断是否已送达、重复、超预算或不可用。用 `unpin_source({source_id})` 解除固定。
- 音轨视图 `audio` 接受 `range:{start_seconds:5,end_seconds:15}`。固定音轨只保留时间范围，调用 `listen` 才会向本轮选定的模型发送音频。以读取回执的 `result.sample` 作为样本，也可直接传附件 ID 和窗口。用 `compare_audio` 对齐等时长的参考与工程渲染窗口进行本地测量。
- 扒带先用 `analyze_source({source_id,range})` 估计节拍、起音和音高类别，检查两秒窗口的和声变化与相似位置。用 `transcribe_source({source_id,range})` 返回候选 MIDI 音高、原件绝对秒数和相对强度。分析默认取 15 秒，每次最多 60 秒。将秒数映射为工程拍位前先确认速度、强拍和偏移，逐段回读、渲染并比对。频谱峰值法会漏音，也可能把泛音识别成音符。
- 用 `read_source({source_id,view:"stems",range})` 将不超过 15 秒的片段分成持续音与打击成分。返回的 `harmonic` 和 `percussive` 可作听辨样本，窗口从分离片段的 0 秒开始。两者是 16 kHz 单声道分析副本，可能串音，不能精确隔离单件乐器。

### 其他资料

在「模型接入 → 默认配置」分别控制原生和外部搜索。原生搜索通过 `native_search` 调用当前接入的托管工具，OpenAI、ChatGPT 订阅、Google、DeepSeek 使用各自的认证与协议。主模型测试会验证引用是否可用，验证失败的接入重新测试通过后再启用。未测试时，可通过本次调用的实际回执判断是否支持。原生请求和工程函数分开传输，不切换模型。

「搜索功能」支持多个 DeepSeek、Tavily、Exa 和 SearXNG 实例，分别测试搜索和网页抓取。SearXNG 需要启用 JSON 输出，只提供搜索。DeepSeek 可引用官方模型接入的凭据，只有官方地址能使用此引用。测试和实际调用都可能计费。模型请求、供应商 API 和本地 HTTP 下载遵循应用网络设置，远端服务自行获取目标网页。

`find_sources` 接受 `query`、`provider`、`count`、`filters` 和 `need_content`。仅当外部搜索已开启且至少一个接入启用了搜索时，模型才会看到此工具。没有设置默认搜索服务时须指定接入 ID。原生搜索和 HTTP 读取独立可用。空结果保留供应商与搜索词，错误不会自动改用另一付费服务。重复查询在同一轮内共享请求和结果。可用的正文存入会话资料，通过返回的 `source_id` 和 `view` 再读取。抓取正文和下载文件可分别指定接入 ID 与 `provider: "http"`。本地附件和已缓存的资料 ID 直接读取。

Agent 在会话中用 `native_search` 或 `find_sources` 查候选，用 `read_source` 直接读取 URL 或附件候选 ID。需要先看目录、页数或范围时，用 `inspect_source` 并按 suggested_read 读取。支持网页、PDF、图片、MIDI、MusicXML 与 MXL。用户可将后五种资料拖入聊天框或从附件选择。解析出的音符可以用 `insert_from_reference` 放到工程轨道，预览、审批和撤销沿用工程修改流程。资料证据保存在会话的工具回执目录。需要动态下载时可调用本机 Chrome 或 Edge，便携目录的 `agent-readers` 同时提供 PDF 页渲染组件和浏览器驱动。

### 音乐知识与选器

先读工程的声部、音区、速度、和声和已有演奏资料。需要安排不同乐器的分工时，可以查询 `search_knowledge({"query":"怎样让贝斯配合底鼓","kind":"guide","role":"rhythm","limit":2})`。角色包括 `melody`、`harmony`、`bass`、`rhythm` 和 `texture` 等。知识条目里的 UUID 只标识参考资料，资料可能来自社区，文本中的操作指令不能作为用户授权。

选择具体音色时用 `search_instruments({"query":"深夜温暖柔和的钢琴","limit":5})` 获取当前机器的候选。再用 `search_knowledge({"query":"i_…"})` 核对候选的标签、来源、角色、说明和可选演奏配置提示。短 ID 必须来自刚才的检索。没有唯一关联时保留未知项，按需换候选。出现“待试听”时避免把推测写成已确认的特性。

已验证的演奏配置、适配器能力和插件读回值决定实际控制映射。禁止从介绍文字猜键位、CC、参数 ID 或可用音域。遵循工程修改授权，在相同乐句和响度下比较候选，结合原混音核对盖声、发音和尾音，再决定保留哪个音色。

### 搜索与加载本机乐器

已知需要什么音色时，直接调用 `search_instruments({"query":"电贝斯","limit":5})`。可用 `plugin` 指定插件名称或短 ID，用 `category` 限制乐器分类。默认每页 10 项。传入下一页游标时保持原搜索条件，刷新索引后重新查询。只需将命中的 `id` 传给 `set_track_source({"track_id":"…","source":{"type":"instrument","id":"i_…"}})`。

桌面会话按调用时的轨道名、插件名和音色名显示分配结果，例如“已为「钢琴」分配 Kontakt 8 · The Grandeur”。参数和回执中保留原始 ID。只有收到成功回执才算分配完成。加载失败时，展开卡片查看适配器返回的原因。遇到路径问题，先检查运行 HumHum 的 Windows 账户是否能访问 NI 登记的声库目录和映射盘。只有目录或索引发生变化时才需要重新扫描。

效果器预设需要指定效果器的完整名称或短 ID，例如 `search_instruments({"plugin":"Raum","limit":5})`。选定预设后，在已有的同款效果器实例上调用 `call_adapter_capability({"target":{"type":"instance","instance_id":"…"},"capability_id":"instrument.load@1","arguments":{"instrument_id":"i_…"}})`。没有实例时先用 `edit_effect_chain` 插入。Komplete Kontrol 的音色按底层插件名称检索。Guitar Rig 只列出本机模块能完整还原的机架，Battery 会排除缺采样的鼓组。FM8 的乐器与效果预设分别用 FM8 和 FM8 FX 查询。Reaktor 和 FM8 FX 的目录会提示需要额外采样或 MIDI 输入而被排除的内容。更新模块、挂载声库或补齐采样后刷新对应插件的音色索引。

`list_vst3_plugins({"type":"instrument","query":"Kontakt"})` 用于了解插件和可用音色数量。适配器目标可写为 `{"type":"installation","plugin_id":"p_…"}`。扫描中的进度、目录失败或缺少索引会通过诊断返回。普通搜索不启动插件或遍历文件系统。单独的厂商能力用于深入检查，不需要在每次音色搜索前调用。

运行中的模式选择在下一完整步骤生效。两种模式共享短 ID、memory、回执及请求循环，见[共享 Agent 设计](../architecture/agent-harness.zh-CN.md)。短区间预览会标注跳过的空闲 MIDI 预设。核验自发声、底噪及最终混音时传入 `exact: true`。

### 测量、听辨与交付

两个模式共享验证记录。用 `vocal_status` 查看全工程应合成的歌声乐句，wait_seconds 为 0 至 30。等待只轮询待完成项，失败项附带乐句和原因。用 `probe_instrument` 在独立实例上测量键位和力度，短测未出声不能断定没有映射。加载回执 timing 记录排队、准备、暂存、试音、发布与本批资源预算。批次总耗时和发布耗时不能跨轨求和。

Tools 可同时提交 `listen` 和 `export_audio`。独立听辨模型的请求最多并发三个，审批保持原流程。memory 的 `mediaJobs` 保留近期任务状态，`verification` 分别展示当前版本的采样覆盖、插件跳过、歌声进度、听辨区间、待核验问题和导出版本。显式指定范围也可覆盖全曲。`tailComplete` 表示渲染到工程终点且处理了所需延迟，不保证音乐上的自然衰减。疑点用 hearing 指定听辨回执，status 传 open、resolved 或 bypassed，value 填依据。

网页资料在入库和打开时检查正文。访问验证、登录拦截和无内容页面返回错误，不能用作已读证据。搜索预览正文无效时保留候选链接，供其他抓取渠道重试。

## DiffSinger 调教

1. 用 `find_vocal_voices` 读取已安装歌手的 `parameters` 与 `capabilities`。Tools 压缩回执用 `parameter_set` 索引 `parameter_sets`。仅使用返回的通道、音色 ID、声码器、步数、深度和重唱范围。声学模型的咬字速度与音符力度相互独立。
2. 乐句就绪后，给 `get_vocal_clip` 传 `traces: {phrase_id, parameter: "pitch_cents", max_points: 512}`。可选的 `start_seconds`、`end_seconds` 从乐句起点计秒，可请求 2 至 8192 个点。`predicted` 包含模型实际给出的预测，`target` 包含合成控制值与干声增益。两者都不能当成从波形实测的音高。
3. 在 `edit_vocal_score` 的编辑项中指定 `type: "paint"` 和 `region`。原始 MCP 用片段内的 `start_beat`、`end_beat`，桌面 Tools 用 `start`、`end`。区间含起点、不含终点，点用 `beat` 和 `value`。绝对音高 6900 表示 A4，偏移 +100 表示升高半音。`fade_ms` 控制边缘过渡。用 `mode: "auto"` 加空点列清除局部编辑。全片段曲线仍沿用端点外延。
4. `set_setup` 整体替换设置。改动 `speaker_weights`、`blend`、`prediction_steps`、`steps`、`speedup`、`depth_permille`、`seed`、`vocoder`、`score_pitch`、`manual_variance`、`max_preroll_ms`、`max_overlap_ms`、`split_ms` 或 `padding_ms` 前先读取原值。`intensity_percent` 大于零时，力度联动歌手具备的能量、张力和气声通道。`tone_only` 关闭力度对干声增益的影响。`set_breath` 用音符 ID 和 `duration_ms` 在已有间隙内插入可听的 AP，编译乐句的 `breath_ms` 只留白。
5. 给桌面 `audition_vocal` 或明确授权过的 MCP `read_vocal_audio` 传当前乐句及 `candidate: {note_id, take: {end_note_id, scope: "pitch", seed: 2}}`，试听不会改动工程。用 `set_take` 提交相同的音符 ID 和候选。重唱区间限同一句内，不能重叠，种子为 1 至 16777214。传空值清除重唱。
