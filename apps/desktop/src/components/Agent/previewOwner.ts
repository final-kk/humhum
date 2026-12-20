// Chat clips and comparisons share one playback slot, even while loading.
let stopPreview: (() => void) | undefined;

export function claimPreview(stop: () => void) {
  stopPreview?.();
  stopPreview = stop;
  return () => {
    if (stopPreview === stop) stopPreview = undefined;
  };
}
