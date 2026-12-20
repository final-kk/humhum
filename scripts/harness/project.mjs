import { seedPaths } from "./paths.mjs";
import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { spawn } from 'node:child_process';
import { mkdir, readFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { createInterface } from 'node:readline';

function waitForAddress(child) {
  return new Promise((resolve,reject)=>{
    let log = '';
    const timer = setTimeout(()=>finish(new Error('Daemon failed to bind. '+log.slice(-1400))),20000);
    function finish(error, address) {
      clearTimeout(timer);
      child.stdout.off('data',listen);
      child.stderr.off('data',listen);
      child.off('exit',closed);
      child.off('error',finish);
      if (error) reject(error);
      else resolve(address);
    }
    function closed(code) { finish(new Error('Daemon exited '+code+': '+log.slice(-1400))); }
    function listen(bytes) {
      log += bytes.toString();
      const address = log.match(/listening on gRPC (127\.0\.0\.1:\d+)/)?.[1];
      if (address) finish(undefined,address);
    }
    child.stdout.on('data',listen);
    child.stderr.on('data',listen);
    child.once('error',finish);
    child.once('exit',closed);
  });
}
export function jsonRpc(child) {
  let seq = 0;
  const inflight = new Map();
  const lines = createInterface({input:child.stdout});
  const fail = error => { for (const request of inflight.values()) request.finish(error); };
  child.stderr?.resume();
  child.on('error',fail);
  child.on('exit',code=>fail(new Error('MCP exited '+code)));
  lines.on('line',line=>{
    try {
      const response = JSON.parse(line);
      inflight.get(response.id)?.finish(undefined,response);
    } catch (error) { fail(error); }
  });
  return (method,params,timeout=30000) => new Promise((resolve,reject)=>{
    const id = ++seq;
    const timer = setTimeout(()=>finish(new Error('MCP timeout '+(params?.name ?? method))),timeout);
    function finish(error,response) {
      clearTimeout(timer);
      inflight.delete(id);
      if (error || response?.error) reject(error ?? new Error(JSON.stringify(response.error)));
      else resolve(response.result);
    }
    inflight.set(id,{finish});
    child.stdin.write(JSON.stringify({jsonrpc:'2.0',id,method,params})+'\n',error=>{if(error)finish(error);});
  });
}
export async function withProject(directory, callback, savedProject, plugins = []) {
  await mkdir(directory,{recursive:true});
  await seedPaths(resolve(directory, "daemon-config"), resolve(directory), plugins);
  const exeRoot = resolve(process.env.HUMHUM_SPIKE_BIN ?? 'target/debug');
  const daemon = spawn(resolve(exeRoot,'humhum-daemon.exe'),
    ['--addr','127.0.0.1:0','--http-addr','none','--headless','--no-discovery','--config-dir',resolve(directory,'daemon-config'),
     ...(process.env.HUMHUM_EVAL_APP_ROOT ? ['--app-root', resolve(process.env.HUMHUM_EVAL_APP_ROOT)] : []), ...(savedProject ? ['--project',savedProject] : [])],
    {windowsHide:true,env:{...process.env,RUST_LOG:'info'}});
  let mcp;
  try {
    const address = await waitForAddress(daemon);
    daemon.stdout.resume();
    daemon.stderr.resume();
    mcp = spawn(resolve(exeRoot,'humhum-mcp.exe'),['--addr',address],{windowsHide:true,env:{...process.env,RUST_LOG:'info'}});
    const rpc = jsonRpc(mcp);
    const session = await rpc('initialize',{});
    assert.equal(session.serverInfo.name,'humhum-mcp');
    const call=async (name,args={})=>{
      const timeout = ['export_audio', 'render_and_analyze'].includes(name) ? 900_000
        : ['save_project', 'scan_vst3_plugins', 'find_vocal_voices'].includes(name) ? 300_000 : 30_000;
      const response = await rpc('tools/call',{name,arguments:args},timeout);
      if (response.isError) throw new Error(name+': '+response.content[0].text);
      return JSON.parse(response.content[0].text);
    };
    const working = "working-"+randomUUID();
    call.projectRoot = savedProject ?? resolve(directory,working);
    if (!savedProject) await call("new_project",{name:"验收工程",directory:working});
    else assert((await call("get_workspace")).active,"Could not open the requested test project");
    return await callback(call, address, async () => (await rpc("tools/list", {})).tools);
  } finally { mcp?.kill(); daemon.kill(); }
}
export async function applyMidiExcerpt(call, directory, evidence) {
  assert.equal(evidence.view,'events');
  assert.equal(evidence.start,0);
  assert.equal(evidence.end,8);
  const notes = evidence.tracks.flatMap(track=>track.notes)
    .map(note=>({...note,duration_beats:Math.min(note.duration_beats,8-note.start_beat)}))
    .sort((a,b)=>a.start_beat-b.start_beat||a.pitch-b.pitch);
  assert(notes.length >= 25 && notes.length <= 36,'Expected roughly 32 notes for BWV 846 measures 1–2.');
  assert.deepEqual(notes.slice(0,5).map(note=>note.pitch),[60,64,67,72,76]);
  await call('branch_create',{name:'reference-spike'});
  const branch = await call('branch_switch',{name:'reference-spike'});
  assert.equal(branch.active_branch,'reference-spike');
  const added = await call('add_track',{name:'Bach BWV 846 – source excerpt',kind:'instrument'});
  const trackId = added.track_id;
  const clipStart = 16;
  await call('update_mixer',{target:trackId,solo:true});
  await call('set_global_context',{name:'BWV 846 reference workflow verification'});
  const edit = await call('write_notes',{track_id:trackId,clip_name:'BWV 846 mm. 1–2',clip_start_beat:clipStart,clip_duration_beats:8,notes});
  assert.equal(edit.committed_version.branch,'reference-spike');
  const selector = {track_ids:[trackId],beat_range:{start_beat:clipStart,end_beat:clipStart+8}};
  const checked = await call('query_notes',selector);
  const reopened = checked.tracks.flatMap(track=>track.clips.flatMap(clip=>clip.notes)).sort((a,b)=>a.start_beat-b.start_beat||a.pitch-b.pitch);
  assert.equal(checked.total_notes,notes.length);
  for (const [index,note] of notes.entries()) {
    const actual = reopened[index];
    assert.equal(actual.pitch,note.pitch);
    assert.equal(actual.global_start_beat,clipStart+note.start_beat);
    assert.equal(actual.duration_beats,note.duration_beats);
    assert(Math.abs(actual.velocity-note.velocity)<0.00001);
  }

  const bounce = await call('export_audio',{path:'excerpt.wav',format:'wav24',sample_rate:48000,stems:false,range:{start_beat:clipStart,end_beat:clipStart+8}});
  const wav = resolve(call.projectRoot, bounce.path);
  const bytes = await readFile(wav);
  assert.equal(bytes.subarray(0,4).toString(),'RIFF');
  const data = bytes.indexOf('data',12);
  assert(data >= 0 && bytes.subarray(data+8).some(byte=>byte!==0),'Offline bounce is silent.');
  const project = resolve(directory,'bwv846-reference');
  await call('save_project',{file_path:'bwv846-reference'});
  await call('undo');
  assert.equal((await call('query_notes',selector)).total_notes,0);
  return {source:evidence.url,digest:evidence.digest,evidence_id:evidence.evidence_id,notes:checked.total_notes,trackId,
    committed_version:edit.committed_version,project,wav,wavBytes:bytes.length,undoVerified:true,
    meters:bounce.master ?? bounce.telemetry?.master};
}
