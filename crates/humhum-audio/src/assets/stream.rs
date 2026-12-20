use super::{
    AudioClipBuffer,
    source::{Reader, Source},
};
use crate::AudioError;
use arc_swap::ArcSwap;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub(super) const PAGE: u64 = 16_384;
const NONE: u64 = u64::MAX;
const PRIMER_PAGES: u64 = 3;
const REFILL_PAGES: u64 = 4;
const READ_AHEAD_BYTES: u64 = 256 * 1024 * 1024;
const MAIN_PAGE_LIMIT: usize = (READ_AHEAD_BYTES / (PAGE * 8)) as usize;
const ANCHOR_PAGE_LIMIT: usize = MAIN_PAGE_LIMIT / 4;
type Key = (usize, u64);

pub(super) struct Region {
    pub asset: usize,
    pub start: u64,
    pub end: u64,
    pub trim: u64,
}

fn peak_concurrent_regions(regions: &[Region]) -> u64 {
    let mut bounds = Vec::with_capacity(regions.len().saturating_mul(2));
    for region in regions.iter().filter(|r| r.start < r.end) {
        bounds.push((region.start, true));
        bounds.push((region.end, false));
    }
    bounds.sort_unstable();
    let (mut active, mut peak) = (0_u64, 0);
    for (_, opening) in bounds {
        if opening {
            active += 1;
            peak = peak.max(active);
        } else {
            active -= 1;
        }
    }
    peak.max(1)
}

fn include_pages(
    regions: &[Region],
    lengths: &[u64],
    from: u64,
    until: u64,
    keys: &mut BTreeSet<Key>,
    limit: usize,
) -> bool {
    for region in regions.iter().filter(|r| r.start < until && r.end > from) {
        let first = region
            .trim
            .saturating_add(from.saturating_sub(region.start));
        let last = region
            .trim
            .saturating_add(until.min(region.end) - region.start)
            .min(lengths[region.asset]);
        if first < last {
            for page in first / PAGE..=(last - 1) / PAGE {
                keys.insert((region.asset, page));
                if keys.len() > limit {
                    return false;
                }
            }
        }
    }
    true
}

#[derive(Debug, Clone)]
pub struct StreamStats {
    pub buffered_bytes: usize,
    pub peak_buffered_bytes: usize,
    pub pages_read: u64,
    pub missing_frames: u64,
    pub missing_render_blocks: u64,
    pub max_refill_us: u64,
    pub max_worker_idle_us: u64,
    pub error: Option<String>,
}

struct Bank {
    start: u64,
    end: u64,
    loop_point: u64,
    seek: u64,
    pages: BTreeMap<Key, Arc<AudioClipBuffer>>,
    bytes: usize,
    budget_limited: bool,
}

struct Files {
    sources: Vec<(Arc<Source>, Reader)>,
    retired: Vec<Arc<Bank>>,
}
struct Shared {
    rate: u32,
    regions: Vec<Region>,
    lengths: Vec<u64>,
    files: Mutex<Files>,
    error: Mutex<Option<String>>,
    bank: ArcSwap<Bank>,
    position: AtomicU64,
    loop_point: AtomicU64,
    seek: AtomicU64,
    pages_read: AtomicU64,
    missing: AtomicU64,
    missing_render_blocks: AtomicU64,
    missing_this_block: AtomicBool,
    ahead_pages: u64,
    realtime: bool,
    peak_bytes: AtomicU64,
    refill_us: AtomicU64,
    worker_idle_us: AtomicU64,
    stop: AtomicBool,
    // Dropped after Files, so a weak observer can distinguish closed handles from a
    // reader thread whose destructor is still joining an in-flight read.
    readers_open: Arc<()>,
}

pub(super) struct Streaming {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl fmt::Debug for Streaming {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Streaming")
            .field("rate", &self.shared.rate)
            .finish()
    }
}

