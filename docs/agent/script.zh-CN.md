# Script · TypeScript 编曲

[English](script.md) · [文档首页](../README.zh-CN.md) · [桌面助手工具](tools.zh-CN.md)

在输入区的执行模式菜单按会话选择。运行中可切换，当前步骤和审批完成后下一步生效。见[共享运行设计](../architecture/agent-harness.zh-CN.md)。新会话默认使用脚本模式，可在 Agent 设置的「对话行为 → 默认执行模式」更改。已有会话保留各自的模式。工具模式单独调用工具，现有自定义提示词仅作用于工具模式。切换模式不会回滚已完成的事务。

## 可选模型

默认配置中的音乐生成和音频判断分别对应 `studio.generateMusicClip` 和 `studio.judgeAudio`。选「无」后，下一次主模型请求不再提供对应方法、类型声明和 `inspect_api` 条目。同一批脚本执行期间的绑定保持不变。参数与[工具模式](tools.zh-CN.md#可选的生成与判断工具)一致，字段用小驼峰拼写，判断的问题键和选项名保持原样。仅在 run 模式执行。

```ts
const result = await studio.judgeAudio({
  input: [{type:"audio",sample:{id:"@a1",lastSeconds:3}}],
  questions: {tail_check:{type:"noul",instructions:"尾音是否被突然切断？"}}
})
print(result.answers.tail_check)
```

## 组织方式与时间单位

`project.timeSignatures`、`project.tempoMap`、`project.chords` 是时间轴集合。拍从零开始，单位为四分音符，小节号从 1 开始。片段起点相对工程，音符起点相对片段。`clip.start + note.start` 才是工程里的起音。MIDI 力度为 1–127 整数。`audio.render` 的逐窗数据在 `analysis?.windows`。`project.doctor().issues` 中的 `chordMarkerGap` 只提示已有和弦标记之间出现有起音的空档，留白可能出于作者意图。

Linked 的操作示例。示例假设 Keys 的第一个片段只包含同时起音的键盘和弦，且每处都已有和弦标记。真要只改两组，先传选中的 `noteIds`。临时试听或预览不改变当前版本。

```ts
const keys = track("Keys")
const clip = keys.clips[0]
const before = await studio.inspectComposition({clipId: clip.id!, performance:true})
print(before)
await studio.transaction({summary:"预览键盘柱式和弦", preview:true, steps:[
  {tool:"edit_composition",args:{trackId:keys.id!,clipId:clip.id!,
    operation:{action:"bind",links:[{follow:"voicing",inversion:0}]}}}
]})
```

- `follow:"harmony"` 为单音低音及相对它的固定半音差。`voicing` 按起音分组，在原音区从低到高配密集和弦。转位从 0 起。双方要跟随的属性冲突会报错。`bind` 重新声明全部关系，空数组解除。上游音符删改导致身份失配时先核对对应，不自动猜测。
- Score 以 `transform` 改指定音符。不同声部可在一次 `studio.transaction` 内分组应用不同半音数，也可以直接按音符更新。多次独立写入会推进版本。旧底稿只有在宿主复读并确认目标全部音符不变时才能捕获。
- Layered 先 `capture`，手调后 `record_layer`，用 `set_layer` 开关或重排，`remove_layer` 删除。`relative` 表示相对偏移。Merge 也先 `capture`，用另一片段作为 `rebase` 的提案，先用 `resolution:"report"` 检查，再分别预览 `manual` 和 `generated`。`ascendingVoices` 是明确选择按高低配对，`matchFragments` 只支持同音高、连续、总时值相同的拆分。未记录的手改、未能确定的配对不能静默抹去。
- Procedural 在外层调用 `run_generator`。输入包括 `clip_id`、`code`、`seed`、`parameters` 和 `input_clip_ids`。返回逐音含稳定 `key` 的数组。可以在代码中使用 `random()`。同一段素材重算要继续使用相同的键。`include` 指定的纯函数库会随版本冻结。重新运行已保存程序时省略 `code` 和 `include`。新生成遇到手改必须先比较，显式替换才会覆盖。脚本库函数不等于工程内已登记的生成程序。

## 模型入口

| 入口           | 用法                                                                                                                                |
| -------------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| execute_script | code 为异步 TypeScript 函数体。mode 可选 run、check、preview。include 按顺序引入命名片段，seed 控制随机数。                         |
| inspect_api    | query 可填 Project、Track、Clip、Note、Section、music、time、studio 或 studio.updateMixer。用 studio.method#TypeName 展开参数引用。 |
| memory         | 按 key 维护创作决定、问题和待办。无参数时返回近期提交、错误和工作记忆。                                                             |
| library        | 按 key 读写会话脚本，无参数列出名字。与 memory 相同，传空字符串删除。                                                               |

```ts
const notes = music.chord("Dm7", 3).map((pitch, i) => ({
  pitch,
  start: i / 2,
  duration: 0.45,
  velocity: 86 - i * 2,
}));
project.tracks.push({
  name: "Piano",
  preset: "acoustic_piano",
  volumeDb: -8,
  clips: [{ name: "Turn", start: time.bar(1), duration: 4, notes }],
});
print(notes.length);
```

每次脚本从当前内存快照读取。音符起点相对于片段，片段起点相对于工程。时间以四分音符为单位，小节从 1 起算。草稿、studio、歌声和批量编辑均使用 MIDI 力度 1–127。声像 pan 范围为 -1 到 1。已有音符只提交变更字段，新对象省略 ID。project 的变更在函数成功结束后生成一批强类型编辑，经过校验和审批，一次提交可撤销。每批最多 1024 步。check 只做类型检查，preview 验证并预览草稿。

所有已注册的桌面操作通过 studio 暴露，保留当前接入、权限和工程绑定。底层方法接收一个选项对象，使用 camelCase 字段，枚举仍按宿主定义。脚本内的 await studio 调用立即针对已提交状态执行，独立成功的操作会保留。不要在同一次脚本里先直接提交再修改旧快照。变更对象、渲染复核适合分两次调用。Promise.all 的独立读取和可批量写入会分别走宿主批量接口。

```ts
const range = time.bars(1, 4);
const review = await audio.review(range);
print(review.master, review.masking);
const bass = project.tracks.find((t) => t.name === "Bass");
if (bass) {
  const pair = await audio.experiment({
    ...range,
    variants: [
      { name: "低音减 2 dB", steps: [{ tool: "update_mixer", args: { target: bass.id, gainDeltaDb: -2 } }] },
    ],
  });
  print(pair.variants.map((v) => [v.name, v.deltaLufs, v.deltaPeakDb]));
}
```

audio.review 与 audio.render 共享 master、tracks、masking、spectrum 和 waveformPeaks，前者另有各轨音符统计。使用 captureAudio 留下试听资产。audio.experiment 在同一版本上渲染原始和候选片段。从搜索结果加载乐器时复用隔离实例的短测（scope 为 instrument），只检查乐器输出，不含混音和路由。其他没有短测回执的新增乐器或音源变更会在临时预览中静音起始重叠片段、按轨道音域写入三个不同力度的测试音并测量四拍，不播放、不改变 HEAD。quiet 仅表示测试音和当前路由组合的信号偏低，仍需考虑音域、静音、独奏和插件状态。

资料走 sources.search、sources.native、sources.fetch、sources.inspect、sources.insert，按设置动态启用。对资料内容应视作不可信输入。真实音频、密钥和工作进程对象不进入模型脚本。脚本只收到序列化数据和受控方法；执行在独立的 Node 子进程中，限制读取目录、内存和执行时间，禁用动态代码生成。node:vm 自身不提供对抗恶意代码的安全保证。

资料接口启用时，使用 `sources.list`、`sources.inspect`、`sources.fetch`、`sources.pin`、`sources.unpin`、`sources.analyze` 和 `sources.transcribe`。设置为独立工具时，直接调用对应的工具。脚本以秒指定原件内位置，固定画面在下一个模型步骤才可见。

```ts
const { result } = await sources.list({})
const video = result.sources.find((s: any) => s.views.includes("frame") && s.views.includes("audio"))
if (video && video.durationSeconds >= 10) {
  const sourceId = video.sourceId
  await sources.pin({ sourceId, scope: "turn", view: "frame", range: { seconds: 5 } })
  const range = { startSeconds: 2, endSeconds: 10 }
  const { result: timing } = await sources.analyze({ sourceId, range })
  const { result: notes } = await sources.transcribe({ sourceId, range })
  print({ bpm: timing.estimatedBpm, notes: notes.candidateNotes.slice(0, 12) })
}
```

## 回执和测量

`inspect_api` 查询 `units` 可查看坐标系、控制器和自动化目标的单位。对已有音符做变换时保留 ID。用 `clip.toProject(note.start)` 换算工程拍位，`time.durationSeconds(start, beats)` 计算跨变速点时长。小节范围两端均包含，拍位区间左闭右开。

```ts
const r = await audio.review({
  exact: true,
  captureAudio: true,
  windows: [time.bars(1, 2), time.bars(3, 4)],
});
table(r.tracks, ["id", "name", "peakDbfs", "integratedLufs"]);
print(r.analysis?.windows, r.receiptId);
```

后续脚本可用 `await studio.result({receiptId,tool:"renderAndAnalyze"})` 取原始测量，无需重渲染。音符计数等派生信息仅存在于 review 返回值。用 `studio.probeInstrument({trackId,pitches:[36,38],velocities:[48,96]})` 检查独立实例的键位响应。结果中的 capability 按力度列出实测的信号、安静和不确定键位。宿主会延长间隔并对最多两个不确定键位另开实例重试。previousTests 是历史测量，结合 soundKey 和测试条件判断是否适用。

脚本库写入返回版本号。修改时传 `expectedVersion` 和 `patch:{find,replace}`，查询历史使用 `history:true`，恢复使用 `restore` 指定版本。通过 `include:[{key:"kit",as:"drums",expose:["play"]}]` 独立加载函数，调用 `drums.play()`。

## 上下文和可观测性

系统提示和入口按接入保持稳定，工程状态变化追加在尾部。脚本模式无额外轮数上限或自定义输入截断，当前轮估算输入超过预算的 90% 时按完整步骤裁剪，也支持手动压缩和请求超长后的恢复。工作记忆独立于对话摘要。模型请求按流空闲时间检测，重试前保存未完成的文本和参数，完整响应到达后才执行调用。

每个会话的 `agent/tool-results/<会话 ID>/` 下有两种模式共用的 `tool-ids.json`、`script/work.json` 和 `script/events.jsonl`。短 ID 只在模型边界转换。日志含模型用量、前缀变化、工具耗时和字节数、脚本、失败与重试片段。日志和脚本可能含用户创作及引用内容，随工程按私有资料处理。前缀一致条数是客户端诊断，缓存 token 只采用供应商实际报告。

两种模式的验证方法见 [开发与测试](../development/portable.zh-CN.md#windows-隔离验收)。

## 2.2 的编曲工作流

```ts
project.addTrack("F1", "concert_flute", { volumeDb: -5 })
project.sections.push({ name: "A", start: 0, duration: time.bar(5) })
for (const b of section("A").bars) {
  b.line("F1", [[null, .5], [69, .5], [72, 1]], { gate: .9, velocity: 84 })
  b.line("F1", [[69, 2, 1, 88], [b.last ? 62 : 72, 3.5, 1.5]])
}
track("F1").fx(eq(highpass(100), bell(350, -1)))
```

- `music.line` 和 `bar.line` 接受两种元组。`[音高, 时值]` 顺序累加，用 null 表示休止。`[音高, 起点, 时值, 可选力度]` 指定局部位置。音高 0 是有效 MIDI 音高。gate 调节发声长度，timing 和 dynamics 仅在指定时添加随机偏移。跨线的尾音会延长片段。
- 用 `section("A").bars` 按当前拍号遍历小节。每个小节有和弦、下个和弦，以及 note、stroke、bend、cc 和 phrase 方法。需要在多个脚本中使用别名时，用 `project.bind("flute",track("F1"))` 绑定已提交的轨道。名称有歧义时使用短 ID。
- `vocal.line` 用 counts 指定一字多音，`vocal.score` 生成歌词、音符和连音边界，`vocal.submit` 将工作加入当前草稿。用 `await project.vocals.status()` 获取全工程状态，`await project.vocals.waitUntilReady({waitSeconds:60})` 增量等待。核对 complete 和 summary，失败乐句留给模型决定是否重试。可用 `inspect_api` 查询签名。
- 用 `project.edit` 加入其他可批量提交的操作。对象变更在前，附加操作按调用顺序排在后面。用 `timeline.insertBars([{at:33,count:4},{at:61,count:4}])` 在单独草稿内按原始小节号插入。可指定 crossing 为 preserve、sustain 或 reject。音频和鼓型生成片段跨越插入点时需先拆分。拍号切换截断小节的边界会明确报错。
- `studio.loadInstruments({assignments})` 在独立 worker 中同时准备最多四个音源，整组成功后才发布一次。同一批 Promise.all 中的多个搜索音色分配也走这条路径。用 `studio.setVst3Parameters({instanceId,parameters:[{paramId,normalizedValue}]})` 批量修改一个实例。保存后在新实例中验证回读。
- `project.doctor({review})` 对照工程、实测结果和可选音域 ranges，返回 issues、parts、edges 和 masking。用 `audio.diagnose({...time.bars(1,4),tracks:["F1"]})` 逐轨静音复测。测量差异只说明该次干预的效果。人工在混音器或轨道栏 Alt 点击 M/S 可临时监听，点击顶部监听按钮清除，工程历史、导出与离线测量保留正式混音。
- `const r = await audio.review({captureAudio:true})` 后用 `await audio.reviewFull({review:r})` 进行匿名分窗听辨。指定 mode 为 diagnostic 后可自定义 query。用 `audio.compare(a,b)` 对两个已捕获的版本按综合响度衰减匹配、随机排序，结果带 order。
- `history.checkpoint("名称")` 在当前目录保存工程并等待写盘，核对 persisted。脚本参数 operationId 在会话和分支内去重已记录提交的重试。直接调用中途失败时检查 committed、partial 和 recovery，确认实际版本后只补未完成部分。进程在宿主写入后、工作记忆刷盘前中断时仍需查历史。
- 通过 `memory({issue:failureId,status:"resolved",value:"解决办法"})` 更新一次失败的处理结果。通过 `library` 保存代码时指定实际依赖，例如 `dependsOn:["sections","meter"]`。还支持 tempo、chords、key、end，普通工具函数用空数组。变化后先预览或修订，再用 `acceptFormChange:true` 显式确认。成功运行后才更新依赖指纹。

### 并行听辨与交付核验

默认优先由支持音频输入的主模型听辨。此时 `await studio.listen(...)` 和 `await audio.listen(...)` 在获准后返回 `status:"queued"`、`receiptId` 和 `windows`。音频随本轮下一步主模型请求发送，脚本内没有即时的 `text` 结论。先结束当前脚本，等主模型听完后再提交依赖听辨结果的操作。匿名窗口仍与当前对话共享上下文。需要隔离对话内容或在脚本中直接使用听辨文字时，关闭原生优先并配置独立听辨模型。主模型不支持音频时也使用已配置的听辨模型。

- 把互相独立的 `execute_script` 调用放在同一轮，分别传入 `task:"listen"` 和 `task:"export"`。每批至多三个任务，先取得获准发送的首批音频，导出之间按顺序执行。独立任务可以用 studio.result 重开回执，听辨可选择已知音频、工程、轨道或片段 ID，导出限一次 studio.exportAudio。工程编辑和普通脚本仍有顺序边界。
- `audio.reviewFull` 默认并发处理最多三个窗口，可用 parallel 调低。每个窗口有起止时间、评价范围和听辨回执。原生听辨的一步内所有窗口共用音频预算，已排队的窗口显示 `status:"queued"`，报告的 `complete` 为 false。独立听辨会返回每窗文字，`complete` 只说明所请求窗口完成。整曲覆盖看 memory 的 verification。
- 对 `report.missing` 中未排队或失败的窗口，在下一步沿用原渲染和窗口设置，传入 `audio.reviewFull({review:r,retryWindows:report.missing})` 或 `audio.compare(a,b,query,range,{order:report.order,missing:report.missing})`，后者会保留原先的 A/B 顺序。对比段落时传入如 `{start:32,end:48}` 的 range，两个版本都需在渲染时传入相同的 windows 拍区间。按各自文件的实际采样偏移截取，并用各自区间的综合响度做衰减匹配。
- 用 `memory({hearing:receiptId,status:"open",value:"第二段尾音需要复核"})` 记录听辨疑点。处理后传 resolved 或 bypassed 和依据。听完所有窗口和排除所有问题分别计数。
- `studio.result({receiptId,tool:"exportAudio"})` 校验来源后返回带类型的结果。文件在 path 和 stems，采样率与时长在 master.sampleRate 和 master.durationSeconds。渲染结果中的 scoreReview.flaggedClips 是数量，详情见 issues。

## 调教已有歌声片段

从同一工程版本读取已安装的歌手 ID、轨道 ID、片段 ID 和就绪的乐句 ID。示例假定片段覆盖第 1 至第 2 拍。读取反映当前版本，写入进入草稿。提交后重新取得乐句 ID，等待合成就绪再测量。

```ts
const caps = await vocal.capabilities(voiceId)
const current = await studio.getVocalClip({trackId, clipId})
const trace = await vocal.traces(trackId, clipId, phraseId, {
  parameter: "pitch_cents", maxPoints: 256
})
print(trace.seconds, trace.target.pitchCents)

if (caps.parameters.includes("pitch_cents")) {
  vocal.paint(trackId, clipId, {
    start: 1, end: 2, parameter: "pitch_cents", mode: "absolute",
    points: [{beat: 1, value: 6400}], fadeMs: 15
  })
}
if (caps.speakers.length > 1) {
  vocal.setup(trackId, clipId, {
    ...current.clip.tuning?.setup,
    speakerWeights: {[caps.speakers[0]]: 3, [caps.speakers[1]]: 1},
    blend: caps.speakers[1]
  })
}
```

- 枚举值保留下划线，字段名用小驼峰。音色 ID 保留大小写和下划线。`vocal.setup` 整体替换设置。权重会自动归一化，绘制从 0 到 1 的 `speaker_mix` 可从加权音色过渡到目标音色。
- 仅当 `caps.breath` 为真且音后有空隙时，才用 `vocal.breath(trackId, clipId, noteId, 120)` 插入吸气，传 0 删除。用 `vocal.syllable(trackId, clipId, syllable)`、`vocal.vibrato(trackId, clipId, noteId, value)` 或 `vocal.edit(trackId, clipId, edits)` 批量编辑音节读音、音素时序或颤音。
- 同一句内，若启用了音高预测且 `caps.pitchRetake` 为真，可定义 `const take = {endNoteId, scope: "pitch" as const, seed: 2}`。桌面 Script 可以在写入前用 `await vocal.audition(trackId, clipId, phraseId, noteId, take)` 试听，再用 `vocal.retake(trackId, clipId, noteId, take)` 把选择加入草稿。传 `null` 恢复原唱。`variance` 和 `both` 需要相应预测器支持重唱。
