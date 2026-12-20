// Evaluated entirely inside the script realm. No host object crosses the boundary.
(() => {
  const { view, methods, seed } = JSON.parse(globalThis.__initial);
  delete globalThis.__initial;
  const project = view,
    printed = [],
    queue = [],
    pending = new Map();
  let error,
    done = false,
    serial = 0,
    randomSeed = seed;
  const rpc = (method, args = {}) =>
    new Promise((resolve, reject) => {
      const id = ++serial;
      pending.set(id, { resolve, reject });
      queue.push({ id, method, args });
    });
  const studio = Object.fromEntries(methods.map((method) => [method, (args) => rpc(method, args)]));
  const sources = {
    list: studio.listSources,
    pin: studio.pinSource,
    unpin: studio.unpinSource,
    analyze: studio.analyzeSource,
    transcribe: studio.transcribeSource,
    search: studio.findSources,
    fetch: studio.readSource,
    native: studio.nativeSearch,
    inspect: studio.inspectSource,
    insert: studio.insertFromReference,
  };
  const history = {
    checkpoint: (name, description) => studio.createCheckpoint({ name, description, persist: true }),
    list: studio.listProjectHistory,
    compare: studio.compareProjectVersions,
    audition: studio.auditionProjectVersion,
  };
  const assets = { inspect: studio.inspectAudioMedia, import: studio.importMedia };
  const signature = (beat) => project.timeSignatures.filter((s) => s.beat <= beat).at(-1);
  function bar(n, origin = 0) {
    if (!Number.isSafeInteger(n) || n < 1) throw Error("bar is one-based");
    if (!Number.isFinite(origin) || origin < 0) throw Error("Invalid bar origin");
    let k = 1,
      beat = origin;
    for (const [i, s] of project.timeSignatures.entries()) {
      const length = (s.numerator * 4) / s.denominator;
      const end = project.timeSignatures[i + 1]?.beat ?? Infinity;
      if (end <= origin) continue;
      const span = Math.ceil((end - beat) / length);
      if (k + span > n) return beat + (n - k) * length;
      k += span;
      beat = end;
    }
    throw Error("No meter");
  }
  function convert(n, inSeconds) {
    if (n < 0) return -convert(-n, inSeconds);
    let result = 0;
    for (const [i, s] of project.tempoMap.entries()) {
      const span = (project.tempoMap[i + 1]?.beat ?? Infinity) - s.beat;
      const used = Math.min(n, inSeconds ? (span * 60) / s.bpm : span);
      result += inSeconds ? (used * s.bpm) / 60 : (used * 60) / s.bpm;
      n -= used;
      if (n <= 0) break;
    }
    return result;
  }
  const time = {
    bar: (n) => bar(n),
    localBar: (n, origin) => bar(n, origin) - origin,
    bars: (a, b) => ({ start: bar(a), end: bar(b + 1) }),
    at: (b, p = 1) => bar(b) + ((p - 1) * 4) / signature(bar(b)).denominator,
    position(s) {
      const [b, p] = s.split(":");
      return this.at(+b, parseFloat(p ?? "1") + (p?.endsWith("&") ? 0.5 : 0));
    },
    beats: (n) => n,
    ticks: (n, ppq = 960) => n / ppq,
    fromSeconds: (s) => convert(s, true),
    fromMs: (n) => convert(n / 1000, true),
    toSeconds: (n) => convert(n, false),
    durationSeconds: (start, beats) => convert(start + beats, false) - convert(start, false),
    durationBeats: (start, seconds) => convert(convert(start, false) + seconds, true) - start,
  };
  const names = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
  function pitch(name) {
    if (Number.isInteger(name)) return name;
    const p = /^([a-gA-G])([#b]?)(-?\d+)$/.exec(name);
    if (!p) throw Error("Expected pitch like F#4");
    return names.indexOf(p[1].toUpperCase()) + (p[2] === "#" ? 1 : p[2] === "b" ? -1 : 0) + (+p[3] + 1) * 12;
  }
  const intervals = {
    "": [0, 4, 7],
    maj: [0, 4, 7],
    m: [0, 3, 7],
    min: [0, 3, 7],
    7: [0, 4, 7, 10],
    maj7: [0, 4, 7, 11],
    m7: [0, 3, 7, 10],
    m9: [0, 3, 7, 10, 14],
    maj9: [0, 4, 7, 11, 14],
    9: [0, 4, 7, 10, 14],
    sus2: [0, 2, 7],
    sus4: [0, 5, 7],
    dim: [0, 3, 6],
    aug: [0, 4, 8],
    "+": [0, 4, 8],
    major: [0, 4, 7],
    minor: [0, 3, 7],
    add9: [0, 4, 7, 14],
    6: [0, 4, 7, 9],
    m6: [0, 3, 7, 9],
    dim7: [0, 3, 6, 9],
    m7b5: [0, 3, 6, 10],
    5: [0, 7],
  };
  function invert(notes, n = 1) {
    const a = [...notes].sort((a, b) => a - b);
    if (!a.length) return a;
    for (let i = 0; i < Math.abs(n); i++) n > 0 ? a.push(a.shift() + 12) : a.unshift(a.pop() - 12);
    return a;
  }
  const music = {
    pitch,
    pitchHz: (note) => 440 * 2 ** ((pitch(note) - 69) / 12),
    midiNote(hz) {
      if (!Number.isFinite(hz) || hz <= 0) throw Error("Expected a positive frequency in Hz");
      return 69 + 12 * Math.log2(hz / 440);
    },
    name: (n) => names[((n % 12) + 12) % 12] + (Math.floor(n / 12) - 1),
    interval: (a, b) => pitch(b) - pitch(a),
    invert,
    chord(s, oct = 3) {
      const parts = /^([A-G][b#]?)(.*)$/.exec(s);
      if (!parts || !Object.hasOwn(intervals, parts[2])) throw Error("Unsupported chord: " + s);
      return intervals[parts[2]].map((i) => pitch(parts[1] + oct) + i);
    },
    scale(s, oct = 4) {
      const [root, mode = "major"] = s.split(" ");
      const iv = {
        major: [0, 2, 4, 5, 7, 9, 11],
        minor: [0, 2, 3, 5, 7, 8, 10],
        dorian: [0, 2, 3, 5, 7, 9, 10],
        lydian: [0, 2, 4, 6, 7, 9, 11],
        phrygian: [0, 1, 3, 5, 7, 8, 10],
        mixolydian: [0, 2, 4, 5, 7, 9, 10],
        pentatonic: [0, 2, 4, 7, 9],
      }[mode];
      if (!iv) throw Error("Unsupported scale");
      return iv.map((n) => pitch(root + oct) + n);
    },
    transpose: (notes, n) => notes.map((x) => (typeof x === "number" ? x + n : { ...x, pitch: x.pitch + n })),
    quantize: (beat, grid) => Math.round(beat / grid) * grid,
    voiceLeading(a, b) {
      if (!a.length) return [...b];
      const score = (c) => c.reduce((d, n, j) => d + Math.abs(n - a[j % a.length]), 0);
      return Array.from({ length: 2 * b.length + 1 }, (_, i) => invert(b, i - b.length)).sort(
        (x, y) => score(x) - score(y),
      )[0];
    },
  };
  const random = {
    seed(n) {
      randomSeed = n >>> 0;
    },
    range(a, b) {
      randomSeed = (Math.imul(1664525, randomSeed) + 1013904223) >>> 0;
      return a + (b - a) * (randomSeed / 4294967296);
    },
  };
  Math.random = () => random.range(0, 1);
  const math = {
    mean: (x) => x.reduce((a, b) => a + b, 0) / x.length,
    rms: (x) => Math.sqrt(x.reduce((a, b) => a + b * b, 0) / x.length),
    db: (x) => 20 * Math.log10(Math.max(1e-12, Math.abs(x))),
    gain: (d) => 10 ** (d / 20),
    lerp: (a, b, t) => a + (b - a) * t,
    clamp: (x, a, b) => Math.min(b, Math.max(a, x)),
  };
  const audio = {
    render: studio.renderAndAnalyze,
    listen: studio.listen && (async (args) => {
      try { return await studio.listen(args) }
      catch(e) { return {ok:false, error:String(e), text:""} }
    }),
    review: studio.review,
    experiment: studio.experiment,
    spectrum(samples) {
      const { sin, cos, PI, hypot } = Math;
      const n = samples.length;
      if (!n || n & (n - 1)) throw Error("FFT length must be power of two");
      const re = Float64Array.from(samples),
        im = new Float64Array(n);
      for (let i = 1, j = 0; i < n; i++) {
        let b = n >> 1;
        for (; j & b; b >>= 1) j ^= b;
        j ^= b;
        if (i < j) [re[i], re[j]] = [re[j], re[i]];
      }
      const real = new Float64Array(n / 2),
        imag = new Float64Array(n / 2);
      for (let j = 0; j < n / 2; j++) {
        real[j] = cos((-2 * PI * j) / n);
        imag[j] = sin((-2 * PI * j) / n);
      }
      for (let w = 2; w <= n; w *= 2)
        for (let i = 0; i < n; i += w)
          for (let j = 0; j < w / 2; j++) {
            const a = i + j,
              b = a + w / 2,
              k = (j * n) / w;
            const x = re[b] * real[k] - im[b] * imag[k],
              y = re[b] * imag[k] + im[b] * real[k];
            re[b] = re[a] - x;
            im[b] = im[a] - y;
            re[a] += x;
            im[a] += y;
          }
      return Array.from(
        re.subarray(0, n / 2 + 1),
        (x, i) => (hypot(x, im[i]) * (i === 0 || i === n / 2 ? 1 : 2)) / n,
      );
    },
  };
  Object.assign(globalThis, {
    project,
    studio,
    history,
    assets,
    sources,
    music,
    time,
    math,
    random,
    audio,
    structuredClone: (x) => JSON.parse(JSON.stringify(x)),
    inspect(value) {
      const shape=(x)=>Array.isArray(x)?"array["+x.length+"]":x===null?"null":typeof x;
      const sample=Array.isArray(value)?value[0]:value;
      const fields=sample && typeof sample==="object"
        ? Object.fromEntries(Object.entries(sample).map(([key,v])=>[key,shape(v)])) : {};
      printed.push({type:shape(value),fields});
    },
    table(rows,columns) {
      if(!Array.isArray(rows)) throw Error("table expects an array of objects");
      columns??=Array.from(new Set(rows.flatMap(row=>Object.keys(row))));
      printed.push({columns,rows:rows.map(row=>columns.map(key=>row[key]))});
    },
    print: (...args) => {
      printed.push(args.length === 1 ? args[0] : args);
    },
  });
  const stringify = (x) =>
    JSON.stringify(x, (_, v) => {
      if (typeof v === "number" && !Number.isFinite(v)) throw Error("Non-finite result");
      return v;
    });
  globalThis.__start = (fn) =>
    Promise.resolve()
      .then(fn)
      .then(
        () => (done = true),
        (e) => {
          error = String(e?.stack ?? e);
        },
      );
  globalThis.__next = () => {
    if (error && !pending.size) return stringify({ error });
    if (queue.length) return stringify({ calls: queue.splice(0) });
    if (pending.size) return stringify({ calls: [] });
    if (!done) return stringify({ error: "Unresolved promise. Await all studio calls." });
    return stringify({ project, printed,undefinedPrints:printed.filter(v=>v===undefined).length, ...globalThis.__finishDraft() });
  };
  globalThis.__respond = (s) => {
    for (const { id, value, failure } of JSON.parse(s)) {
      const pair = pending.get(id);
      pending.delete(id);
      if (failure) pair.reject(Error(failure));
      else pair.resolve(value);
    }
  };
})();