impl Streaming {
    pub fn new(
        sources: Vec<Arc<Source>>,
        regions: Vec<Region>,
        rate: u32,
        realtime: bool,
    ) -> Result<Self, AudioError> {
        let lengths = sources.iter().map(|s| s.output_len(rate)).collect();
        // Reserve at most 256 MiB for forward playback across all regions. A short
        // per-region primer still serves immediate seeks, loops, and offline blocks.
        let bytes_per_page = PAGE * 2 * size_of::<f32>() as u64;
        let ahead_pages = if realtime {
            let pages_per_region =
                READ_AHEAD_BYTES / bytes_per_page / peak_concurrent_regions(&regions);
            pages_per_region
                .saturating_sub(1)
                .min((u64::from(rate) * 30).div_ceil(PAGE))
                .max(PRIMER_PAGES)
        } else {
            PRIMER_PAGES
        };
        let sources = sources
            .into_iter()
            .map(|source| source.reader().map(|r| (source, r)))
            .collect::<Result<_, _>>()?;
        let shared = Arc::new(Shared {
            rate,
            regions,
            lengths,
            files: Mutex::new(Files {
                sources,
                retired: Vec::new(),
            }),
            error: Mutex::new(None),
            bank: ArcSwap::from_pointee(Bank {
                start: 0,
                end: 0,
                loop_point: NONE,
                seek: NONE,
                pages: BTreeMap::new(),
                bytes: 0,
                budget_limited: false,
            }),
            position: AtomicU64::new(0),
            loop_point: AtomicU64::new(NONE),
            seek: AtomicU64::new(NONE),
            pages_read: AtomicU64::new(0),
            missing: AtomicU64::new(0),
            missing_render_blocks: AtomicU64::new(0),
            missing_this_block: AtomicBool::new(false),
            ahead_pages,
            realtime,
            peak_bytes: AtomicU64::new(0),
            refill_us: AtomicU64::new(0),
            worker_idle_us: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            readers_open: Arc::new(()),
        });
        shared.fill(false)?;
        let worker = if realtime {
            let io = Arc::clone(&shared);
            Some(
                std::thread::Builder::new()
                    .name("humhum-media-prefetch".into())
                    .spawn(move || {
                        let mut finished = Instant::now();
                        while !io.stop.load(Ordering::Acquire) {
                            io.worker_idle_us.fetch_max(
                                finished.elapsed().as_micros() as u64,
                                Ordering::Relaxed,
                            );
                            let delay = match io.fill(true) {
                                Ok(()) => 2,
                                Err(err) => {
                                    if let Ok(mut error) = io.error.lock() {
                                        *error = Some(err.to_string());
                                    }
                                    50
                                }
                            };
                            finished = Instant::now();
                            std::thread::sleep(Duration::from_millis(delay));
                        }
                    })?,
            )
        } else {
            None
        };
        Ok(Self { shared, worker })
    }

    pub fn note_position(&self, start: u64) {
        self.shared.position.store(start, Ordering::Release);
    }
    pub fn begin_render_block(&self) {
        self.shared
            .missing_this_block
            .store(false, Ordering::Relaxed);
    }
    pub fn position(&self) -> u64 {
        self.shared.position.load(Ordering::Acquire)
    }
    pub fn readers_open(&self) -> std::sync::Weak<()> {
        Arc::downgrade(&self.shared.readers_open)
    }
    pub fn prepare_rebind(&self, old: &Self) -> Result<(), AudioError> {
        for _ in 0..3 {
            let loop_point = old.shared.loop_point.load(Ordering::Acquire);
            let seek = old.shared.seek.load(Ordering::Acquire);
            let start = old.position();
            self.shared.loop_point.store(loop_point, Ordering::Release);
            self.shared.seek.store(seek, Ordering::Release);
            self.prime(start)?;
            let now = old.position();
            let bank = self.shared.bank.load();
            let guarded = now >= bank.start && now.saturating_add(PAGE) <= bank.end;
            if guarded && loop_point == old.shared.loop_point.load(Ordering::Acquire)
                && seek == old.shared.seek.load(Ordering::Acquire) {
                return Ok(());
            }
        }
        Err(AudioError::Asset("playhead moved beyond the prepared window while rebinding media".into()))
    }
    pub fn prime(&self, start: u64) -> Result<(), AudioError> {
        self.shared.position.store(start, Ordering::Release);
        self.shared.fill(false)
    }
    pub fn prepare_seek(&self, target: u64) -> Result<(), AudioError> {
        self.update_anchor(&self.shared.seek, target)
    }
    pub fn set_loop(&self, target: Option<u64>) -> Result<(), AudioError> {
        self.update_anchor(&self.shared.loop_point, target.unwrap_or(NONE))
    }
    fn update_anchor(&self, anchor: &AtomicU64, target: u64) -> Result<(), AudioError> {
        let before = anchor.swap(target, Ordering::AcqRel);
        let result = self.shared.fill(false);
        if result.is_err() {
            // A rejected transport command must leave playback free to prefetch its current material.
            let _ = anchor.compare_exchange(target, before, Ordering::AcqRel, Ordering::Relaxed);
        }
        result
    }
    pub fn stats(&self) -> StreamStats {
        let bank = self.shared.bank.load();
        StreamStats {
            buffered_bytes: bank.bytes,
            peak_buffered_bytes: self.shared.peak_bytes.load(Ordering::Relaxed) as usize,
            pages_read: self.shared.pages_read.load(Ordering::Relaxed),
            missing_frames: self.shared.missing.load(Ordering::Relaxed),
            missing_render_blocks: self.shared.missing_render_blocks.load(Ordering::Relaxed),
            max_refill_us: self.shared.refill_us.load(Ordering::Relaxed),
            max_worker_idle_us: self.shared.worker_idle_us.load(Ordering::Relaxed),
            error: self
                .shared
                .error
                .lock()
                .map_or_else(|_| Some("media status poisoned".into()), |e| e.clone()),
        }
    }

