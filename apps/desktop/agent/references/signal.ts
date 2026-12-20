import { execFile } from "node:child_process";
import { delimiter, isAbsolute, join } from "node:path";
import { existsSync } from "node:fs";
import { promisify } from "node:util";

const run = promisify(execFile);
const rate = 16000;
const round = (x: number) => Math.round(x * 1000) / 1000;

async function decode(path: string, seconds: number, output: string[]) {
  const exe = process.platform === "win32" ? "ffmpeg.exe" : "ffmpeg";
  const ffmpeg = (process.env.PATH ?? "")
    .split(delimiter)
    .filter(isAbsolute)
    .map((dir) => join(dir, exe))
    .find((path) => existsSync(path));
  if (!ffmpeg) throw Error("本地读取需要在 PATH 中安装 FFmpeg。");
  try {
    const { stdout } = await run(
      ffmpeg,
      [
        "-nostdin",
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        "wav,mp3,flac,mov,mp4,m4a,3gp,3g2,mj2,matroska,webm",
        "-ss",
        String(seconds),
        "-i",
        path,
        ...output,
        "pipe:1",
      ],
      { windowsHide: true, encoding: "buffer", maxBuffer: 8 * 1024 * 1024, timeout: 30000 },
    );
    if (stdout.length) return stdout;
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") throw Error("找不到 FFmpeg。");
  }
  throw Error("媒体解码失败、超时或该时间点无内容，请检查文件和范围。");
}

export const frameAt = (path: string, seconds: number) =>
  decode(path, seconds, [
    "-map",
    "0:V:0",
    "-frames:v",
    "1",
    "-vf",
    "scale=w='min(1600,iw)':h='min(1600,ih)':force_original_aspect_ratio=decrease",
    "-f",
    "image2pipe",
    "-vcodec",
    "mjpeg",
    "-q:v",
    "3",
  ]);

async function windowSamples(path: string, range: Record<string, number>) {
  const duration = range.end_seconds - range.start_seconds;
  if (!(duration > 0 && duration <= 60)) throw Error("每次分析至多 60 秒，请缩短选区。");
  const pcm = await decode(path, range.start_seconds, [
    "-map",
    "0:a:0",
    "-t",
    String(duration),
    "-ac",
    "1",
    "-ar",
    String(rate),
    "-f",
    "s16le",
  ]);
  const samples = Float64Array.from({ length: pcm.length / 2 }, (_, i) => pcm.readInt16LE(i * 2) / 32768);
  return samples;
}

export async function measureWindow(path: string, range: Record<string, number>, transcribe: boolean) {
  return analyze(await windowSamples(path, range), range.start_seconds, transcribe);
}

// A 128 ms Hann window resolves semitones around middle C. Keep a 20 ms analysis hop.
const size = 2048,
  hop = 320;
const hann = Float64Array.from({ length: size }, (_, i) => 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / size));
function fft(real: Float64Array, imag: Float64Array) {
  for (let i = 1, j = 0; i < size; i++) {
    let bit = size >> 1;
    while (j & bit) {
      j ^= bit;
      bit >>= 1;
    }
    j ^= bit;
    if (i < j) {
      const x = real[i],
        y = imag[i];
      real[i] = real[j];
      real[j] = x;
      imag[i] = imag[j];
      imag[j] = y;
    }
  }
  for (let length = 2; length <= size; length *= 2) {
    const a = Math.cos((-2 * Math.PI) / length),
      b = Math.sin((-2 * Math.PI) / length);
    for (let i = 0; i < size; i += length) {
      let c = 1,
        s = 0;
      for (let j = i; j < i + length / 2; j++) {
        const k = j + length / 2,
          x = c * real[k] - s * imag[k],
          y = s * real[k] + c * imag[k];
        real[k] = real[j] - x;
        imag[k] = imag[j] - y;
        real[j] += x;
        imag[j] += y;
        const next = c * a - s * b;
        s = c * b + s * a;
        c = next;
      }
    }
  }
}

