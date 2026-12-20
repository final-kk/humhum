// Runs in the isolated composition realm. Methods never enter project JSON.
(() => {
  const queued = [];
  const bindings = new Map(Object.entries(project.scriptAliases ?? {}));
  delete project.scriptAliases;
  const nativeListen = project.nativeListen === true;
  delete project.nativeListen;
  function number(x, label, min = 0, max = Infinity) {
    if (!Number.isFinite(x) || x < min || x > max) throw Error("Invalid " + label + ": " + x);
    return x;
  }
  function integer(x, label, min, max) {
    if (!Number.isInteger(x)) throw Error("Expected integer " + label);
    return number(x, label, min, max);
  }
  const positive = (x, k) => number(x, k, Number.MIN_VALUE);
  const midi = (p) => integer(music.pitch(p), "pitch", 0, 127);
  const velocity = (v) => integer(v, "velocity", 1, 127);
  const makeNote = (pitch, start, duration, v) => ({
    pitch: midi(pitch),
    start: number(start, "start"),
    duration: positive(duration, "duration"),
    velocity: velocity(v),
  });
  const scaleNames = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
  function degree(d, octave = 4, key) {
    const { rootPitchClass, mode } = project.keySignature ?? {};
    if (!key && rootPitchClass == null) throw Error("Pass key or set project.keySignature");
    const scale = music.scale(key ?? scaleNames[rootPitchClass] + " " + mode, octave);
    const match = /^([b#]?)(-?\d+)$/.exec(String(d));
    if (!match) throw Error("Use degrees like 1, b3, #4 or 9");
    const i = Number(match[2]) - 1,
      n = scale.length;
    return midi(
      scale[((i % n) + n) % n] + 12 * Math.floor(i / n) + (match[1] === "#" ? 1 : match[1] === "b" ? -1 : 0),
    );
  }
  function pitches(spec) {
    if ((spec.degrees == null) === (spec.pitches == null)) throw Error("Provide either pitches or degrees");
    if (spec.pitches) return spec.pitches.map(midi);
    return [...spec.degrees].map((d) => degree(d, spec.octave, spec.key));
  }
  function sequence(spec) {
    const notes = pitches(spec);
    if (!notes.length) throw Error("Empty phrase");
    const { steps, onsets, hold, velocity: v = 90, at = 0 } = spec;
    if ((steps && onsets) || (!steps && !onsets && notes.length > 1))
      throw Error("Choose steps between attacks or explicit onsets");
    if (steps && steps.length !== notes.length - 1) throw Error("Expected pitches.length - 1 steps");
    if (onsets && onsets.length !== notes.length) throw Error("Expected one onset per pitch");
    if (Array.isArray(v) && v.length !== notes.length) throw Error("Expected one velocity per pitch");
    let t = number(at, "at");
    return notes.map((p, i) => {
      if (onsets) t = at + number(onsets[i], "onset");
      const d = i === notes.length - 1 ? hold : steps ? steps[i] : onsets[i + 1] - onsets[i];
      const note = makeNote(p, t, d, Array.isArray(v) ? v[i] : v);
      t += d;
      return note;
    });
  }
  function wrap(notes) {
    return {
      notes,
      transpose(n) {
        return wrap(notes.map((x) => ({ ...x, pitch: midi(x.pitch + n) })));
      },
      invert(axis) {
        const center=midi(axis);
        return wrap(notes.map(x=>({...x,pitch:midi(2*center-midi(x.pitch))})));
      },
      fit(low, high) {
        low=midi(low); high=midi(high);
        return wrap(notes.map(x=>{
          let p=midi(x.pitch);
          if(p<low)p+=12*Math.ceil((low-p)/12);
          if(p>high)p-=12*Math.ceil((p-high)/12);
          if(p<low)throw Error("No octave for "+x.pitch+" inside requested range");
          return {...x,pitch:p};
        }));
      },
      replace(index,pitch){
        integer(index,"note index",0,notes.length-1);
        return wrap(notes.map((x,i)=>({...x,...(i===index&&{pitch:midi(pitch)})})));
      },
      repeat(count,period,interval=0){
        integer(count,"copies",1,256); positive(period,"period");
        if(notes.length*count>65536)throw Error("Split the repeated phrase into sections");
        return wrap(Array.from({length:count},(_,i)=>notes.map(x=>({...x,start:x.start+i*period,pitch:midi(x.pitch+i*interval)}))).flat());
      },
      swing(grid,delay){
        positive(grid,"grid");number(delay,"delay",-grid*.99,grid*.99);
        const origin=notes[0].start;
        return wrap(notes.map(x=>{
          const cell=(x.start-origin)/grid;
          return {...x,start:x.start+(Math.abs(cell-Math.round(cell))<1e-7 && Math.round(cell)%2!==0?delay:0)};
        }));
      },
      dynamics(from,to,accents=[0]){
        velocity(from);velocity(to);
        if(!accents.length)throw Error("Empty accents");
        return wrap(notes.map((x,i)=>({...x,velocity:velocity(Math.min(127,Math.max(1,Math.round(from+(to-from)*i/Math.max(1,notes.length-1)+accents[i%accents.length]))))})));
      },
      gate(factor){
        positive(factor,"gate");
        return wrap(notes.map(x=>({...x,duration:x.duration*factor})));
      },
      legato(gap=0){
        number(gap,"gap");
        return wrap(notes.map((x,i)=>({...x,duration:i+1===notes.length?x.duration:positive(notes[i+1].start-x.start-gap,"monophonic gap")})));
      },
      humanize(seed,timing=.01,dynamics=3){
        integer(seed,"seed",0,4294967295);number(timing,"timing");number(dynamics,"dynamics");
        const jitter=()=>((seed=(Math.imul(seed,1664525)+1013904223)>>>0)/2147483648-1);
        return wrap(notes.map(x=>({...x,start:Math.max(0,x.start+jitter()*timing),velocity:Math.max(1,Math.min(127,Math.round(x.velocity+jitter()*dynamics)))})));
      },
      shift(n) {
        return wrap(notes.map((x) => ({ ...x, start: number(x.start + n, "shifted start") })));
      },
      stretch(factor) {
        positive(factor, "stretch factor");
        const origin = Math.min(...notes.map((x) => x.start));
        return wrap(
          notes.map((x) => ({
            ...x,
            start: origin + (x.start - origin) * factor,
            duration: x.duration * factor,
          })),
        );
      },
      reverse() {
        const end = Math.max(...notes.map((x) => x.start + x.duration));
        const start = Math.min(...notes.map((x) => x.start));
        return wrap(
          notes
            .map((x) => ({ ...x, start: start + (end - (x.start + x.duration)) }))
            .sort((a, b) => a.start - b.start),
        );
      },
    };
  }
  const phrase = (spec) => wrap(sequence(spec));
  function melody(rows, { velocity: v = 90, at = 0, gate = 1, timing = 0, dynamics = 0 } = {}) {
    let cursor = number(at, "at");
    positive(gate, "gate");
    number(timing, "timing");
    number(dynamics, "dynamics");
    const notes = [];
    for (const row of rows) {
      if (!Array.isArray(row) || row.length < 2 || row.length > 4)
        throw Error("Use [pitch, beats] or [pitch, onset, beats, velocity?]");
      const [p, a, b, level = v] = row;
      const start = row.length === 2 ? cursor : at + number(a, "onset");
      const length = positive(row.length === 2 ? a : b, "length");
      cursor = start + length;
      if (p === null) continue;
      const onset = timing ? Math.max(0, start + random.range(-timing, timing)) : start;
      const strength = dynamics
        ? Math.min(127, Math.max(1, Math.round(velocity(level) + random.range(-dynamics, dynamics))))
        : level;
      notes.push(makeNote(p, onset, length * gate, strength));
    }
    if (!notes.length) throw Error("A melody needs at least one sounding note");
    return wrap(notes);
  }
  function lookup(items, ref, kind) {
    if (typeof ref === "object" && items.includes(ref)) return ref;
    const exact = items.filter((x) => x.id === ref || x.name === ref);
    const found = exact.length ? exact : items.filter((x) => x.name.split(/\s+/)[0] === ref);
    if (found.length !== 1) throw Error((found.length ? "Ambiguous " : "Missing ") + kind + " " + ref);
    return found[0];
  }
  const methods = (obj, api) => {
    for (const [k, v] of Object.entries(api)) Object.defineProperty(obj, k, { value: v, configurable: true });
    return obj;
  };
  for (const t of project.tracks ?? []) for (const clip of t.clips ?? []) {
    methods(clip, {
      toLocal: (beat) => beat - clip.start,
      toProject: (beat) => clip.start + beat,
    });
    for (const n of clip.notes ?? []) Object.defineProperties(n, {
      end: { get: () => n.start + n.duration },
      projectStart: { get: () => clip.start + n.start },
      projectEnd: { get: () => clip.start + n.start + n.duration },
    });
  }
  const byRef = (ref) => {
    if (bindings.has(ref)) {
      const row = project.tracks.find((t) => t.id === bindings.get(ref));
      if (!row) throw Error("Stale alias " + ref + "; rebind or unbind it");
      return row;
    }
    return lookup(project.tracks, ref, "track");
  };
  const bySection = new WeakMap();
  function part(t, scope) {
    if (t.type && t.type !== "instrument") throw Error("Expected instrument track");
    if (!bySection.has(scope)) bySection.set(scope, new Map());
    const clips = bySection.get(scope);
    if (!clips.has(t)) {
      const c = {
        name: t.name + " · " + scope.name,
        start: scope.start,
        duration: scope.duration,
        notes: [],
        events: [],
      };
      t.clips.push(c);
      clips.set(t, c);
    }
    return clips.get(t);
  }
  function addNote(c, n) {
    c.notes.push(n);
    c.duration = Math.max(c.duration, n.start + n.duration);
    return n;
  }
  function addEvent(c, event) {
    integer(event.channel, "channel", 1, 16);
    number(event.beat, "event beat", 0, c.duration);
    c.events.push(event);
    c.events.sort((a, b) => a.beat - b.beat);
    return event;
  }
  function writer(getClip, offset) {
    const note = (ref, p, at, d, v) => addNote(getClip(byRef(ref)), makeNote(p, offset + at, d, v));
    return {
      note,
      line(ref, rows, options) {
        return this.phrase(ref, melody(rows, options));
      },
      stroke(ref, ps, at, d, v, spread = 0.018) {
        number(spread, "spread");
        return ps.map((p, i) => note(ref, p, at + i * spread, d - i * spread, v));
      },
      pedal(ref,at,release,channel=1){
        if(release<=at)throw Error("Pedal release must follow press");
        this.cc(ref,64,at,127,channel);this.cc(ref,64,release,0,channel);
      },
      cc(ref, cc, at, value, channel = 1) {
        return addEvent(getClip(byRef(ref)), {
          type: "control_change",
          channel,
          beat: offset + at,
          cc: integer(cc, "CC", 0, 127),
          value: integer(value, "CC value", 0, 127),
        });
      },
      bend(ref, at, semitones, range = 2, channel = 1) {
        positive(range, "bend range");
        const ratio = number(semitones, "bend semitones", -range, range) / range;
        return addEvent(getClip(byRef(ref)), {
          type: "pitch_bend",
          channel,
          beat: offset + at,
          value: 8192 + Math.round(ratio * (ratio > 0 ? 8191 : 8192)),
        });
      },
      phrase(ref, spec) {
        const c = getClip(byRef(ref));
        const group = ("notes" in spec ? spec : phrase(spec)).shift(offset);
        for (const n of group.notes) addNote(c, n);
        return group;
      },
    };
  }
  function track(ref) {
    const t = byRef(ref);
    const queue = (op) => queued.push({ ...op, track: t });
    return methods(t, {
      phrase(spec) {
        const group = ("notes" in spec ? spec : phrase(spec)).shift(0);
        const at = Math.min(...group.notes.map((n) => n.start));
        const local = group.shift(-at);
        const clip = part(t, { name: "Phrase", start: at, duration: 0 });
        for (const n of local.notes) addNote(clip, n);
        return local;
      },
      fx(...effects) {
        for (const effect of effects) queue({ kind: "fx", effect });
      },
      appendFx(...effects) { this.fx(...effects); },
      replaceFx(...effects) {
        for (let i=queued.length-1;i>=0;i--)
          if (queued[i].track===t && ["fx","removeFx","updateFx"].includes(queued[i].kind)) queued.splice(i,1);
        for (const node of t.effects ?? []) queue({kind:"removeFx",nodeId:node.id});
        this.fx(...effects);
      },
      clearFx() { this.replaceFx(); },
      removeFx(nodeId) {
        if (!t.effects?.some(e=>e.id===nodeId)) throw Error("Unknown effect node "+nodeId);
        queue({kind:"removeFx",nodeId});
      },
      updateFx(nodeId,params,enabled) {
        if (!t.effects?.some(e=>e.id===nodeId)) throw Error("Unknown effect node "+nodeId);
        queue({kind:"updateFx",nodeId,params,enabled});
      },
      send(bus, gain, pre = false) {
        queue({ kind: "send", bus: byRef(bus), gain, pre });
      },
      automate(target, points) {
        queue({
          kind: "automation",
          target: typeof target === "string" ? { type: target } : target,
          points: points.map(([beat, value, interpolation = "linear"]) => ({ beat, value, interpolation })),
        });
      },
    });
  }
  function bind(name, ref) {
    if (!/^[A-Za-z][A-Za-z0-9_]*$/.test(name) || name in Object.prototype) throw Error("Invalid alias");
    if (ref === null) {
      bindings.delete(name);
      return;
    }
    const t = lookup(project.tracks, ref, "track");
    if (!t.id) throw Error("Bind persisted aliases after the new track commits");
    bindings.set(name, t.id);
    return track(name);
  }
  function chordAt(c) {
    if (!c) return;
    const name =
      scaleNames[c.rootPitchClass] +
      ({ major: "", minor: "m", min7: "m7", dom7: "7" }[c.quality] ?? c.quality);
    return {
      ...c,
      root: (o = 3) => midi(scaleNames[c.rootPitchClass] + o),
      bass: (o = 3) => midi(scaleNames[c.bassPitchClass ?? c.rootPitchClass] + o),
      voicing: (o = 3, n = 0) => music.invert(music.chord(name, o), n),
    };
  }
  function bars(scope) {
    const start = number(scope.start, "section start");
    const end = start + positive(scope.duration, "section length");
    const result = [];
    const chords = [...project.chords].sort((a, b) => a.start - b.start);
    let lo = 1,
      hi = 2;
    while (time.bar(hi) <= start) {
      lo = hi;
      hi *= 2;
    }
    while (hi - lo > 1) {
      const mid = Math.floor((lo + hi) / 2);
      if (time.bar(mid) <= start) lo = mid;
      else hi = mid;
    }
    for (let i = lo; time.bar(i) < end; i++) {
      const a = Math.max(start, time.bar(i)),
        b = Math.min(end, time.bar(i + 1));
      const chord = chords.find((x) => x.start <= a && x.start + x.duration > a);
      const nextChord = chords.find((x) => x.start > a);
      result.push({
        index: result.length,
        number: i,
        start: a,
        duration: b - a,
        last: b === end,
        chord: chordAt(chord),
        nextChord: chordAt(nextChord),
        meter: project.timeSignatures.filter((x) => x.beat <= a).at(-1),
        bpm: project.tempoMap.filter((x) => x.beat <= a).at(-1)?.bpm,
        ...writer((t) => part(t, scope), a - start),
      });
    }
    return result;
  }
  function section(ref) {
    const s = lookup(project.sections, ref, "section");
    Object.defineProperty(s, "bars", { get: () => bars(s), configurable: true });
    return methods(s, { eachBar: (fn) => bars(s).forEach(fn) });
  }
  function doctor(options = {}) {
    const {
      review,
      start = review?.range?.start ?? 0,
      end = review?.range?.end ?? Infinity,
    } = options;
    if (!(end > start)) throw Error("Invalid review interval");
    const issues = [],
      parts = [],
      edges = [];
    const sections = [...project.sections].sort((a, b) => a.start - b.start);
    const solo = project.tracks.filter((t) => t.solo).map((t) => t.name);
    if (review?.revision !== undefined && review.revision !== project.revision)
      throw Error("Review belongs to a different revision");
    const measurements = new Map((review?.tracks ?? []).map((m) => [m.id, m]));
    // Report only interior gaps containing attacks. Silence and an unmarked intro
    // aren't evidence for a particular missing chord.
    const gaps = [];
    let covered;
    for (const chord of [...(project.chords ?? [])].sort((a,b)=>a.start-b.start)) {
      if (covered !== undefined && Math.min(end,chord.start) > Math.max(start,covered)+1e-6)
        gaps.push({type:"chordMarkerGap",start:Math.max(start,covered),end:Math.min(end,chord.start),tracks:[]});
      covered=Math.max(covered ?? 0,chord.start+chord.duration);
    }
    for (const t of project.tracks) {
      const clips = t.clips.filter((c) => !c.muted && c.start < end && c.start + c.duration > start);
      const notes = clips
        .flatMap((c) =>
          c.notes.map((n) => ({
            pitch: n.pitch,
            start: c.start + n.start,
            end: c.start + n.start + n.duration,
            clip: c.name,
          })),
        )
        .filter((n) => n.end > start && n.start < end)
        .sort((a, b) => a.start - b.start);
      if (!t.muted && (!solo.length || t.solo)) {
        let i=0;
        for (const gap of gaps) {
          while (i<notes.length && notes[i].start<gap.start) i++;
          if(i<notes.length && notes[i].start<gap.end) gap.tracks.push(t.id);
        }
      }
      const tag = { track: t.name, id: t.id };
      const m = measurements.get(t.id);
      let lo = 128,
        hi = -1,
        leap = 0;
      const active = new Map();
      for (const [i, n] of notes.entries()) {
        lo = Math.min(lo, n.pitch);
        hi = Math.max(hi, n.pitch);
        if (i && notes[i - 1].end <= n.start + 1e-6)
          leap = Math.max(leap, Math.abs(n.pitch - notes[i - 1].pitch));
        if ((active.get(n.pitch) ?? 0) > n.start + 1e-6)
          issues.push({ ...tag, type: "overlappingPitch", pitch: n.pitch, beat: n.start, clip: n.clip });
        active.set(n.pitch, Math.max(active.get(n.pitch) ?? 0, n.end));
      }
      const expected = notes.length || clips.some((c) => c.type === "audio");
      if (expected && (t.muted || (solo.length && !t.solo)))
        issues.push({ ...tag, type: "checkMonitoring", muted: t.muted, solo });
      if (expected && m?.peakDbfs <= -80)
        issues.push({
          ...tag,
          type: "quietWithEvents",
          peakDbfs: m.peakDbfs,
          output: t.outputBusId,
          muted: t.muted,
        });
      if (expected && review && m?.peakDbfs == null) issues.push({ ...tag, type: "unmeasured" });
      for (const lane of t.automation ?? []) {
        const points = lane.points ?? [];
        if (points.length && project.projectEndBeat != null && points.at(-1).beat > project.projectEndBeat)
          issues.push({ ...tag, type: "automationBeyondEnd", target: lane.target, beat: points.at(-1).beat });
      }
      const range = notes.length ? [lo, hi] : null;
      const expectedRange = options.ranges?.[t.id] ?? options.ranges?.[t.name];
      if (range && expectedRange && (lo < expectedRange[0] || hi > expectedRange[1]))
        issues.push({ ...tag, type: "outsideRange", range, expectedRange });
      parts.push({ ...tag, notes: notes.length, range, largestSequentialLeap: leap, peakDbfs: m?.peakDbfs });
      for (const s of sections) {
        const beat = s.start;
        if (beat <= start || beat >= end) continue;
        const cross = notes.filter((n) => n.start < beat && n.end > beat + 1e-6);
        if (cross.length)
          edges.push({
            ...tag,
            into: s.name,
            beat,
            held: cross.map((n) => n.pitch),
            release: Math.max(...cross.map((n) => n.end)),
          });
      }
    }
    for(const gap of gaps) if(gap.tracks.length) issues.push(gap);
    if (review?.master?.truePeakDbtp > 0)
      issues.push({ type: "overFullScale", dbtp: review.master.truePeakDbtp });
    for (const plugin of review?.master?.skippedPlugins ?? []) issues.push({ type: "skippedPlugin", plugin });
    return {
      revision: project.revision,
      issues,
      parts,
      edges,
      masking: review?.masking ?? [],
      measured: !!review,
    };
  }
  methods(project, {
    track,
    section,
    bind,
    doctor,
    addTrack(name, preset, options = {}) {
      const t = { ...options, name, preset, clips: options.clips ?? [] };
      project.tracks.push(t);
      return track(t);
    },
    edit(tool, args, as) {
      if (!/^[a-z][a-z_0-9]*$/.test(tool) || !args || typeof args !== "object" || Array.isArray(args))
        throw Error("Provide host step name and arguments");
      queued.push({ kind: "edit", tool, args, as });
    },
  });
  Object.defineProperty(project, "tracksByAlias", {
    get: () => Object.fromEntries([...bindings.keys()].map((k) => [k, track(k)])),
  });
  const band = (filterType, freqHz, gainDb = 0, q = 0.707) => ({
    enabled: true,
    filterType,
    freqHz,
    gainDb,
    q,
  });
  const mix = {
    bell: (f, g, q = 1) => band("bell", f, g, q),
    highpass: (f, q) => band("high_pass", f, 0, q),
    lowpass: (f, q) => band("low_pass", f, 0, q),
    shelf: (f, g, q) => band("high_shelf", f, g, q),
    eq(...bands) {
      if (!bands.length || bands.length > 4) throw Error("EQ accepts 1–4 bands");
      while (bands.length < 4) bands.push({ ...band("bell", 1000), enabled: false });
      return { type: "parametric_eq", bands };
    },
    compressor: (thresholdDb, ratio, attackMs, releaseMs, makeupDb = 0, kneeDb = 5) => ({
      type: "compressor",
      thresholdDb,
      ratio,
      attackMs,
      releaseMs,
      makeupDb,
      kneeDb,
    }),
    reverb: (roomSize, preDelayMs, damping, wet = 1, dry = 0, width = 1) => ({
      type: "reverb",
      roomSize,
      preDelayMs,
      damping,
      wet,
      dry,
      width,
    }),
  };
  function line(input, lyrics, degrees, onsets, hold) {
    const spec = typeof input === "number" ? { bar: input, lyrics, degrees, onsets, hold } : input;
    if (spec.bar != null && spec.at != null) throw Error("Use clip-local at or a one-based local bar");
    const notes = sequence({ ...spec, at: spec.bar != null ? time.bar(spec.bar) : spec.at });
    const text = typeof spec.lyrics==="string"?[...spec.lyrics].filter(x=>!/[\s，。、！？；：,.!?;:]/u.test(x)):[...spec.lyrics];
    const counts = spec.counts ?? text.map(() => 1);
    if (
      counts.length !== text.length ||
      counts.reduce((s, n) => s + integer(n, "syllable length", 1, notes.length), 0) !== notes.length
    )
      throw Error("Provide one lyric per note or counts for melismas");
    let first = 0;
    const syllables = text.map((word, i) => {
      const group = notes.slice(first, first + counts[i]);
      first += group.length;
      return { text: word, notes: group };
    });
    return { notes, syllables, bar: spec.bar,
      transpose(n){
        const next=notes.map(x=>midi(midi(x.pitch)+n));
        notes.forEach((x,i)=>{x.pitch=next[i]});
        return this;
      },
      words(text,occurrence){
        const matches=[];
        for(let i=0;i<syllables.length;i++){
          let s="";
          for(let j=i;j<syllables.length&&s.length<text.length;j++){
            s+=syllables[j].text;
            if(s===text)matches.push(syllables.slice(i,j+1));
          }
        }
        if(!matches.length||matches.length>1&&occurrence==null)throw Error("Unknown or repeated lyric. Supply a 1-based occurrence for "+text);
        const group=matches[integer(occurrence??1,"occurrence",1,matches.length)-1];
        const control={};
        for(const key of ["consonantMs","vowelOffsetMs","emphasis","breathMs"])Object.defineProperty(control,key,{
          set(value){for(const word of group)(word.timing??={})[key]=value}
        });
        return control;
      }
    };
  }
  function score(destination, lines, curves = {}) {
    const notes = [],
      syllables = [],controls=[];
    const replaced =
      destination.type === "replace_clip"
        ? byRef(destination.trackId).clips.find((c) => c.id === destination.clipId)
        : undefined;
    if (destination.type === "replace_clip" && !replaced) throw Error("Unknown vocal clip to replace");
    const origin = number(replaced?.start ?? destination.start, "vocal clip start");
    const duration = positive(replaced?.duration ?? destination.duration, "vocal clip duration");
    let end = 0;
    for (const line of lines) {
      const shift = line.bar == null ? 0 : time.localBar(line.bar, origin) - time.bar(line.bar);
      for (const { notes: group,timing, ...syllable } of line.syllables) {
        const noteKeys = [];
        for (const n of group) {
          const onset = number(n.start + shift, "vocal onset");
          if (onset < end - 1e-8) throw Error("Overlapping vocal note at " + onset);
          if (noteKeys.length && Math.abs(onset - end) > 1e-8)
            throw Error("Non-touching melisma: " + syllable.text);
          const start = noteKeys.length ? end : onset;
          const noteKey = "n" + notes.length;
          noteKeys.push(noteKey);
          notes.push({
            noteKey,
            pitch: midi(n.pitch),
            start,
            duration: positive(n.duration, "duration"),
            velocity: velocity(n.velocity),
            vibrato: n.vibrato,
          });
          end = start + n.duration;
        }
        syllables.push({ ...syllable, noteKeys });
        if(timing)controls.push({noteKey:noteKeys[0],...timing});
      }
    }
    if (!notes.length || end > duration + 1e-8) throw Error("Empty or out-of-range vocal score");
    const score={ destination, notes, lyrics: { type: "syllables", syllables }, curves };
    if(controls.length)score.controls=controls;
    return score;
  }
  const vocal = {
    async capabilities(voiceId) {
      const v=(await studio.findVocalVoices({scope:"installed"})).voices.find(v=>v.voice.id===voiceId);
      if(!v)throw Error("Unknown installed singer "+voiceId);
      return {parameters:v.parameters, languages:v.supportedLanguages, ...v.capabilities};
    },
    async traces(trackId,clipId,phraseId,options={}) {
      const r=await studio.getVocalClip({trackId,clipId,traces:{...options,phraseId}});
      return r.traces;
    },
    edit(trackId,clipId,edits) {
      if(!edits.length)throw Error("Empty vocal edit");
      project.edit("edit_vocal_score",{trackId,clipId,edits});
    },
    syllable(trackId,clipId,syllable) {
      vocal.edit(trackId,clipId,[{type:"set_syllable",syllable}]);
    },
    vibrato(trackId,clipId,noteId,value) {
      vocal.edit(trackId,clipId,[{type:"set_vibrato",noteId,value}]);
    },
    setup(trackId,clipId,setup) {
      vocal.edit(trackId,clipId,[{type:"set_setup",setup}]);
    },
    breath(trackId,clipId,noteId,durationMs) {
      vocal.edit(trackId,clipId,[{type:"set_breath",noteId,durationMs}]);
    },
    paint(trackId,clipId,region) {
      vocal.edit(trackId,clipId,[{type:"paint",region}]);
    },
    audition(trackId,clipId,phraseId,noteId,take,offsetSeconds=0) {
      return studio.auditionVocal({trackId,clipId,phraseId,offsetSeconds,candidate:{noteId,take}});
    },
    retake(trackId,clipId,noteId,take) {
      vocal.edit(trackId,clipId,[{type:"set_take",noteId,take}]);
    },
    line,
    score,
    async compile(input,options={}){
      const {controls,...score}=input;
      const result=await studio.compileVocalPhrase({score,controls,...options});
      if(!result.score||result.check?.failureCount)throw Error("Vocal preflight: "+JSON.stringify(result.issues??result.check?.failures));
      return result;
    },
    check: (spec) => studio.checkVocalScore(spec),
    async status(refs, waitSeconds = 0) {
      const state = await studio.vocalStatus({ waitSeconds });
      return refs.map((ref) => {
        const t = track(ref);
        const counts = {
          name: t.name,
          ready: 0,
          failed: 0,
          pending: 0,
          failures: state.failures.filter((f) => f.trackId === t.id),
        };
        for (const c of state.clips.filter((c) => c.trackId === t.id))
          for (const key of ["ready", "failed", "pending"]) counts[key] += c.summary[key];
        return counts;
      });
    },
    submit(spec) {
      if(spec.controls)throw Error("Use (await vocal.compile(score)).score before submitting word timing");
      const d=spec.destination;
      if (d.type==="new_track") {
        const t={name:d.trackName,type:"vocal",clips:[]};
        project.tracks.push(t);
        queued.push({kind:"vocalTrack",track:t,spec});
        return track(t);
      }
      queued.push({ kind: "vocal", spec });
      if(project.tracks.some(t=>t.id===d.trackId)) return track(d.trackId);
    },
  };
  function voicing(pitches,inversion=0,previous){
    if(!pitches.length)throw Error("Empty chord");
    const chord=pitches.map(midi).sort((a,b)=>a-b);
    integer(inversion,"inversion",0,chord.length-1);
    for(let i=0;i<inversion;i++){
      let p=chord.shift();
      while(p<=chord.at(-1))p+=12;
      chord.push(midi(p));
    }
    if(!previous)return chord;
    if(previous.length!==chord.length)throw Error("Match the number of voices");
    const prior=previous.map(midi);
    let paths=[{p:[],cost:0}];
    for(const [i,note] of chord.entries()){
      const next=[];
      for(let note2=note%12;note2<=127;note2+=12){
        const best=paths.filter(x=>!x.p.length||x.p.at(-1)<note2).sort((a,b)=>a.cost-b.cost)[0];
        if(best)next.push({p:[...best.p,note2],cost:best.cost+Math.abs(note2-prior[i])});
      }
      paths=next;
    }
    if(!paths.length)throw Error("Cannot voice this chord in MIDI range");
    return paths.sort((a,b)=>a.cost-b.cost)[0].p;
  }
  Object.assign(music, { degree, phrase, line: melody,voicing });
  Object.assign(globalThis, {
    midi: {
      velocityFromNormalized: (v) => Math.max(1, Math.round(number(v, "normalized velocity", 0, 1) * 127)),
      velocityToNormalized: (v) => velocity(v) / 127,
    },
  });
  const timeline = {
    insertBars(inserts, { crossing = "preserve", extendSections = true, extendVocals = false } = {}) {
      if (queued.some((x) => x.kind === "insertBars"))
        throw Error("Specify all original bar positions in one insertBars call");
      queued.push({ kind: "insertBars", inserts, crossing, extendSections, extendVocals });
    },
  };
  Object.defineProperty(project, "vocals", {
    value: {
      status: () => studio.vocalStatus({ waitSeconds: 0 }),
      waitUntilReady: async ({ waitSeconds = 30 } = {}) => {
        integer(waitSeconds, "waitSeconds", 0, 300);
        let state;
        do {
          const slice = Math.min(30, waitSeconds);
          const next = await studio.vocalStatus({ waitSeconds: slice });
          if (
            next.version.revision !== project.revision ||
            (state && next.version.sequence !== state.version.sequence)
          )
            throw Error("Project changed during vocal wait");
          state = next;
          waitSeconds -= slice;
        } while (state.summary.pending && !state.summary.failed && waitSeconds > 0);
        return state;
      },
    },
  });
  Object.assign(globalThis, { vocal, timeline });
  audio.diagnose = async ({ start, end, tracks }) => {
    if (!tracks?.length || !(end > start)) throw Error("Provide a range and tracks to remove one at a time");
    const variants = tracks.map((ref) => {
      const t = byRef(ref);
      if (!t.id || t.muted) throw Error("Choose committed, unmuted tracks");
      return { name: t.name, steps: [{ tool: "update_mixer", args: { target: t.id, muted: true } }] };
    });
    return audio.experiment({ start, end, variants });
  };
  const blindQuery =
    "独立听写能辨认的歌词，标出听不清的字与时间。描述乐句发展、声部进出、收尾和段落衔接；只报告实际听到的现象，明确不确定性。";
  async function listenWindows(reviews, options, query) {
    if (!studio.listen) throw Error("Listening needs native audio input or a configured listening model");
    const samples = reviews.map((r) => {
      if (!r?.audioRender?.id || !r?.master) throw Error("Use captured audio.review results");
      return {
        id: r.audioRender.id,
        seconds: positive(r.interval?.seconds ?? r.audioRender.seconds, "render duration"),
        offset: r.interval?.startSeconds,
        rate: positive(r.master.sampleRate, "sample rate"),
      };
    });
    const length = Math.min(...samples.map((s) => s.seconds));
    const end = positive(options.endSeconds ?? length, "endSeconds");
    if (end > length) throw Error("Listen window exceeds audio duration");
    const start = number(options.startSeconds ?? 0, "startSeconds", 0, end);
    if (start >= end) throw Error("Empty listening interval");
    // Each approved request uses 16-bit PCM, at most stereo, plus WAV and JSON framing.
    const pcmBudget = 13_400_000;
    const bytesPerSecond = samples.reduce((n, s) => n + 4 * s.rate, 0);
    const width = Math.min(positive(options.windowSeconds ?? 48, "windowSeconds"), pcmBudget / bytesPerSecond);
    const overlap = number(options.overlapSeconds ?? Math.min(3, width * 0.1), "overlapSeconds");
    if (width - overlap < 0.1) throw Error("Advance each window by at least 0.1s");
    const spans = [];
    for (let a = start; a < end; a += width - overlap) {
      const b = Math.min(end, a + width);
      spans.push({ startSeconds: a, endSeconds: b });
      if (b === end) break;
    }
    const windows = [],
      missing = [];
    const run = async ({ startSeconds: a, endSeconds: b }, i) => {
      const evaluateStart = i === 0 ? a : a + overlap / 2;
      const evaluateEnd = i === spans.length - 1 ? b : b - overlap / 2;
      const request = samples.map((s, j) => ({
        id: s.id,
        index: j + 1,
        startSeconds: a + (s.offset || 0),
        endSeconds: b + (s.offset || 0),
        gainDb: 0,
      }));
      const position = {
        windowIndex: i + 1,
        windowCount: spans.length,
        contextBeforeSeconds: evaluateStart - a,
        contextAfterSeconds: b - evaluateEnd,
        evaluateStartSeconds: evaluateStart - a,
        evaluateEndSeconds: evaluateEnd - a,
      };
      const annotation =
        "窗口 " +
        (i + 1) +
        "/" +
        spans.length +
        "。只评价窗口内 evaluateStartSeconds 到 evaluateEndSeconds，重叠边缘只作上下文。按窗口内秒数标出证据、置信度及待复核问题。" +
        JSON.stringify(position);
      const result = await studio.listen({ query: query + "\n" + annotation, blind: true, samples: request });
      const queued = result?.status === "queued";
      if (!queued && !result?.text?.trim()) throw Error("Empty listening result");
      return {
        index: i + 1,
        windowId: samples.map(s => s.id).join("+") + "/" + a + "-" + b,
        count: spans.length,
        startSeconds: a,
        endSeconds: b,
        evaluateStart,
        evaluateEnd,
        ...(queued ? { status: "queued" } : { text: result.text }),
        measuredWindows:result.windows,
        receiptId: result.receiptId,
      };
    };
    const pending = spans.map((span, index) => ({ ...span, index: index + 1 }));
    if (options.retryWindows !== undefined) {
      if (!Array.isArray(options.retryWindows) || !options.retryWindows.length)
        throw Error("Use missing windows from the previous report");
      // Printed receipts expose five decimals. Match their bounds, then use the original sample times.
      const matches = (time, projected) => Number.isFinite(projected) &&
        Math.abs(time - projected) <= 0.000005 + Number.EPSILON * Math.abs(time);
      const selected = options.retryWindows.map((w) =>
        pending.find((x) => matches(x.startSeconds, w.startSeconds) && matches(x.endSeconds, w.endSeconds)),
      );
      if (selected.includes(undefined) || new Set(selected).size !== selected.length)
        throw Error("Use the same render and window settings to retry");
      pending.splice(0, pending.length, ...selected.sort((a, b) => a.index - b.index));
    }
    const parallel = integer(options.parallel ?? 3, "parallel", 1, 3);
    // All native windows share the next model request, including both sides of every comparison.
    let count = pending.length;
    if (nativeListen) {
      let remaining = pcmBudget;
      count = 0;
      for (const span of pending) {
        remaining -= Math.round((span.endSeconds - span.startSeconds) * bytesPerSecond);
        if (remaining < 0) break;
        count++;
      }
    }
    for (let i = 0; i < count; i += parallel) {
      const group = pending.slice(i, Math.min(count, i + parallel));
      const results = await Promise.all(
        group.map((span) => run(span, span.index - 1).catch((e) => ({ error: String(e) }))),
      );
      results.forEach((r, j) => (r.error ? missing.push({ ...group[j], error: r.error }) : windows.push(r)));
      if (missing.length) {
        count = i + group.length;
        break;
      }
    }
    missing.push(...pending.slice(count));
    const queued = windows.some((w) => w.status === "queued");
    return {
      complete: !queued && !missing.length,
      ...(queued && { status: "queued" }),
      windows,
      missing,
      ...(missing.length && { resumeSeconds: missing[0].startSeconds, error: missing[0].error }),
    };
  }
  audio.reviewFull = async (options = {}) => {
    if (!studio.listen) throw Error("Listening needs native audio input or a configured listening model");
    const mode = options.mode ?? "blind";
    if (!["blind", "diagnostic"].includes(mode)) throw Error("Choose blind or diagnostic");
    if (mode === "diagnostic" && !options.query?.trim()) throw Error("Provide a diagnostic question");
    if (mode === "blind" && options.query)
      throw Error("Blind listening withholds expectations. Use diagnostic for a custom question.");
    if (options.review && options.range)
      throw Error("range uses project beats for a fresh render. With review use startSeconds and endSeconds relative to the captured audio.");
    if (options.range && (options.startSeconds != null || options.endSeconds != null))
      throw Error("Choose one time unit: range (project beats) or startSeconds/endSeconds (audio seconds)");
    const r = options.review ?? (await audio.review({ ...options.range, captureAudio: true }));
    const heard = await listenWindows([r], options, mode === "blind" ? blindQuery : options.query);
    return { mode, master: r.master, audioRender: r.audioRender, receiptId: r.receiptId, ...heard };
  };
  audio.compare = async (
    a,
    b,
    query = "比较两段的旋律发展、歌词可辨度、演奏衔接和声部平衡，说明听不出差异的位置。",
    range,
    resume,
  ) => {
    if (resume !== undefined && (!Array.isArray(resume?.missing) || !Array.isArray(resume.order) ||
        resume.order.length !== 2 || !resume.order.includes(0) || !resume.order.includes(1)))
      throw Error("Resume a comparison with the previous order and missing windows");
    const order = resume?.order ?? (Math.random() < 0.5 ? [0, 1] : [1, 0]);
    const reviews = order.map((i) => {
      const r = [a, b][i];
      if (!range) return r;
      const interval = r.analysis?.windows?.find(
        (w) => w.range.start === range.start && w.range.end === range.end,
      );
      if (
        !interval ||
        !Number.isFinite(interval.startSeconds) ||
        interval.startSeconds < 0 ||
        interval.endSeconds > r.audioRender.seconds + 1e-6
      )
        throw Error("Measure the same range with windows on both captured renders before comparing");
      return { ...r, interval };
    });
    const levels = reviews.map((r) => number((r.interval ?? r.master).integratedLufs, "LUFS", -100, 30));
    const estimatedGainDb = levels.map((l) => Math.min(...levels) - l);
    return {
      ...(await listenWindows(reviews, { retryWindows: resume?.missing }, query)),
      order,
      estimatedGainDb,
      range,
      secondsCompared: Math.min(...reviews.map((r) => r.interval?.seconds ?? r.audioRender.seconds)),
    };
  };
  Object.assign(globalThis, { track, section, phrase, degree, ...mix });
  globalThis.__finishDraft = () => ({
    queued: queued.map(({ track, bus, ...op }) => ({
      ...op,
      ...(track && { track: project.tracks.indexOf(track) }),
      ...(bus && { bus: project.tracks.indexOf(bus) }),
    })),
    bindings: Object.fromEntries(bindings),
  });
})();