    pub fn visit(
        &self,
        id: usize,
        start: u64,
        count: usize,
        mut read: impl FnMut(usize, &[f32], &[f32]),
    ) {
        let Some(&len) = self.shared.lengths.get(id) else {
            return;
        };
        let max = (len.saturating_sub(start)).min(count as u64) as usize;
        let bank = self.shared.bank.load();
        let mut offset = 0;
        while offset < max {
            let at = start + offset as u64;
            let inside = (at % PAGE) as usize;
            let size = (PAGE as usize - inside).min(max - offset);
            let slices = bank.pages.get(&(id, at / PAGE)).and_then(|p| {
                Some((
                    p.left.get(inside..inside + size)?,
                    p.right.get(inside..inside + size)?,
                ))
            });
            if let Some((left, right)) = slices {
                read(offset, left, right);
            } else {
                if !self.shared.missing_this_block.swap(true, Ordering::Relaxed) {
                    self.shared
                        .missing_render_blocks
                        .fetch_add(1, Ordering::Relaxed);
                }
                self.shared
                    .missing
                    .fetch_add(size as u64, Ordering::Relaxed);
            }
            offset += size;
        }
    }
}

impl Drop for Streaming {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Shared {
    fn fill(&self, prefetch: bool) -> Result<(), AudioError> {
        let start = self.position.load(Ordering::Acquire);
        let loop_point = self.loop_point.load(Ordering::Acquire);
        let seek = self.seek.load(Ordering::Acquire);
        let current = self.bank.load();
        let ahead = if prefetch {
            self.ahead_pages
        } else {
            PRIMER_PAGES
        };
        let low = ahead.saturating_sub(REFILL_PAGES).max(PRIMER_PAGES - 1);
        if start >= current.start
            && (start.saturating_add(low * PAGE) <= current.end
                || (current.budget_limited && start < current.start.saturating_add(PAGE)))
            && current.loop_point == loop_point
            && current.seek == seek
        {
            return Ok(());
        }
        drop(current);
        let started = Instant::now();
        let mut files = self
            .files
            .lock()
            .map_err(|_| AudioError::Asset("media reader poisoned".into()))?;
        // A concurrent transport request may have published a new seek/loop while this reader waited.
        let start = self.position.load(Ordering::Acquire);
        let loop_point = self.loop_point.load(Ordering::Acquire);
        let seek = self.seek.load(Ordering::Acquire);
        let current = self.bank.load();
        let already = if (current.start..=current.end).contains(&start) {
            current.end
        } else {
            start
        };
        let mut end = if prefetch {
            start
                .saturating_add(ahead * PAGE)
                .min(already.saturating_add(REFILL_PAGES * PAGE))
        } else {
            already.max(start.saturating_add(PRIMER_PAGES * PAGE))
        };
        let limit = if self.realtime {
            MAIN_PAGE_LIMIT
        } else {
            usize::MAX
        };
        let mut keys = BTreeSet::new();
        let budget_limited =
            !include_pages(&self.regions, &self.lengths, start, end, &mut keys, limit);
        if budget_limited {
            // Fragmented source edits can request many scattered pages within one short
            // interval. Fit the temporal range to the actual distinct (asset, page) keys.
            let mut high = end;
            let mut low = start.saturating_add(PRIMER_PAGES * PAGE);
            keys.clear();
            if !include_pages(&self.regions, &self.lengths, start, low, &mut keys, limit) {
                return Err(AudioError::Asset("active media needs more than the 256 MiB real-time read-ahead limit even for the initial window".into()));
            }
            while high.saturating_sub(low) > PAGE {
                let mid = low + (high - low) / 2;
                let mut candidate = BTreeSet::new();
                if include_pages(
                    &self.regions,
                    &self.lengths,
                    start,
                    mid,
                    &mut candidate,
                    limit,
                ) {
                    low = mid;
                    keys = candidate;
                } else {
                    high = mid;
                }
            }
            end = low;
        }
        for anchor in [loop_point, seek].into_iter().filter(|pos| *pos != NONE) {
            let limit = if self.realtime {
                keys.len() + ANCHOR_PAGE_LIMIT
            } else {
                usize::MAX
            };
            if !include_pages(
                &self.regions,
                &self.lengths,
                anchor,
                anchor.saturating_add(PRIMER_PAGES * PAGE),
                &mut keys,
                limit,
            ) {
                return Err(AudioError::Asset("media at the loop or seek target exceeds its additional 64 MiB real-time page budget".into()));
            }
        }
        let mut pages = BTreeMap::new();
        for key in keys {
            let page = if let Some(page) = current.pages.get(&key) {
                Arc::clone(page)
            } else {
                let (source, reader) = &mut files.sources[key.0];
                let page = reader.page(source, self.rate, key.1 * PAGE, PAGE as usize)?;
                self.pages_read.fetch_add(1, Ordering::Relaxed);
                Arc::new(page)
            };
            pages.insert(key, page);
        }
        // Keep the last reference on the I/O/control side even when the graph is reading a replaced bank.
        let bytes = pages
            .values()
            .map(|p| (p.left.capacity() + p.right.capacity()) * size_of::<f32>())
            .sum();
        self.peak_bytes.fetch_max(bytes as u64, Ordering::Relaxed);
        let old = self.bank.swap(Arc::new(Bank {
            start,
            end,
            loop_point,
            seek,
            pages,
            bytes,
            budget_limited,
        }));
        drop(current);
        files.retired.push(old);
        files.retired.retain(|bank| Arc::strong_count(bank) > 1);
        if let Ok(mut error) = self.error.lock() {
            *error = None;
        }
        if seek != NONE && start >= seek && start - seek < PAGE {
            let _ = self
                .seek
                .compare_exchange(seek, NONE, Ordering::AcqRel, Ordering::Relaxed);
        }
        self.refill_us
            .fetch_max(started.elapsed().as_micros() as u64, Ordering::Relaxed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn media_rebind_preserves_pending_seek_and_custom_loop_before_transport_consumes_them() {
        let old = Streaming::new(vec![], vec![], 48_000, false).unwrap();
        let next = Streaming::new(vec![], vec![], 48_000, false).unwrap();
        old.prime(123_456).unwrap();
        old.set_loop(Some(60_000)).unwrap();
        old.prepare_seek(420_000).unwrap();
        next.prepare_rebind(&old).unwrap();
        assert_eq!(next.position(), 123_456);
        let bank = next.shared.bank.load();
        assert_eq!(bank.loop_point, 60_000);
        assert_eq!(bank.seek, 420_000);
    }

    #[test]
    fn rejected_seek_and_loop_leave_existing_playback_readable() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("trimmed-regions.wav");
        let mut wav = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 48_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        let frames = (ANCHOR_PAGE_LIMIT as u64 + 33) * PAGE;
        let mut samples = wav.get_i16_writer(frames as u32);
        for _ in 0..frames {
            samples.write_sample(16_384);
        }
        samples.flush().unwrap();
        wav.finalize().unwrap();

        let target = 2_000 * PAGE;
        let mut regions = vec![Region {
            asset: 0,
            start: 0,
            end: 24 * PAGE,
            trim: 0,
        }];
        regions.extend((0..=ANCHOR_PAGE_LIMIT).map(|page| Region {
            asset: 0,
            start: target,
            end: target + 1,
            trim: (32 + page as u64) * PAGE,
        }));
        let source = Arc::new(Source::open(&path).unwrap());
        let stream = Streaming::new(vec![source], regions, 48_000, true).unwrap();
        let loop_point = 8 * PAGE;
        stream.set_loop(Some(loop_point)).unwrap();
        assert!(stream.prepare_seek(target).is_err());
        assert!(stream.set_loop(Some(target)).is_err());
        assert_eq!(stream.shared.seek.load(Ordering::Acquire), NONE);
        assert_eq!(stream.shared.loop_point.load(Ordering::Acquire), loop_point);

        let next = 14 * PAGE;
        stream.prime(next).unwrap();
        let mut frames_read = 0;
        stream.visit(0, next, 64, |_, left, right| {
            assert!(left.iter().chain(right).all(|&sample| sample == 0.5));
            frames_read += left.len();
        });
        assert_eq!(frames_read, 64);
        assert_eq!(stream.stats().missing_frames, 0);
    }

    #[test]
    fn budgets_count_overlaps_and_distinct_source_pages_across_edits() {
        let sequential = (0..600)
            .map(|n| Region {
                asset: 0,
                start: n * 128,
                end: (n + 1) * 128,
                trim: n * 128,
            })
            .collect::<Vec<_>>();
        let length = 600 * 128;
        assert_eq!(peak_concurrent_regions(&sequential), 1);
        let mut keys = BTreeSet::new();
        assert!(include_pages(
            &sequential,
            &[length],
            0,
            length,
            &mut keys,
            5
        ));
        assert_eq!(keys.len(), 5);
        let layers = (0..600)
            .map(|n| Region {
                asset: n,
                start: 0,
                end: PAGE,
                trim: 0,
            })
            .collect::<Vec<_>>();
        assert_eq!(peak_concurrent_regions(&layers), 600);
        keys.clear();
        assert!(!include_pages(
            &layers,
            &[PAGE; 600],
            0,
            PAGE,
            &mut keys,
            ANCHOR_PAGE_LIMIT
        ));
        assert_eq!(keys.len(), ANCHOR_PAGE_LIMIT + 1);
    }

    #[test]
    fn realtime_prefetch_preserves_loop_and_immediate_external_seek() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("long.wav");
        let mut writer = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 48000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        let frames = 128 * PAGE;
        let sample = |frame: u64| ((frame % 14011) as i16) - 7000;
        for i in 0..frames {
            writer.write_sample(sample(i)).unwrap();
        }
        writer.finalize().unwrap();
        let stream = Streaming::new(
            vec![Arc::new(Source::open(&path).unwrap())],
            vec![Region {
                asset: 0,
                start: 0,
                end: frames,
                trim: 0,
            }],
            48000,
            true,
        )
        .unwrap();
        let check = |start| {
            let mut count = 0;
            stream.visit(0, start, 128, |offset, l, r| {
                for (i, (&left, &right)) in l.iter().zip(r).enumerate() {
                    assert_eq!(
                        left,
                        f32::from(sample(start + offset as u64 + i as u64)) / 32768.
                    );
                    assert_eq!(left, right);
                }
                count += l.len();
            });
            assert_eq!(count, 128);
        };
        let loop_point = 9 * PAGE - 17;
        let deadline = Instant::now() + Duration::from_secs(8);
        while stream.shared.bank.load().end < 70 * PAGE {
            assert!(
                Instant::now() < deadline,
                "reader failed to build its reserve"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        {
            // Stall the reader while the callback consumes over 20 seconds of audio.
            let _stalled_reader = stream.shared.files.lock().unwrap();
            for page in 0..65 {
                let at = PAGE * page;
                stream.note_position(at);
                check(at);
            }
            assert_eq!(stream.stats().missing_frames, 0);
            let out_of_reserve = 120 * PAGE;
            stream.note_position(out_of_reserve);
            for _ in 0..2 {
                stream.visit(0, out_of_reserve, 128, |_, _, _| {
                    panic!("unexpected cached page")
                });
            }
            assert_eq!(stream.stats().missing_frames, 256);
            assert_eq!(stream.stats().missing_render_blocks, 1);
        }
        stream.prime(0).unwrap();
        let seek = 21 * PAGE - 83;
        stream.set_loop(Some(loop_point)).unwrap();
        stream.prepare_seek(seek).unwrap();
        check(0);
        check(loop_point);
        check(seek);
        stream.note_position(seek);
        let later = seek + 2 * PAGE;
        stream.note_position(later);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !stream
            .shared
            .bank
            .load()
            .pages
            .contains_key(&(0, (later + PAGE) / PAGE))
        {
            assert!(
                Instant::now() < deadline,
                "background prefetch did not follow transport"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        check(later + PAGE);
        check(loop_point);
        assert_eq!(stream.stats().missing_frames, 256);
        assert!(stream.stats().peak_buffered_bytes <= (READ_AHEAD_BYTES + 8 * PAGE * 8) as usize);
    }
}