type Note = { pitch: number; start_seconds: number; end_seconds: number; relative_strength: number };
export function analyze(samples: Float64Array, start: number, transcribe: boolean) {
  const end = start + samples.length / rate;
  const chroma = new Array<number>(12).fill(0);
  const blocks: number[][] = [];
  const notes: Note[] = [],
    active = new Map<number, Note>();
  const flux: number[] = [],
    energy: number[] = [],
    waveform: number[] = [];
  const real = new Float64Array(size),
    imag = new Float64Array(size),
    last = new Float64Array(size / 2);
  let power = 0,
    peak = 0;
  for (const x of samples) {
    power += x * x;
    peak = Math.max(peak, Math.abs(x));
  }
  const stride = Math.max(1, Math.ceil(samples.length / 128));
  for (let i = 0; i < samples.length; i += stride) {
    let p = 0;
    for (let j = i; j < i + stride && j < samples.length; j++) p = Math.max(p, Math.abs(samples[j]));
    waveform.push(round(p));
  }
  for (let pos = 0; pos < samples.length; pos += hop) {
    const time = start + pos / rate;
    let local = 0;
    for (let i = pos; i < Math.min(samples.length, pos + hop); i++) local += samples[i] ** 2;
    energy.push(local);
    for (let i = 0; i < size; i++) real[i] = (samples[pos + i - size / 2] ?? 0) * hann[i];
    imag.fill(0);
    fft(real, imag);
    for (let i = 0; i < size / 2; i++) real[i] = Math.hypot(real[i], imag[i]);
    let max = 0,
      change = 0;
    for (let i = 5; i < size / 2; i++) {
      change += Math.max(0, real[i] - last[i]);
      last[i] = real[i];
      max = Math.max(max, real[i]);
    }
    flux.push(change);
    const peaks: { freq: number; level: number }[] = [];
    for (let i = 7; local > 1e-6 && i <= 290; i++) {
      if (real[i] < Math.max(0.35, max * 0.16) || real[i] <= real[i - 1] || real[i] <= real[i + 1]) continue;
      const offset = (0.5 * (real[i - 1] - real[i + 1])) / (real[i - 1] - 2 * real[i] + real[i + 1]);
      peaks.push({ freq: ((i + offset) * rate) / size, level: real[i] });
    }
    const block = (blocks[Math.floor(pos / (2 * rate))] ??= Array<number>(12).fill(0));
    const found = new Set<number>();
    for (const { freq, level } of peaks.sort((a, b) => b.level - a.level)) {
      if (found.size >= 5) break;
      // Avoid treating strong upper partials of a lower fundamental as separate voices.
      if (
        peaks.some(
          (p) =>
            p.freq < freq * 0.7 &&
            p.level > level * 0.75 &&
            Math.abs(freq / p.freq - Math.round(freq / p.freq)) < 0.035,
        )
      )
        continue;
      const pitch = Math.round(69 + 12 * Math.log2(freq / 440));
      if (found.has(pitch)) continue;
      found.add(pitch);
      chroma[pitch % 12] += level;
      block[pitch % 12] += level;
      if (!transcribe) continue;
      const note = active.get(pitch) ?? {
        pitch,
        start_seconds: round(time),
        end_seconds: 0,
        relative_strength: 0,
      };
      note.end_seconds = round(Math.min(end, time + hop / rate));
      note.relative_strength = Math.max(note.relative_strength, round(level / max));
      active.set(pitch, note);
    }
    for (const [pitch, note] of active)
      if (!found.has(pitch)) {
        notes.push(note);
        active.delete(pitch);
      }
  }
  notes.push(...active.values());
  const total = chroma.reduce((a, b) => a + b, 0);
  const candidates = notes
    .filter((n) => n.end_seconds - n.start_seconds >= 0.075)
    .sort((a, b) => a.start_seconds - b.start_seconds || a.pitch - b.pitch);
  const onsets: number[] = [];
  const floor = Math.max(0.1, ...flux) * 0.06;
  for (let i = 0; i < flux.length; i++) {
    const around = flux.slice(Math.max(0, i - 8), i + 9);
    // A hard note release also creates spectral flux, but energy falls across it.
    const before = (energy[i - 2] ?? 0) + (energy[i - 1] ?? 0);
    const after = (energy[i + 1] ?? 0) + (energy[i + 2] ?? 0);
    if (
      after >= before * 0.8 &&
      flux[i] > floor &&
      flux[i] > (flux[i - 1] ?? 0) &&
      flux[i] >= (flux[i + 1] ?? 0) &&
      flux[i] > (1.65 * around.reduce((a, b) => a + b, 0)) / around.length &&
      i - (onsets.at(-1) ?? -10) > 3
    )
      onsets.push(i);
  }
  const intervals = new Map<number, number>();
  for (let i = 1; i < onsets.length; i++) {
    let frames = onsets[i] - onsets[i - 1];
    while (frames < 15) frames *= 2;
    while (frames > 50) frames /= 2;
    const lag = Math.round(frames);
    intervals.set(lag, (intervals.get(lag) ?? 0) + 1);
  }
  const [period, votes] = [...intervals].sort((a, b) => b[1] - a[1])[0] ?? [0, 0];
  const tempo = votes >= 2 ? round((60 * rate) / hop / period) : null;
  const at = (frame: number) => round(start + (frame * hop) / rate);
  const beats: number[] = [];
  if (tempo) for (let i = onsets[0]; i < flux.length; i += period) beats.push(at(i));
  const levels = {
    peak: round(peak),
    rms: round(Math.sqrt(power / Math.max(1, samples.length))),
    decoded_end_seconds: round(end),
  };
  if (transcribe)
    return {
      ...levels,
      estimated: true,
      method: "spectral peaks; harmonics and overlapping voices may be ambiguous",
      candidate_notes: candidates,
      total: candidates.length,
    };
  const sections = blocks.map((bins, i) => {
    const sum = bins.reduce((a, b) => a + b, 0);
    const previous = blocks[i - 1];
    const distance = (other: number[]) =>
      1 - bins.reduce((a, b, j) => a + b * other[j], 0) / (Math.hypot(...bins) * Math.hypot(...other) || 1);
    const repeat = blocks.slice(0, Math.max(0, i - 1)).findIndex((other) => distance(other) < 0.04);
    return {
      start_seconds: round(start + i * 2),
      pitch_classes: bins
        .map((v, k) => ({ v, k }))
        .filter((x) => x.v > sum * 0.12)
        .sort((a, b) => b.v - a.v)
        .map((x) => x.k),
      change: previous ? round(distance(previous)) : null,
      ...(repeat >= 0 && { similar_seconds: round(start + repeat * 2) }),
    };
  });
  return {
    ...levels,
    tonal_windows: sections,
    estimated_bpm: tempo,
    interval_support: tempo ? round(votes / (onsets.length - 1)) : null,
    beat_candidates_seconds: beats,
    onsets_seconds: onsets.map(at),
    chroma_from_c: chroma.map((x) => (total ? round(x / total) : 0)),
    waveform,
  };
}

