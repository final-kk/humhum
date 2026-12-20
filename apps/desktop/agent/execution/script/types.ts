import { musicUnits } from "../../composition/shared/musicContract.ts";
import { camel, type Row } from "../../runtime/receipts/data.ts";
import type { argumentTypes } from "../../runtime/scripting/schemaTypes.ts";
import type { ToolSpec } from "../../protocol.ts";

const results:Record<string,string>={
  applyProjectEdits:"EditReceipt",
  listAdapterCapabilities:"CapabilityList",describeAdapterCapability:"CapabilityDescription",callAdapterCapability:"CapabilityReply",vocalStatus:"VocalStatus",exportAudio:"AudioExport",listen:"ListenReply",searchInstruments:"InstrumentSearch", loadInstruments:"InstrumentLoad", renderVocal:"VocalRender",
  setVst3Parameter:"ParameterWriteResult",setVst3Parameters:"ParameterBatchResult",
  getTrack:"TrackResult",getProjectOverview:"OverviewResult",
  probeInstrument:"ProbeResult", renderAndAnalyze:"RenderResult", review:"RenderResult", getClip:"ClipResult",
  getVocalClip:"VocalClipResult", queryNotes:"QueryResult", listVst3Parameters:"ParameterResult",
  findVocalVoices:"VoicesResult",
};
export const declarations = {
  AdapterCapability:"id:string;title?:string;summary:string;category?:string;searchTerms?:string[];targets:string[];effect:string;available:boolean;unavailableReason?:string;inputSchema?:unknown;outputSchema?:unknown",
  CapabilityList:"capabilities:AdapterCapability[];diagnostics:unknown[];nextCursor?:string;receiptId:string",
  CapabilityDescription:"capability:AdapterCapability;description?:string;examples?:unknown[];inputSchema:unknown;outputSchema:unknown;receiptId:string",
  CapabilityReply:"result:unknown;instanceId?:string;committedVersion?:{revision:number};revision?:number;probe?:InstrumentLoad['instruments'][number]['probe'];receiptId:string",
  PhraseCounts:"total:number;ready:number;failed:number;pending:number",
  VocalStatus:"version:{revision:number;sequence:number};complete:boolean;summary:PhraseCounts;clips:{trackId:string;clipId:string;summary:PhraseCounts}[];failures:{trackId:string;clipId:string;phraseId?:string;error:string}[];receiptId:string",
  LoadTiming:"queueMs:number;preparationMs:number;stagingMs:number;probeMs:number;publishMs:number;totalMs:number;concurrency:number;availableMib:number|null",
  ListeningWindow:"index:number;status:'queued'|'heard'|'cached'|'failed';start?:number;end?:number;inputLufs?:number;targetLufs?:number;matchGainDb?:number",
  ListenReply:"status?:'queued';text?:string;receiptId:string;windows?:ListeningWindow[]",
  ListeningReport:"complete:boolean;status?:'queued';windows:{windowId:string;measuredWindows?:ListeningWindow[];index:number;count:number;startSeconds:number;endSeconds:number;evaluateStart:number;evaluateEnd:number;status?:'queued';text?:string;receiptId:string}[];missing:{index:number;startSeconds:number;endSeconds:number;error?:string}[];resumeSeconds?:number;error?:string",
  AudioExport:"path:string;stems:string[];version?:{revision:number;headCommit:string};master:MasterMetrics;tracks:TrackMetrics[];targetLufs?:number;peakLimited:boolean;normalizationGainDb:number;renderMs:number;receiptId:string",
  Coverage:"startSample:number;endSample:number;projectEndSample:number;latencySamples:number;outputSamples:number;aligned:boolean;contentComplete:boolean;tailComplete:boolean",
  SoundCapability:"soundKey:string;instrumentId?:string;revision:number;channel:number;controls:number[][];durationMs:number;gapMs:number;tests:{midiVelocity:number;signal:string;quiet:string;inconclusive:string}[];articulation:'unknown';drumMap:'unknown';role:'unknown';keyswitches:'unknown';controllerMapping:'unknown'",
  InstrumentSearch:"total:number; instruments:{id:string;name:string;plugin:string;library?:string;previousTests?:SoundCapability[]}[]; nextCursor?:string;diagnostics?:{message:string}[];receiptId:string",
  InstrumentLoad:"committedVersion:{revision:number};instruments:{id:string;trackId:string;instanceId:string;plugin:string;name?:string;library?:string;profileId?:string;revision:number;timing:LoadTiming;probe?:{status:string;attempts?:number;peakDbfs?:number;onsetMs?:number;pitches:number[];velocity:number;error?:string}}[];receiptId:string",
  VocalRender:"trackId:string;clipId:string;version:{revision:number};changed:boolean;renderSummary:{ready:number;pending:number;failed:number;total:number};phrases:{phraseId:string;status:string;error?:string;audio?:{trackId:string;clipId:string;phraseId:string}}[];wait:{trackId:string;clipId:string;waitFor:string[]};receiptId:string",
  ParameterWriteResult:"ok:boolean;instanceId:string;paramId:number;requestedNormalizedValue:number;observedParameter:ParameterResult['parameters'][number];committedVersion:{revision:number};receiptId:string",
  ParameterBatchResult:"ok:boolean;instanceId:string;observedParameters:ParameterResult['parameters'];committedVersion:{revision:number};receiptId:string",
  ClipIndex:"id:string; name:string; start:number; duration:number; muted:boolean; contentType:string; noteCount?:number",
  TrackResult:"id:string; name:string; type:string; source:any; clips:ClipIndex[]; volumeDb:number; pan:number; muted:boolean; solo:boolean; effects:any[]; sends:any[]; takes?:any[]; input?:any; automation:any[]; outputBusId:string; profileId?:string; color?:string; monitorPath?:any; nextCursor?:string; receiptId:string; version:{revision:number}",
  OverviewResult:"id:string; name:string; branch:string; revision:number; trackCount:number; tracks:(Pick<TrackResult,'id'|'name'|'type'|'source'|'clips'|'volumeDb'|'pan'|'muted'|'solo'> & {clipCount:number; clipsTruncated:boolean;dspCount:number})[]; global:any; master:any; constraints:any; branches:any[]; canUndo:boolean; canRedo:boolean; nextCursor?:string; receiptId:string",
  ProbeResult:"capability:SoundCapability;cached:boolean;soundKey:string;instrumentId?:string;controls:number[][];trackId:string;channel:number;durationMs:number;gapMs:number;loadMs:number;scanMs:number;responses:{pitch:number;velocity:number;peakDbfs:number;baselineDbfs:number;riseDb:number;attempts:number;isolatedRetry:boolean;onsetMs?:number;tailDbfs:number;status:'signal'|'quiet'|'inconclusive'}[];receiptId:string",
  RenderOptions:"windows?:{start:number;end:number}[];start?:number; end?:number; bars?:[number,number]; exact?:boolean; captureAudio?:boolean; stemTrackIds?:string[]; review?:boolean; repeat?:boolean; variants?:unknown[]",
  MasterMetrics:"integratedLufs:number; peakDbfs:number; truePeakDbtp:number; dynamicRangeLu:number; shortTermLufsMax:number; sampleRate:number; durationSeconds:number; stereoCorrelation?:number; skippedPlugins?:string[]",
  TrackMetrics:"id:string; name:string; integratedLufs:number; peakDbfs:number; rmsDbfs:number; dominantFreqHz:number; notes?:number; muted?:boolean; range?:[number,number]",
  RenderResult:"analysis?:{coverage:Coverage;windows?:{startSeconds:number;endSeconds:number;range:{start:number;end:number};seconds:number;peakDbfs:number;truePeakDbtp:number;integratedLufs:number}[];queueMs:number;pluginsMs:number;compileMs:number;vocalsMs:number;engineMs:number};master:MasterMetrics; tracks:TrackMetrics[]; masking:{trackAId:string;trackBId:string;trackAName:string;trackBName:string;freqLowHz:number;freqHighHz:number;severity:number;suggestion:string}[]; spectrum?:{centerHz:number;magnitudeDb:number}[]; waveformPeaks?:number[]; audioRender?:{id:string;seconds:number;name:string;stems:{id:string;name:string;trackId:string}[]}; range?:{start:number;end:number}; receiptId:string; revision?:number; version?:{revision:number}; renderMs:number; comparisons?:any[]; scoreReview?:{notes:number;flaggedClips:number;issues:{trackId:string;clipId:string;samePitchOnsets:number;pastClipEnd:number;noSource:boolean}[]}; otherTelemetry?:any[]",
  ClipResult:"id:string; trackId:string; name:string; type:'midi'|'vocal'|'audio'; start:number; duration:number; notes:Note[]; syllables?:Syllable[]; events?:MidiEvent[]; expressions?:any[]; nextCursor?:string; totalNoteCount:number; returnedNoteCount:number; receiptId:string; content?:any",
  Vibrato:"attackMs?:number;releaseMs?:number;phaseDeg?:number;asymmetry?:number;linkPercent?:number;replacePitch?:boolean;rateHz:number;depthCents:number;delayMs:number",
  Syllable:"noteIds:string[]; text:string; language?:string; pronunciation?:string; phonemes?:{symbol:string;startMs?:number|null;durationPercent?:number}[]; pronunciationLocked?:boolean",
  VocalClipResult:"traces?:VocalTraces; trackId:string; clipId:string; renderSummary:{total:number;ready:number;pending:number;failed:number}; clip:Pick<ClipResult,'id'|'name'|'start'|'duration'|'notes'|'type'> & {syllables:Syllable[];curves:Record<string,unknown>;tuning?:{setup:VocalSetup;regions:VocalRegion[];takes:Record<string,VocalTake>;breaths:Record<string,number>};vibrato:Record<string,Vibrato>}; phrases:any[]; receiptId:string",
  QueryResult:"tracks:{id:string;name:string;clips:{id:string;name:string;start:number;duration:number;notes:Note[]}[]}[];totalNotes:number;nextCursor?:string;receiptId:string",
  ParameterResult:"parameters:{id?:number;index:number;name:string;normalizedValue:number;defaultNormalizedValue:number;text:string;label:string;stepCount:number;isAutomatable:boolean;parameter?:{instanceId:string;paramId:number};automationTarget?:Record<string,unknown>}[];instanceId:string;count:number;nextOffset?:number;receiptId:string",
  VoicesResult:"voices:{name:string;voice:{id:string;backend:string;language:string};supportedLanguages:string[];capabilities:VoiceCapabilities;parameters:string[];languages:any[];availability:string}[];receiptId:string",
  LineOptions: "at?:number;velocity?:number;gate?:number;timing?:number;dynamics?:number",
  Diagnostics:
    "doctor(options?:{review?:any; start?:number;end?:number;ranges?:Record<string,[number,number]>}):{revision:number;issues:any[];parts:any[];edges:any[];masking:any[];measured:boolean}",
  Diagnosis: "diagnose(options:{start:number;end:number;tracks:TrackRef[]}):Promise<any>",
  Timeline:
    "insertBars(inserts:{at:number;count:number}[], options?:{crossing?:'preserve'|'sustain'|'reject';extendSections?:boolean;extendVocals?:boolean}):void",
  Arrangement:
    "addTrack(name:string,preset:string,options?:Partial<Track>):Part; track(ref:TrackRef):Part; section(ref:string|Section):Region; bind(alias:string, ref:TrackRef|null):Part|void; readonly tracksByAlias:Record<string,Part>; edit(tool:string,args:Record<string,unknown>,as?:string):void",
  PartOps:
    "phrase(input:PhraseInput|Phrase):Phrase; fx(...effects:Effect[]):void; appendFx(...effects:Effect[]):void; replaceFx(...effects:Effect[]):void; clearFx():void; removeFx(nodeId:string):void; updateFx(nodeId:string,params:Record<string,unknown>,enabled?:boolean):void; send(bus:TrackRef,gainDb:number,preFader?:boolean):void; automate(target:'volume'|'pan'|'low_pass'|Record<string,unknown>, points:[number,number,('linear'|'hold')?][]):void",
  RegionOps: "readonly bars:Bar[]; eachBar(fn:(bar:Bar)=>void):void",
  Bar: "line(track:TrackRef,rows:LineRow[],options?:LineOptions):Phrase; index:number; number:number; start:number; duration:number; last:boolean; chord?:Harmony; nextChord?:Harmony; bpm:number; meter:{numerator:number;denominator:number}; note(track:TrackRef,pitch:Pitch,at:number,duration:number,velocity:number):Note; stroke(track:TrackRef,pitches:Pitch[],at:number,duration:number,velocity:number,spread?:number):Note[]; pedal(track:TrackRef,at:number,release:number,channel?:number):void; cc(track:TrackRef,cc:number,at:number,value:number,channel?:number):MidiEvent; bend(track:TrackRef,at:number,semitones:number,range?:number,channel?:number):MidiEvent; phrase(track:TrackRef,spec:PhraseInput|Phrase):Phrase",
  Harmony:
    "label:string; quality:string; rootPitchClass:number; start:number; duration:number; root(octave?:number):number; bass(octave?:number):number; voicing(octave?:number,inversion?:number):number[]",
  PhraseInput:
    "at?:number; pitches?:Pitch[]; degrees?:string|Pitch[]; key?:string; octave?:number; steps?:number[]; onsets?:number[]; hold:number; velocity?:number|number[]",
  Phrase:
    "notes:Note[]; transpose(n:number):Phrase; shift(beats:number):Phrase; stretch(factor:number):Phrase; reverse():Phrase; invert(axis:Pitch):Phrase; fit(low:Pitch,high:Pitch):Phrase; replace(index:number,pitch:Pitch):Phrase; repeat(count:number,period:number,interval?:number):Phrase; swing(grid:number,delay:number):Phrase; dynamics(from:number,to:number,accents?:number[]):Phrase; gate(factor:number):Phrase; legato(gap?:number):Phrase; humanize(seed:number,timing?:number,dynamics?:number):Phrase",
  VocalSetup:"speaker?:string;blend?:string;speakerWeights?:Record<string,number>;vocoder?:string;steps?:number;predictionSteps?:number;speedup?:number;depthPermille?:number;splitMs?:number;paddingMs?:number;maxPrerollMs?:number;maxOverlapMs?:number;scorePitch?:boolean;manualVariance?:boolean;intensityPercent?:number;toneOnly?:boolean;seed?:number",
  VocalRegion:"start:number;end:number;parameter:string;mode:'auto'|'absolute'|'offset';points?:{beat:number;value:number}[];fadeMs?:number",
  VocalTake:"endNoteId:string;scope:'pitch'|'variance'|'both';seed:number",
  VoiceCapabilities:"speakers:string[];vocoders:string[];pitch:boolean;predicted:string[];pitchRetake:boolean;varianceRetake:boolean;breath:boolean;predictionSteps:boolean;steps:boolean;speedup:boolean;maxDepthPermille?:number;seeded:boolean",
  VocalTraces:"seconds:number[];predicted:Record<string,number[]>;target:Record<string,number[]>",
  Vocal:
    "syllable(trackId:string,clipId:string,syllable:Syllable):void; vibrato(trackId:string,clipId:string,noteId:string,value:Vibrato|null):void; capabilities(voiceId:string):Promise<VoiceCapabilities & {parameters:string[];languages:string[]}>; traces(trackId:string,clipId:string,phraseId:string,options?:{parameter?:string;maxPoints?:number;startSeconds?:number;endSeconds?:number}):Promise<VocalTraces>; setup(trackId:string,clipId:string,settings:VocalSetup):void; breath(trackId:string,clipId:string,noteId:string,durationMs:number):void; edit(trackId:string,clipId:string,edits:Record<string,unknown>[]):void; paint(trackId:string,clipId:string,region:VocalRegion):void; audition(trackId:string,clipId:string,phraseId:string,noteId:string,take:VocalTake|null,offsetSeconds?:number):Promise<unknown>; retake(trackId:string,clipId:string,noteId:string,take:VocalTake|null):void; line(spec:PhraseInput & {bar?:number;lyrics:string|string[];counts?:number[]}):VocalLine; line(bar:number,lyrics:string|string[],degrees:string|Pitch[],onsets:number[],hold:number):VocalLine; score(destination:Record<string,unknown>,lines:VocalLine[],curves?:Record<string,unknown>):VocalScore; compile(input:VocalScore,options?:{consonantMs?:number}):Promise<{score:VocalScore;adjusted:any[];check:any;dictionaryQueries:number;cachedOrRepeated:number}>; check(score:VocalScore):Promise<any>; submit(score:VocalScore):Track & PartOps; status(tracks:TrackRef[],waitSeconds?:number):Promise<{name:string;ready:number;pending:number;failed:number;failures:unknown[]}[]>",
  VocalLine:
    "transpose(n:number):VocalLine;words(text:string,occurrence?:number):{consonantMs?:number;vowelOffsetMs?:number;breathMs?:number;emphasis?:number};bar?:number;notes:VocalNote[];syllables:{text:string;notes:VocalNote[];pronunciation?:string;pronunciationLocked?:boolean;language?:string;phonemes?:unknown[]}[]",
  VocalScore:
    "destination:Record<string,unknown>; notes:{noteKey:string;pitch:number;start:number;duration:number;velocity:number;vibrato?:Vibrato}[]; lyrics:{type:'syllables';syllables:Record<string,unknown>[]};curves:Record<string,unknown>",
  Mix: "eq(...bands:Band[]):Effect; highpass(freq:number,q?:number):Band; lowpass(freq:number,q?:number):Band; bell(freq:number,gain:number,q?:number):Band; shelf(freq:number,gain:number,q?:number):Band; compressor(thresholdDb:number,ratio:number,attackMs:number,releaseMs:number,makeupDb?:number,kneeDb?:number):Effect; reverb(roomSize:number,preDelayMs:number,damping:number,wet?:number,dry?:number,width?:number):Effect",
  Compose:
    "line(rows:LineRow[],options?:LineOptions):Phrase; degree(n:number|string,octave?:number,key?:string):number; phrase(spec:PhraseInput):Phrase; voicing(pitches:Pitch[],inversion?:number,previous?:Pitch[]):number[]",
  Project:
    "readonly id:string; name:string; readonly revision:number; readonly branch:string; tracks:Track[]; sections:Section[]; tempoMap:{beat:number,bpm:number}[]; timeSignatures:{beat:number,numerator:number,denominator:number}[]; keySignature:{rootPitchClass:number; mode:string}; chords:Record<string,any>[]; master:{volumeDb:number;pan?:number;muted?:boolean;solo?:boolean;readonly dspChain?:any[]}; readonly sampleRate:number; loopRegion?:{start:number,end:number}; readonly constraints:any[]; readonly projectEndBeat?:number; readonly vocals:{status():Promise<VocalStatus>;waitUntilReady(options?:{waitSeconds?:number}):Promise<VocalStatus>}",
  Track:
    "readonly id?:string; name:string; type?:'instrument'|'audio'|'bus'|'vocal'; preset?:string; profileId?:string; color?:string; volumeDb?:number; pan?:number; muted?:boolean; solo?:boolean; outputBusId?:string; clips:Clip[]; readonly source?:any; readonly effects?:any[]; readonly sends?:any[]; readonly automation?:any[]; readonly takes?:any[]; readonly input?:any",
  Clip: "readonly id?:string; type?:'midi'|'audio'|'vocal'; toLocal?(beat:number):number; toProject?(beat:number):number; readonly syllables?:ReadonlyArray<{noteIds:string[],text:string}>; name:string; start:number; duration:number; muted?:boolean; notes:Note[]; events?:MidiEvent[]; expressions?:any[]; readonly content?:any",
  Note: "readonly id?:string; pitch:number; start:number; duration:number; readonly end?:number; readonly projectStart?:number; readonly projectEnd?:number; velocity:number; channel?:number; articulation?:string; humanizeOffsetMs?:number; performance?:any",
  Section: "readonly id?:string; name:string; start:number; duration:number; color?:string",
  Music:
    "pitch(s:string|number):number; pitchHz(note:string|number):number; midiNote(hz:number):number; name(n:number):string; chord(s:string,octave?:number):number[]; scale(s:string,octave?:number):number[]; invert(a:number[],n?:number):number[]; interval(a:string|number,b:string|number):number; voiceLeading(a:number[],b:number[]):number[]; transpose<T extends number|Note>(notes:T[],n:number):T[]; quantize(beat:number,grid:number):number",
  Time: "bar(n:number):number; localBar(n:number,origin:number):number; at(bar:number,beat?:number):number; position(s:string):number; bars(first:number,last:number):{start:number,end:number}; beats(n:number):number; ticks(n:number,ppq?:number):number; fromSeconds(n:number):number; fromMs(n:number):number; toSeconds(beat:number):number; durationSeconds(start:number,beats:number):number; durationBeats(start:number,seconds:number):number",
  Random: "seed(n:number):void; range(a:number,b:number):number",
  Audio:
    "render(args?:RenderOptions):Promise<RenderResult>; review(args?:RenderOptions):Promise<RenderResult>; listen(args:any):Promise<Partial<ListenReply> & {ok?:boolean;error?:string}>; experiment(args:any):Promise<any>; spectrum(samples:ArrayLike<number>):number[]; reviewFull(options?:Listening):Promise<ListeningReport & {mode:string;master:MasterMetrics;audioRender:NonNullable<RenderResult['audioRender']>;receiptId:string}>; compare(a:any,b:any,query?:string,range?:{start:number;end:number},resume?:{order:number[];missing:ListeningReport['missing']}):Promise<ListeningReport & {order:number[];estimatedGainDb:number[];secondsCompared:number}>",
  EditReceipt:"steps?:Record<string,any>[];committedVersion?:{revision:number};failures?:Record<string,any>[];receiptId:string;error?:string",
  ReceiptOutcome:"receiptId:string;tool:string;status:'complete'|'failed'|'denied'|'deferred';result:Record<string,any>;failures:Record<string,any>[]",
  ReceiptPage:"text?:string;value?:unknown;items?:{key:string;path:string;value?:unknown;expandable?:boolean}[];total?:number;nextCursor?:number;error?:string",
  Listening:
    "parallel?:1|2|3; retryWindows?:ListeningReport['missing']; review?:any; range?:{start:number;end:number}; startSeconds?:number; endSeconds?:number; windowSeconds?:number; overlapSeconds?:number; mode?:'blind'|'diagnostic'; query?:string",
  MathTools:
    "mean(x:number[]|Float64Array|Float32Array):number; rms(x:number[]|Float64Array|Float32Array):number; db(amplitude:number):number; gain(db:number):number; lerp(a:number,b:number,t:number):number; clamp(n:number,min:number,max:number):number",
};
export const extras: Record<string, string> = {
  page:"{receiptId,path?,cursor?,fields?} → read archived long output, follow nextCursor. Omit path to list fields.",
  result:"{receiptId:string,tool?:studioMethodName,outcome?:true} outcome:true retrieves failed or successful results and failures; e.g. tool=renderAndAnalyze validates producer and infers the return type → full result object for a session receipt, including previous renders. No repeat host action.",
  performance:"() → systemCpu (0..1), availableMiB, privateMiB, peak (DSP load), totalXruns",
  review:
    "{ start:number, end:number, stemTrackIds?:string[], captureAudio?:boolean } → {master:{peakDbfs,integratedLufs,truePeakDbtp,...},tracks,masking}. audio.render returns full telemetry.",
  experiment:
    "{ start:number, end:number, variants: {name:string, steps:{tool:string,args:object}[]}[] } → compare non-destructive edit previews",
  transaction:
    "{summary:string,steps:{tool:string,args:object,as?:string}[],preview?:boolean} → atomic host edit. Step names use snake_case.",
};
export function methods(tools: ToolSpec[]) {
  return Object.fromEntries(
    tools.filter((t) => !["list_agent_tools"].includes(t.name)).map((t) => [camel(t.name), t]),
  );
}
const sourceMethods = {
  list: "listSources",
  pin: "pinSource",
  unpin: "unpinSource",
  analyze: "analyzeSource",
  transcribe: "transcribeSource",
  search: "findSources",
  native: "nativeSearch",
  fetch: "readSource",
  inspect: "inspectSource",
  insert: "insertFromReference",
};
function scriptSchema(node:any):any {
  if(Array.isArray(node)) return node.map(scriptSchema);
  if(!node || typeof node!=="object") return node;
  return Object.fromEntries(Object.entries(node).map(([k,v])=>{
    if(k==="properties") return [k,Object.fromEntries(Object.entries(v as Row).map(([field,s])=>[camel(field),scriptSchema(s)]))];
    if(k==="required" && Array.isArray(v)) return [k,v.map(camel)];
    return [k,scriptSchema(v)];
  }));
}
function declarationsFor(desktop: boolean) {
  if (desktop) return declarations;
  const external = {
    ...declarations,
    Vocal: declarations.Vocal.replace(/ audition\([^;]+;/, ""),
    Audio: "render(args?:RenderOptions):Promise<RenderResult>; review(args?:RenderOptions):Promise<RenderResult>; spectrum(samples:ArrayLike<number>):number[]",
    RenderOptions: "start?:number;end?:number",
  };
  for (const key of Object.keys(external) as (keyof typeof external)[])
    external[key] = external[key].replace(/\breceiptId:string;?/g, "");
  return external;
}

export function describe(query: string, specs: ToolSpec[], extensions = extras): string | Row {
  const declarations = declarationsFor(!!extensions.result);
  const help = query.toLowerCase().trim();
  if (["units","midi","velocity","automation"].includes(help)) return musicUnits;
  if (["line", "music.line", "bar.line"].includes(help))
    return {
      rows: "[pitch,beats] or [pitch,onset,beats,velocity?], null rests",
      options: declarations.LineOptions,
      example:
        "bar.line('G3',[[null,.5],[69,.5],[72,1]],{gate:.9,dynamics:4}); music.line([[69,0,1,92],[72,1.5,.5]]).transpose(5)",
    };
  const terms = query.trim().split(/[ ,;、]+/);
  if (terms.length > 1 && terms.length <= 5 && terms.every((s) => /^[a-zA-Z]+\.[a-zA-Z]+$/.test(s)))
    return Object.fromEntries(terms.map((s) => [s, describe(s, specs, extensions)]));
  if(help==="project.vocals"||help.startsWith("project.vocals."))return {usage:"await project.vocals.status() or waitUntilReady({waitSeconds:30}), max 300. Inspect complete and summary before delivery.",returns:declarations.VocalStatus,counts:declarations.PhraseCounts};
  if (help === "project.doctor" || help === "doctor") return declarations.Diagnostics;
  if (extensions.experiment && (help === "audio.diagnose" || help === "diagnose"))
    return {
      signature: declarations.Diagnosis,
      usage:
        "Measure mute-one-at-a-time previews. Compare master LUFS and peak changes, inspect masking for each variant. No edits committed.",
    };
  if (help === "history.checkpoint")
    return "await history.checkpoint(name,description?) saves project in place and waits for persisted:true";
  if (help === "project.edit")
    return "Queue a batchable host edit with camelCase arguments in your draft: project.edit('update_mixer',{target:track('G3').id,gainDeltaDb:-2}). Use inspect_api studio.updateMixer for shape.";
  if (extensions.result && (help === "audio.reviewfull" || help === "audio.compare"))
    return {
      options: declarations.Listening,
      usage:
        "await audio.reviewFull({review:r}) uses an existing audio.review({captureAudio:true}) or renders once. Anonymous overlapping windows by default. Diagnostic mode needs query. audio.compare(a,b) randomizes and loudness-matches two captured reviews. For a section use audio.compare(a,b,query,{start,end}) with identical measured windows on both renders. Native status='queued' delivers audio to the next model step. The script gets no verdict text. Resume missing windows only, with the original inputs: audio.reviewFull({review:r,retryWindows:report.missing}) or audio.compare(a,b,query,range,{order:report.order,missing:report.missing}).",
    };
  if (help === "timeline.insertbars")
    return {
      signature: declarations.Timeline,
      usage:
        "One atomic draft on original one-based bars. Extend adjacent sections by default. Split crossing audio first. Preview to see affected counts.",
    };
  if (["track", "section", "project", "music"].includes(help)) {
    const keys = {
      track: ["Track", "PartOps"],
      section: ["Section", "RegionOps"],
      project: ["Project", "Arrangement"],
      music: ["Music", "Compose"],
    }[help]!;
    return keys.map((k) => k + " { " + declarations[k as keyof typeof declarations] + " }").join("\n");
  }
  if (["phrase", "music.phrase", "track.phrase"].includes(help))
    return {
      input: declarations.PhraseInput,
      result: declarations.Phrase,
      example: "phrase({at:0,pitches:[60,64,67],steps:[.5,.5],hold:1,velocity:90}).transpose(2)",
    };
  if (help.startsWith("vocal."))
    return { methods: declarations.Vocal, syllable:declarations.Syllable, vibrato:declarations.Vibrato, setup:declarations.VocalSetup,region:declarations.VocalRegion,take:declarations.VocalTake,capabilities:declarations.VoiceCapabilities,traces:declarations.VocalTraces,input: declarations.PhraseInput, line: declarations.VocalLine };
  if (help === "bar" || help === "bars") return { bar: declarations.Bar, chord: declarations.Harmony };
  if (help.startsWith("track.")) return declarations.PartOps;
  if (help === "mix" || help === "fx" || help.startsWith("mix."))
    return { globals: declarations.Mix, track: declarations.PartOps };
  const multi = query
    .split(/[ ,;、]+/)
    .flatMap((q) =>
      Object.keys(declarations).filter((t) => t.toLowerCase() === q.toLowerCase().replace(/s$/, "")),
    );
  if (multi.length > 1)
    return Object.fromEntries(multi.map((t) => [t, declarations[t as keyof typeof declarations]]));
  const [path, definition] = query.split("#");
  const key =
    path
      .trim()
      .replace(/\[[^\]]*\]/g, "")
      .split(".")
      .at(-1) ?? "";
  const all = methods(specs);
  const names = [...Object.keys(all), ...Object.keys(extensions)];
  const alias: Record<string, string> = {
    inspect: "inspectSource",
    list: "listProjectHistory",
    compare: "compareProjectVersions",
    audition: "auditionProjectVersion",
    import: "importMedia",
    search: "findSources",
    native: "nativeSearch",
    fetch: "readSource",
    insert: "insertFromReference",
    render: "renderAndAnalyze",
  };
  const id = (path === "assets.inspect" ? "inspectAudioMedia" : path.startsWith("sources.") ?
    sourceMethods[key as keyof typeof sourceMethods] : alias[key]) ?? camel(key);
  if (extensions[id]) return results[id]?{usage:extensions[id],returns:declarations.RenderResult,track:declarations.TrackMetrics}:extensions[id];
  if (all[id]) {
    const s = all[id],
      schema = scriptSchema(s.inputSchema) as Row;
    const { $defs, ...root } = schema;
    const target = definition ? $defs?.[definition] : root;
    const ref = "studio." + id + "#";
    if (!target) return { definitions: Object.keys($defs ?? {}), usage: "inspect_api " + ref + "TypeName" };
    const info = JSON.stringify(schema).length < 4200 && !definition ? schema : target;
    if (JSON.stringify(info).length > 4500 && info.oneOf) {
      const choice = info.oneOf.map(
        (c: Row) => c.properties?.type?.const ?? c.properties?.action?.const ?? c.$ref,
      );
      return {
        choice,
        usage: "inspect_api " + ref + (definition ?? "") + "#variant",
        schema: info.oneOf.find((c: Row) =>
          [c.properties?.type?.const, c.properties?.action?.const, c.$ref].includes(
            query.split("#")[2] ?? "",
          ),
        ),
      };
    }
    return {
      method: "studio." + id,
      description: s.description,
      ...(results[id] && {returns:declarations[results[id] as keyof typeof declarations]}),
      ...(id==="renderAndAnalyze" && {track:declarations.TrackMetrics,example:"const r=await audio.render(time.bars(1,4)); print(r.master.integratedLufs,r.tracks.map(t=>[t.name,t.peakDbfs]))"}),
      args: "camelCase keys, enum values unchanged",
      schema: info,
      ...(info !== schema && { usage: "For $refs inspect_api " + ref + "TypeName" }),
    };
  }
  const type = Object.keys(declarations).find(
    (t) => t.toLowerCase() === key.toLowerCase().replace(/s$/, "") || (key === "math" && t === "MathTools"),
  ) as keyof typeof declarations;
  if (type) return type + " { " + declarations[type] + " }";
  if (key === "all") return declarations;
  const matched = names.filter((n) => n.toLowerCase().includes(id.toLowerCase()));
  return {
    types: Object.keys(declarations),
    studio: matched.length ? matched : names,
    sources: Object.entries(sourceMethods)
      .filter(([, method]) => all[method])
      .map(([name]) => name),
    history: all.auditionProjectVersion ? "list, compare, audition, checkpoint(name,description?) saves the project" : "list, compare, checkpoint",
    assets: "inspect, import",
    usage: "inspect_api('studio.methodName') for original argument schema. Values keep enum spelling.",
  };
}
export function environment(methods: string[], signatures?:ReturnType<typeof argumentTypes>) {
  const desktop = signatures?.surface !== "mcp";
  const declarationsText = Object.entries(declarationsFor(desktop))
    .map(([k, v]) => "interface " + k + " { " + v + " }")
    .join("\n");
  const studio = methods.map(m => {
    if(m==="page")return "page(args:{receiptId:string;view?:'issues'|'failures'|'windows'|'printed'|'text';path?:string;cursor?:number;fields?:string[]}):Promise<ReceiptPage>";
    if(m==="result")return "result(args:{receiptId:string;tool?:string;outcome:true}):Promise<ReceiptOutcome>;"+Object.entries(results).filter(([k])=>k!=="review").map(([k,t])=>"result(args:{receiptId:string;tool:'"+k+"' }):Promise<"+t+">").join(";")+";result(args:{receiptId:string}):Promise<Record<string,unknown> & {printed?:any[];failures?:Record<string,any>[]}>";
    if (m === "setVst3Parameter") return m + "(args:InstanceRef & ParameterWrite):Promise<ParameterWriteResult>";
    if (m === "setVst3Parameters") return m + "(args:InstanceRef & {parameters:ParameterWrite[]}):Promise<ParameterBatchResult>";
    const input = m==="review" ? "args?:RenderOptions" : signatures?.methods[m==="transaction"?"applyProjectEdits":m] ??
        (m==="renderAndAnalyze"?"args?:RenderOptions":"args?:Record<string,unknown>");
    return m+"("+input+"):Promise<"+(results[m]??"any")+">";
  }).join(";\n");
  return (
    (signatures?.definitions??"")+"\n"+declarationsText +
    `
type InstanceRef={instanceId:string};
type ParameterWrite={paramId:number;normalizedValue:number};
type TrackRef=string|Track;
declare const midi:{velocityFromNormalized(v:number):number;velocityToNormalized(v:number):number};
declare const timeline:Timeline;
type Pitch=string|number;
type LineRow=[Pitch|null,number]|[Pitch,number,number,number?];
type Part=Track & PartOps;
type Region=Section & RegionOps;
type Band={enabled:boolean;freqHz:number;gainDb:number;q:number;filterType:string};
type Effect={type:string;[key:string]:unknown};

type VocalNote=Omit<Note,"pitch"> & {pitch:Pitch} & {vibrato?:Vibrato};
type MidiEvent={channel:number;beat:number} & ({type:"control_change";cc:number;value:number}|{type:"pitch_bend"|"channel_pressure";value:number}|{type:"poly_pressure";key:number;value:number}|{type:"program_change";program:number});
declare const vocal:Vocal,track:Arrangement["track"],section:Arrangement["section"],degree:Compose["degree"],phrase:Compose["phrase"];
declare const eq:Mix["eq"],bell:Mix["bell"],shelf:Mix["shelf"],highpass:Mix["highpass"],lowpass:Mix["lowpass"],compressor:Mix["compressor"],reverb:Mix["reverb"];
` +
    "\ninterface Studio {" +
    studio +
    "}\n" +
    [
      "const project:Project & Arrangement & Diagnostics, studio:Studio, music:Music & Compose, time:Time, random:Random, math:MathTools, audio:Audio" + (desktop ? " & Diagnosis" : ""),
      "const sources:{" +
        Object.entries(sourceMethods)
          .filter(([, method]) => methods.includes(method))
          .map(([name]) => name + ":StudioFn")
          .join(";") +
        "}, history:{list:StudioFn;compare:StudioFn;" + (desktop ? "audition:StudioFn;" : "") +
        "checkpoint(name:string,description?:string):Promise<any>}, assets:{inspect:StudioFn;import:StudioFn}",
      "function structuredClone<T>(x:T):T",
      "function print(...x:any[]):void",
      "function inspect(value:unknown):void",
      "function table<T extends object>(rows:T[],columns?:(keyof T)[]):void",
    ]
      .map((s) => "declare " + s + ";")
      .join("\n") +
    "\ntype StudioFn=(args?:Record<string,any>)=>Promise<any>;"
  );
}