// Median filters across time preserve sustained partials; across frequency they
// preserve broadband attacks. Complementary masks keep the two stems aligned.
export function separate(input: Float64Array) {
  const stride = size / 4;
  const centers = Array.from(
    { length: Math.ceil((input.length + stride) / stride) + 1 },
    (_, i) => (i - 1) * stride,
  );
  const real = new Float64Array(size),
    imag = new Float64Array(size);
  const frame = (center: number) => {
    for (let i = 0; i < size; i++) real[i] = (input[center + i - size / 2] ?? 0) * hann[i];
    imag.fill(0);
    fft(real, imag);
  };
  const mags = centers.map((center) => {
    frame(center);
    return Float32Array.from({ length: size / 2 + 1 }, (_, i) => Math.hypot(real[i], imag[i]));
  });
  const harmonic = new Float64Array(input.length),
    weight = new Float64Array(input.length);
  const across = new Float32Array(9),
    along = new Float32Array(9);
  for (const [t, center] of centers.entries()) {
    frame(center);
    for (let k = 0; k <= size / 2; k++) {
      for (let j = 0; j < 9; j++) {
        across[j] = mags[t][Math.max(0, Math.min(size / 2, k + j - 4))];
        along[j] = mags[Math.max(0, Math.min(mags.length - 1, t + j - 4))][k];
      }
      const h = along.sort()[4] ** 2,
        p = across.sort()[4] ** 2;
      const mask = h / (h + p + 1e-16);
      real[k] *= mask;
      imag[k] *= -mask;
      if (k && k < size / 2) {
        real[size - k] = real[k];
        imag[size - k] = -imag[k];
      }
    }
    fft(real, imag);
    for (let i = 0; i < size; i++) {
      const pos = center + i - size / 2;
      if (pos < 0 || pos >= input.length) continue;
      harmonic[pos] += (real[i] * hann[i]) / size;
      weight[pos] += hann[i] ** 2;
    }
  }
  for (let i = 0; i < input.length; i++) harmonic[i] /= weight[i] || 1;
  return { harmonic, percussive: input.map((x, i) => x - harmonic[i]) };
}

function wave(samples: Float64Array) {
  const bytes = Buffer.alloc(44 + samples.length * 2);
  bytes.write("RIFF", 0);
  bytes.writeUInt32LE(bytes.length - 8, 4);
  bytes.write("WAVEfmt ", 8);
  bytes.writeUInt32LE(16, 16);
  bytes.writeUInt16LE(1, 20);
  bytes.writeUInt16LE(1, 22);
  bytes.writeUInt32LE(rate, 24);
  bytes.writeUInt32LE(rate * 2, 28);
  bytes.writeUInt16LE(2, 32);
  bytes.writeUInt16LE(16, 34);
  bytes.write("data", 36);
  bytes.writeUInt32LE(samples.length * 2, 40);
  for (let i = 0; i < samples.length; i++)
    bytes.writeInt16LE(Math.max(-32768, Math.min(32767, Math.round(samples[i] * 32768))), 44 + i * 2);
  return bytes;
}

export async function splitWindow(path: string, range: Record<string, number>) {
  if (range.end_seconds - range.start_seconds > 15) throw Error("每次分离至多 15 秒，请缩短选区。");
  const { harmonic, percussive } = separate(await windowSamples(path, range));
  return { harmonic: wave(harmonic), percussive: wave(percussive) };
}
